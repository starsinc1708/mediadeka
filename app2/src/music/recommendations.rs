use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use crate::{
    model::{
        ObjectKind, playlist_id,
        reference::{soundcloud_valid_track_id, valid_id, valid_playlist_id},
    },
    playback::{QueueEntry, RecommendationOrigin, can_resolve},
    playlist::{Media, Playlist, PlaylistKey, PlaylistTrack, library::ReadError},
    providers::{ErrorKind, Home, ProviderId},
    storage::{Account, Store, StoreError},
};

use super::{
    library::{PlaylistScope, playlist_snapshot_fresh},
    region,
};

#[cfg(all(test, windows))]
pub(crate) mod acceptance;
pub(in crate::music) mod antislop;
pub(crate) mod daily;
pub(crate) mod hybrid;
pub(crate) mod radio;
mod ranking;
mod signals;
pub(crate) use signals::{forget_skips, record_local_listen, record_skip};
#[allow(dead_code)]
pub(crate) mod taste;
#[cfg(test)]
mod tests;
pub(crate) mod wave;

pub(crate) use ranking::Ranking;
pub(crate) use ranking::{Mode, Reaction, set_reaction};

pub(crate) const PLAYLISTS_PER_PROVIDER: usize = 2;
const CANDIDATES_PER_PLAYLIST: usize = 128;

#[derive(Clone)]
pub(crate) struct Selection {
    pub provider: ProviderId,
    pub profile: String,
    pub id: String,
    pub title: String,
}

pub(crate) fn personal_playlists<'a>(
    home: &'a Home,
    provider: ProviderId,
    profile: &'a str,
) -> impl Iterator<Item = Selection> + 'a {
    let mut seen = HashSet::new();
    home.items
        .iter()
        .enumerate()
        .filter_map(move |(index, item)| {
            if !crate::providers::personal_mix(home, provider, index)
                || item.title.trim().is_empty()
            {
                return None;
            }
            let id = playlist_id(provider, item)?;
            seen.insert(id.clone()).then(|| Selection {
                provider,
                profile: profile.to_owned(),
                id,
                title: item.title.clone(),
            })
        })
}

#[derive(Default)]
pub(crate) struct Mix {
    pub entries: Vec<QueueEntry>,
    pub unavailable: Vec<ProviderId>,
}

#[cfg(all(test, windows))]
pub(crate) fn assemble(
    store: &Store,
    selections: Vec<Selection>,
    cancelled: &AtomicBool,
) -> Result<Mix, StoreError> {
    let mut mix = assemble_candidates(store, selections, cancelled)?;
    let ranking = Ranking::unranked(store)?;
    let _ = antislop::Filter::new(store, wave::Access::Live, cancelled).entries(
        &mut mix.entries,
        &ranking,
        &[],
    );
    mix.entries = ranking.entries(&mix.entries, &[]);
    Ok(mix)
}

pub(crate) fn assemble_candidates(
    store: &Store,
    selections: Vec<Selection>,
    cancelled: &AtomicBool,
) -> Result<Mix, StoreError> {
    assemble_with(store, selections, cancelled, false)
}

#[cfg(all(test, windows))]
pub(crate) fn assemble_cached(
    store: &Store,
    selections: Vec<Selection>,
    cancelled: &AtomicBool,
) -> Result<Mix, StoreError> {
    let mut mix = assemble_cached_candidates(store, selections, cancelled)?;
    let ranking = Ranking::unranked(store)?;
    let _ = antislop::Filter::new(store, wave::Access::Saved, cancelled).entries(
        &mut mix.entries,
        &ranking,
        &[],
    );
    mix.entries = ranking.entries(&mix.entries, &[]);
    Ok(mix)
}

#[cfg(any(test, feature = "capture"))]
pub(crate) fn assemble_cached_candidates(
    store: &Store,
    selections: Vec<Selection>,
    cancelled: &AtomicBool,
) -> Result<Mix, StoreError> {
    assemble_with(store, selections, cancelled, true)
}

