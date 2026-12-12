use super::*;
use crate::providers::transport::check_cancelled;

pub(in crate::providers::spotify) fn run<T>(
    credentials: &Credentials,
    profile: &Profile,
    cancelled: &AtomicBool,
    action: impl AsyncFnOnce(&Session) -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    let Credentials::Spotify {
        client_id,
        librespot: Some(saved),
        ..
    } = credentials
    else {
        return Err(super::super::missing_library_profile());
    };
    if saved.username != profile.id {
        return Err(super::super::missing_library_profile());
    }
    with_session(client_id, saved, cancelled, async |session| {
        if session.username() != profile.id {
            return Err(super::super::missing_library_profile());
        }
        check_cancelled(cancelled)?;
        action(session).await
    })
}

pub(in crate::providers::spotify) async fn ids(
    session: &Session,
) -> Result<Vec<String>, ProviderError> {
    Ok(
        entries(session, COLLECTION_SET, |uri| track_id(uri).is_some())
            .await?
            .into_iter()
            .filter_map(|e| track_id(&e.uri))
            .collect(),
    )
}

use crate::providers::transport::Flight;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};
type Membership = Arc<HashSet<String>>;
#[derive(Clone, PartialEq, Eq)]
struct Key {
    scope: (PathBuf, [u8; 32]),
    profile: String,
    generation: u64,
}
struct Snapshot {
    key: Key,
    loaded: Instant,
    ids: Membership,
}
static SNAPSHOT: Mutex<Option<Snapshot>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static READ: Flight<Key, Membership> =
    Flight::named(crate::telemetry::diagnostics::spotify_collection());

fn membership_key(credentials: &Credentials, profile: &Profile) -> Result<Key, ProviderError> {
    let Credentials::Spotify {
        librespot: Some(saved),
        ..
    } = credentials
    else {
        return Err(super::super::missing_library_profile());
    };
    let binding = saved
        .binding
        .as_ref()
        .filter(|_| saved.username == profile.id)
        .ok_or_else(super::super::missing_library_profile)?;
    Ok(Key {
        scope: binding.collection_key()?,
        profile: profile.id.clone(),
        generation: GENERATION.load(Ordering::Acquire),
    })
}

fn publish(key: Key, ids: Membership, started: Instant) {
    let mut slot = SNAPSHOT.lock().unwrap_or_else(PoisonError::into_inner);
    if GENERATION.load(Ordering::Acquire) == key.generation
        && slot
            .as_ref()
            .is_none_or(|snapshot| snapshot.loaded <= started)
    {
        *slot = Some(Snapshot {
            key,
            loaded: started,
            ids,
        });
    }
}

pub(in crate::providers::spotify) fn fresh_likes(
    credentials: &Credentials,
    profile: &Profile,
    cancelled: &AtomicBool,
) -> Result<Vec<crate::providers::transfer::TransferTrack>, ProviderError> {
    let key = membership_key(credentials, profile)?;
    run(credentials, profile, cancelled, async |session| {
        let started = Instant::now();
        let ids = ids(session).await?;
        publish(key, Arc::new(ids.iter().cloned().collect()), started);
        metadata(session, &ids, true).await
    })
}