fn assemble_with(
    store: &Store,
    selections: Vec<Selection>,
    cancelled: &AtomicBool,
    saved_only: bool,
) -> Result<Mix, StoreError> {
    if selections.is_empty() || cancelled.load(Ordering::Acquire) {
        return Ok(Mix::default());
    }
    let generation = store.catalog_generation()?;
    let region = region();
    let mut sources = BTreeMap::<_, Vec<_>>::new();
    for selection in selections {
        sources
            .entry(selection.provider)
            .or_default()
            .push(selection);
    }
    let loaded = thread::scope(|scope| {
        let jobs = sources
            .into_iter()
            .map(|(provider, selections)| {
                let region = &region;
                (
                    provider,
                    scope.spawn(move || {
                        (
                            provider,
                            load_source(
                                store, region, selections, generation, cancelled, saved_only,
                            ),
                        )
                    }),
                )
            })
            .collect::<Vec<_>>();
        jobs.into_iter()
            .map(|(provider, job)| {
                job.join()
                    .unwrap_or_else(|_| (provider, Err(StoreError::InvalidData)))
            })
            .collect::<Vec<_>>()
    });
    if cancelled.load(Ordering::Acquire) {
        return Ok(Mix::default());
    }
    let mut playlists = Vec::new();
    let mut unavailable = Vec::new();
    for (provider, loaded) in loaded {
        let loaded = loaded.unwrap_or_else(|error| {
            eprintln!("Микс Mediadeka · {}: {error}", provider.display_name());
            Vec::new()
        });
        let mut current = HashMap::new();
        let loaded: Vec<_> = loaded
            .into_iter()
            .filter(|(account, _)| {
                *current
                    .entry(account.profile.id.clone())
                    .or_insert_with(|| match store.account_binding_is_current(account) {
                        Ok(current) => current,
                        Err(error) => {
                            eprintln!("Микс Mediadeka · {}: {error}", provider.display_name());
                            false
                        }
                    })
            })
            .map(|(_, list)| list)
            .collect();
        if loaded.is_empty() {
            unavailable.push(provider);
        }
        playlists.extend(loaded.into_iter().enumerate());
    }
    if cancelled.load(Ordering::Acquire) {
        return Ok(Mix::default());
    }
    if store.catalog_generation()? != generation {
        unavailable.extend(playlists.iter().map(|(_, list)| list.origin.provider));
        unavailable.sort_unstable();
        unavailable.dedup();
        playlists.clear();
    }
    // First playlist of each provider, then the second playlist of each provider.
    playlists.sort_by_key(|(rank, _)| *rank);
    Ok(Mix {
        entries: build_candidates(&playlists),
        unavailable,
    })
}

#[cfg(test)]
pub(crate) fn home_mix(
    store: &Store,
    selections: Vec<Selection>,
    mode: Mode,
    access: wave::Access,
    cancelled: &AtomicBool,
) -> Result<Mix, StoreError> {
    let (picks, unavailable) = home_snapshot(store, selections, mode, None, access, cancelled)?;
    Ok(Mix {
        entries: picks.into_iter().map(|pick| pick.entry).collect(),
        unavailable,
    })
}

pub(crate) fn home_snapshot(
    store: &Store,
    mut selections: Vec<Selection>,
    mode: Mode,
    scope: Option<super::library::Scope>,
    access: wave::Access,
    cancelled: &AtomicBool,
) -> Result<(Vec<hybrid::Pick>, Vec<ProviderId>), StoreError> {
    use super::library::Scope;

    selections.retain(|s| match scope.as_ref() {
        None => true,
        Some(Scope::Local) => false,
        Some(Scope::Provider { provider, profile }) => {
            s.provider == *provider && s.profile == *profile
        }
    });
    let mut mix = match access {
        wave::Access::Live => assemble_candidates(store, selections, cancelled),
        #[cfg(any(test, feature = "capture"))]
        wave::Access::Saved => assemble_cached_candidates(store, selections, cancelled),
    }?;
    if cancelled.load(Ordering::Relaxed) {
        return Ok((vec![], mix.unavailable));
    }
    let now = chrono::Utc::now().timestamp();
    if scope.as_ref().is_none_or(|s| *s == Scope::Local) {
        mix.entries.extend(local_candidates(store, now, cancelled)?);
    }
    if cancelled.load(Ordering::Acquire) {
        return Ok((vec![], mix.unavailable));
    }
    let ranking = Ranking::load_scoped(store, mode, scope, now)?;
    let prepared =
        antislop::Filter::new(store, access, cancelled).entries(&mut mix.entries, &ranking, &[]);
    if cancelled.load(Ordering::Relaxed) {
        return Ok((vec![], mix.unavailable));
    }
    let picks = match prepared {
        Some(mut picks) => {
            picks.truncate(ranking::MIX_LENGTH);
            picks
        }
        None => ranking.picks_for_day(&mix.entries, &[], ranking::MIX_LENGTH),
    };
    Ok((picks, mix.unavailable))
}

fn local_candidates(
    store: &Store,
    now: i64,
    cancelled: &AtomicBool,
) -> Result<Vec<QueueEntry>, StoreError> {
    let seed = now.div_euclid(86_400) as u64;
    let mut entries = Vec::new();
    for fallback in [false, true] {
        if cancelled.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        for (playlist, index, track) in store.recommendation_files(seed, fallback)? {
            if cancelled.load(Ordering::Acquire) {
                return Ok(Vec::new());
            }
            if matches!(&track.media, Some(Media::File(path)) if path.is_file()) {
                entries.push(QueueEntry {
                    playlist: PlaylistKey::Local(playlist),
                    playlist_revision: None,
                    index,
                    track,
                    recommendations: vec![],
                });
            }
        }
        if !entries.is_empty() {
            break;
        }
    }
    Ok(entries)
}

struct LoadedPlaylist {
    key: PlaylistKey,
    origin: RecommendationOrigin,
    data: Playlist,
}