pub(in crate::providers::spotify) fn contains(
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<bool, ProviderError> {
    loop {
        check_cancelled(cancelled)?;
        let key = membership_key(credentials, profile)?;
        let membership = READ.run(&key, Some(cancelled), || {
            if let Some(snapshot) = SNAPSHOT
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                && snapshot.key == key
                && snapshot.loaded.elapsed() < Duration::from_secs(15)
            {
                return Ok(snapshot.ids.clone());
            }
            let started = Instant::now();
            let set = run(credentials, profile, cancelled, async |session| {
                Ok(Arc::new(
                    ids(session).await?.into_iter().collect::<HashSet<_>>(),
                ))
            })?;
            publish(key.clone(), set.clone(), started);
            Ok(set)
        })?;
        if GENERATION.load(Ordering::Acquire) == key.generation {
            return Ok(membership.contains(id));
        }
    }
}

pub(in crate::providers::spotify) fn change(
    credentials: &Credentials,
    profile: &Profile,
    ids: &[String],
    liked: bool,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    let acknowledged = AtomicBool::new(false);
    let result = run(credentials, profile, cancelled, async |session| {
        write(session, ids, liked).await?;
        acknowledged.store(true, Ordering::Release);
        Ok(())
    });
    let mut slot = SNAPSHOT.lock().unwrap_or_else(PoisonError::into_inner);
    GENERATION.fetch_add(1, Ordering::AcqRel);
    *slot = None;
    if acknowledged.load(Ordering::Acquire) {
        Ok(())
    } else {
        result
    }
}

fn encode_write(
    user: &str,
    ids: &[String],
    liked: bool,
    now: i32,
    update: &str,
) -> protobuf::Result<Vec<u8>> {
    let mut payload = Vec::new();
    let mut out = CodedOutputStream::vec(&mut payload);
    out.write_string(1, user)?;
    out.write_string(2, COLLECTION_SET)?;
    for id in ids {
        let mut item = Vec::new();
        let mut w = CodedOutputStream::vec(&mut item);
        w.write_string(1, &format!("spotify:track:{id}"))?;
        w.write_int32(2, now)?;
        w.write_bool(3, !liked)?;
        w.flush()?;
        drop(w);
        out.write_bytes(3, &item)?;
    }
    out.write_string(4, update)?;
    out.flush()?;
    drop(out);
    Ok(payload)
}

async fn write(session: &Session, ids: &[String], liked: bool) -> Result<(), ProviderError> {
    if ids.is_empty()
        || ids.len() > 40
        || ids
            .iter()
            .any(|id| track_id(&format!("spotify:track:{id}")).as_ref() != Some(id))
    {
        return Err(crate::providers::transfer::invalid_input(PROVIDER));
    }
    let update = format!(
        "{:016x}{:016x}",
        getrandom::u64().map_err(|_| invalid_response(PROVIDER))?,
        getrandom::u64().map_err(|_| invalid_response(PROVIDER))?
    );
    let now =
        i32::try_from(chrono::Utc::now().timestamp()).map_err(|_| invalid_response(PROVIDER))?;
    let payload = encode_write(&session.username(), ids, liked, now, &update)
        .map_err(|_| invalid_response(PROVIDER))?;
    timeout(
        PAGE_TIMEOUT,
        post(session, "/collection/v2/write", &payload),
    )
    .await
    .map_err(|_| timed_out())??;
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "temporarily likes one previously unsaved Spotify track on an explicitly authorized profile"]
fn live_roundtrip() {
    assert_eq!(
        std::env::var("MEDIADEKA_TEMPORARY_LIKE").as_deref(),
        Ok("1")
    );
    let (_dir, store) = crate::storage::test_support::copy_profile();
    let account = store.preferred_account(PROVIDER).unwrap().unwrap();
    let credentials = store.credentials(&account).unwrap().unwrap();
    use super::super::{likes, transfer};
    let cancel = &AtomicBool::new(false);
    assert!(enabled(&credentials));
    let api = crate::providers::Session {
        provider: PROVIDER,
        credentials: credentials.clone(),
        profile: account.profile.clone(),
        capabilities: account.capabilities,
    };
    let read = || {
        run(&credentials, &account.profile, cancel, async |s| {
            ids(s).await
        })
    };
    let before = read().unwrap();
    eprintln!("Initial collection: {} tracks", before.len());
    let id = [
        "4uLU6hMCjMI75M1A2tKUQC",
        "11dFghVXANMlKmJXsNCbNl",
        "0VjIjW4GlUZAMYd2vXMi3b",
    ]
    .into_iter()
    .map(String::from)
    .find(|id| !before.contains(id))
    .unwrap();
    assert!(!likes::contains(&credentials, &account.profile, &id, cancel).unwrap());
    let batch = std::slice::from_ref(&id);
    let add = transfer::save_likes(&api, batch, cancel);
    eprintln!("Add: {add:?}");
    std::thread::sleep(Duration::from_secs(2));
    let seen = likes::contains(&credentials, &account.profile, &id, cancel);
    eprintln!("Observed: {seen:?}");
    if !matches!(seen, Ok(false)) || add.is_ok() {
        let removed = likes::set(&credentials, &account.profile, &id, false, cancel);
        eprintln!("Cleanup: {removed:?}");
    }
    std::thread::sleep(Duration::from_secs(2));
    let restored = read().unwrap();
    eprintln!(
        "Restored {} tracks, original state: {}",
        restored.len(),
        restored == before
    );
    assert!(restored == before);
    assert!(!likes::contains(&credentials, &account.profile, &id, cancel).unwrap());
    add.unwrap();
    assert!(seen.unwrap());
    let tracks = transfer::likes(&api, cancel).unwrap();
    assert!(
        tracks
            .iter()
            .filter_map(|t| t.id.as_ref())
            .eq(before.iter())
    );
    eprintln!("Transfer metadata: {} tracks", tracks.len());
    let hits = transfer::search(&api, "Mozart", cancel).unwrap();
    eprintln!("Search: {} tracks", hits.len());
    assert!(!hits.is_empty());
}

pub(in crate::providers::spotify) fn enabled(credentials: &Credentials) -> bool {
    #[cfg(all(test, windows, feature = "capture"))]
    if super::super::TEST_ENDPOINT.get().is_some() {
        return false;
    }
    matches!(credentials, Credentials::Spotify { librespot: Some(saved), .. } if saved.binding.is_some())
}

pub(in crate::providers::spotify) async fn metadata(
    session: &Session,
    ids: &[String],
    membership: bool,
) -> Result<Vec<crate::providers::transfer::TransferTrack>, ProviderError> {
    use crate::providers::transfer::TransferTrack;
    use librespot_protocol::{extension_kind::ExtensionKind, metadata::Track};
    use protobuf::Message;
    let mut rows = Vec::with_capacity(ids.len());
    for batch in ids.chunks(METADATA_BATCH) {
        let uris = batch
            .iter()
            .map(|id| format!("spotify:track:{id}"))
            .collect::<Vec<_>>();
        let mut data = super::super::metadata::read_batch(
            session,
            uris.iter().map(String::as_str),
            ExtensionKind::TRACK_V4,
        )
        .await?
        .map(|e| (e.entity_uri.clone(), e))
        .collect::<HashMap<_, _>>();
        for uri in uris {
            let entry = data
                .remove(&uri)
                .ok_or_else(|| invalid_response(PROVIDER))?;
            if matches!(entry.header.status_code, 404 | 410) {
                if !membership {
                    continue;
                }
                rows.push(TransferTrack {
                    id: track_id(&uri),
                    title: String::new(),
                    ..Default::default()
                });
                continue;
            }
            if entry.header.status_code >= 400 {
                return Err(invalid_response(PROVIDER));
            }
            let t = Track::parse_from_bytes(&entry.extension_data.value)
                .map_err(|_| invalid_response(PROVIDER))?;
            let row = super::super::playlist::metadata_track(&uri, &t)
                .ok_or_else(|| invalid_response(PROVIDER))?;
            if row.media.is_none() && !membership {
                continue;
            }
            rows.push(TransferTrack {
                id: Some(row.id),
                title: row.title,
                artists: row.artists,
                album: row.album,
                artwork: row.artwork,
                duration_ms: u64::try_from(t.duration()).ok().filter(|v| *v > 0),
                explicit: t.explicit,
                isrc: t
                    .external_id
                    .iter()
                    .find(|e| e.type_().eq_ignore_ascii_case("isrc"))
                    .map(|e| e.id().to_owned()),
                ..Default::default()
            });
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn write_preserves_account_ids_intent_and_update() {
        let ids = vec![
            "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
            "11dFghVXANMlKmJXsNCbNl".to_owned(),
        ];
        for liked in [true, false] {
            let payload = encode_write("profile", &ids, liked, 123, "update").unwrap();
            let mut reader = CodedInputStream::from_bytes(&payload);
            for (tag, value) in [(10, "profile"), (18, "collection")] {
                assert_eq!(reader.read_raw_tag_or_eof().unwrap(), Some(tag));
                assert_eq!(reader.read_string().unwrap(), value);
            }
            for id in &ids {
                assert_eq!(reader.read_raw_tag_or_eof().unwrap(), Some(26));
                let item = decode_entry(&reader.read_bytes().unwrap()).unwrap();
                assert_eq!(item.uri, format!("spotify:track:{id}"));
                assert_eq!(item.added_at, 123);
                assert_eq!(item.is_removed, !liked);
            }
            assert_eq!(reader.read_raw_tag_or_eof().unwrap(), Some(34));
            assert_eq!(reader.read_string().unwrap(), "update");
            assert!(reader.eof().unwrap());
        }
    }
}