fn load_source(
    store: &Store,
    region: &str,
    selections: Vec<Selection>,
    generation: i64,
    cancelled: &AtomicBool,
    saved_only: bool,
) -> Result<Vec<(Account, LoadedPlaylist)>, StoreError> {
    let mut loaded: Vec<(Account, LoadedPlaylist)> = Vec::new();
    let mut bindings = HashMap::<String, Option<Account>>::new();
    let mut counts = HashMap::<String, usize>::new();
    let mut seen = HashSet::new();
    for selection in selections {
        if cancelled.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        if !selection.provider.capabilities().recommendations
            || !valid_playlist_id(selection.provider, &selection.id)
            || selection.profile.is_empty()
            || !seen.insert((selection.profile.clone(), selection.id.clone()))
        {
            continue;
        }
        let count = counts.entry(selection.profile.clone()).or_default();
        if *count >= PLAYLISTS_PER_PROVIDER {
            continue;
        }
        *count += 1;
        if !bindings.contains_key(&selection.profile) {
            let account = store.account(selection.provider, &selection.profile)?;
            bindings.insert(selection.profile.clone(), account);
        }
        let Some(account) = bindings
            .get(&selection.profile)
            .and_then(Option::as_ref)
            .cloned()
        else {
            continue;
        };
        if !store.account_binding_is_current(&account)? {
            loaded.retain(|(binding, _)| binding.profile.id != selection.profile);
            bindings.insert(selection.profile, None);
            continue;
        }
        if store.catalog_generation()? != generation {
            return Ok(Vec::new());
        }
        let scope = PlaylistScope::for_source(
            store,
            selection.provider,
            Some(account.clone()),
            &selection.id,
            region,
        )?;
        let saved = match scope.saved() {
            Ok(saved) => saved,
            Err(error) => {
                eprintln!(
                    "Микс Mediadeka · {}: {error}",
                    selection.provider.display_name()
                );
                None
            }
        };
        let key = PlaylistKey::Source {
            provider: selection.provider,
            profile: Some(selection.profile.clone()),
            id: selection.id.clone(),
        };
        let has_candidates = |data: &Playlist| {
            data.tracks
                .iter()
                .take(CANDIDATES_PER_PLAYLIST)
                .any(|track| candidate_track(&key, track))
        };
        let fresh = saved.as_ref().is_some_and(|snapshot| {
            snapshot
                .receipt
                .as_ref()
                .is_some_and(|receipt| playlist_snapshot_fresh(receipt.saved_at_ms))
        });
        let cached_first = saved_only
            || fresh
                && saved
                    .as_ref()
                    .is_some_and(|snapshot| has_candidates(&snapshot.playlist));
        let data = if !cached_first {
            match scope.refresh(fresh, cancelled) {
                Ok(loaded) => loaded.playlist,
                Err(error) if error.revokes_account() => {
                    bindings.insert(selection.profile.clone(), None);
                    loaded.retain(|(account, _)| account.profile.id != selection.profile);
                    continue;
                }
                Err(error)
                    if error.can_show_cached()
                        || matches!(&error, ReadError::Provider(error) if matches!(error.kind, ErrorKind::RateLimited { .. })) =>
                {
                    let Some(saved) = saved else { continue };
                    saved.playlist
                }
                Err(_) => continue,
            }
        } else {
            let Some(saved) = saved else { continue };
            saved.playlist
        };
        if cancelled.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        if let Err(error) = scope.require_current() {
            if error.kind == ErrorKind::Revoked {
                bindings.insert(selection.profile.clone(), None);
                loaded.retain(|(account, _)| account.profile.id != selection.profile);
                continue;
            }
            return Ok(Vec::new());
        }
        if has_candidates(&data) {
            loaded.push((
                account,
                LoadedPlaylist {
                    key,
                    origin: RecommendationOrigin {
                        provider: selection.provider,
                        playlist: selection.title,
                        playlist_id: selection.id,
                    },
                    data: Playlist {
                        name: data.name.clone(),
                        owner: data.owner.clone(),
                        artwork: data.artwork.clone(),
                        link: data.link.clone(),
                        source_revision: None,
                        tracks: data
                            .tracks
                            .iter()
                            .take(CANDIDATES_PER_PLAYLIST)
                            .cloned()
                            .collect(),
                    },
                },
            ));
        }
    }
    Ok(loaded)
}

fn candidate_track(key: &PlaylistKey, track: &PlaylistTrack) -> bool {
    let Some(provider) = key.provider() else {
        return false;
    };
    let valid = |id: &str| {
        if provider == ProviderId::SoundCloud {
            soundcloud_valid_track_id(id)
        } else {
            valid_id(provider, ObjectKind::Track, id)
        }
    };
    if track.title.trim().is_empty() || !valid(track.id.as_str()) || !can_resolve(key, track) {
        return false;
    }
    match &track.media {
        Some(Media::Provider {
            provider: source,
            id,
        }) => {
            *source == provider && valid(id) && (id == &track.id || provider == ProviderId::Spotify)
        }
        None => true,
        Some(Media::File(_) | Media::Url(_)) => false,
    }
}

fn build_candidates(playlists: &[(usize, LoadedPlaylist)]) -> Vec<QueueEntry> {
    (0..playlists
        .iter()
        .map(|(_, list)| list.data.tracks.len().min(CANDIDATES_PER_PLAYLIST))
        .max()
        .unwrap_or(0))
        .flat_map(|index| {
            playlists.iter().filter_map(move |(_, list)| {
                let track = list.data.tracks.get(index)?;
                candidate_track(&list.key, track).then(|| QueueEntry {
                    playlist: list.key.clone(),
                    playlist_revision: None,
                    index,
                    track: track.clone(),
                    recommendations: vec![list.origin.clone()],
                })
            })
        })
        .collect()
}
