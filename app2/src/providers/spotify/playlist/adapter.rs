use std::sync::atomic::AtomicBool;

use super::super::{collection::tracks, granted, playlist_write_scope};
use super::{
    PROVIDER,
    native::{self, Edit},
    root, source, web,
};
use crate::providers::{
    Credentials, Profile, ProviderError, Session,
    playlist_edit::write_denied,
    transfer::{self, PlaylistContent, TransferPlaylist, invalid_input},
    transport::{self, agent, check_cancelled, is_public_artwork_url},
};

pub(crate) struct PlaylistAdapter<'a> {
    credentials: &'a Credentials,
    profile: &'a Profile,
    cancel: &'a AtomicBool,
}

impl<'a> PlaylistAdapter<'a> {
    pub(crate) fn new(
        credentials: &'a Credentials,
        profile: &'a Profile,
        cancel: &'a AtomicBool,
    ) -> Self {
        Self {
            credentials,
            profile,
            cancel,
        }
    }

    pub(crate) fn native(credentials: &Credentials) -> bool {
        tracks::enabled(credentials)
    }

    fn bound(&self) -> bool {
        Self::native(self.credentials)
    }

    fn legacy(&self) -> Session {
        Session::new(self.profile.clone(), self.credentials.clone())
    }

    fn run<T>(
        &self,
        action: impl AsyncFnOnce(&librespot_core::Session) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        transport::with_budget(
            PROVIDER,
            transport::current_priority(),
            Some(self.cancel),
            || tracks::run(self.credentials, self.profile, self.cancel, action),
        )?
    }

    pub(in crate::providers) fn list(&self) -> Result<Vec<TransferPlaylist>, ProviderError> {
        if self.bound() {
            self.run(async |session| Ok(root(session, None).await?.cards()))
        } else {
            web::playlists(&self.legacy(), self.cancel)
        }
    }

    pub(in crate::providers) fn writable(&self) -> Result<Vec<TransferPlaylist>, ProviderError> {
        if !self.bound() {
            return web::writable(&self.legacy(), self.cancel);
        }
        self.run(async |session| {
            Ok(root(session, None)
                .await?
                .entries
                .into_iter()
                .filter(|e| e.editable)
                .map(|e| e.card)
                .collect())
        })
    }

    pub(crate) fn read(&self, id: &str) -> Result<PlaylistContent, ProviderError> {
        super::validate_playlist(id)?;
        if self.bound() {
            self.run(async |session| {
                source::read(session, id, source::Read::Tracks)
                    .await
                    .map(|(list, _)| list)
            })
        } else {
            web::playlist(&self.legacy(), id, self.cancel)
        }
    }

    pub(crate) fn inspect(
        &self,
        id: &str,
        with_order: bool,
    ) -> Result<(PlaylistContent, Vec<source::Occurrence>), ProviderError> {
        super::validate_playlist(id)?;
        if self.bound() {
            let mode = if with_order {
                source::Read::Order
            } else {
                source::Read::Header
            };
            self.run(async |session| source::read(session, id, mode).await)
        } else if with_order {
            Err(write_denied())
        } else {
            self.read(id).map(|list| (list, Vec::new()))
        }
    }

    #[cfg(all(test, windows))]
    pub(in crate::providers) fn audit_members(
        &self,
        id: &str,
    ) -> Result<(PlaylistContent, Vec<source::AuditedOccurrence>), ProviderError> {
        super::validate_playlist(id)?;
        self.run(async |session| source::audit(session, id).await)
    }

    pub(in crate::providers) fn verify_writable(&self, id: &str) -> Result<(), ProviderError> {
        super::validate_playlist(id)?;
        let writable = if self.bound() {
            self.run(async |session| {
                Ok(root(session, None)
                    .await?
                    .find(id)
                    .is_some_and(|e| e.editable))
            })?
        } else {
            web::can_write(&self.legacy(), id, self.cancel)?
        };
        writable.then_some(()).ok_or_else(write_denied)
    }

    fn web_owner(&self, id: &str) -> Result<PlaylistContent, ProviderError> {
        let content = self.read(id)?;
        if !content.playlist.owned
            || !playlist_write_scope(self.credentials, content.playlist.private.map(|v| !v))
        {
            return Err(write_denied());
        }
        Ok(content)
    }

    fn write<T>(
        &self,
        action: impl AsyncFnOnce(&librespot_core::Session) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        let in_flight = std::cell::Cell::new(false);
        let result = self.run(async |session| {
            in_flight.set(true);
            let result = action(session).await;
            if result.is_err() {
                in_flight.set(false);
            }
            result
        });
        if result.is_err() && in_flight.get() {
            return Err(native::uncertain());
        }
        result
    }

    pub(crate) fn create(
        &self,
        title: &str,
        description: Option<&str>,
        allocated: Option<&str>,
        checkpoint: impl Fn(&str) -> Result<(), ProviderError>,
    ) -> Result<String, ProviderError> {
        if title.trim().is_empty() || self.profile.id.is_empty() {
            return Err(invalid_input(PROVIDER));
        }
        if self.bound() {
            self.write(async |session| {
                native::create(session, title, description, allocated, checkpoint).await
            })
        } else if allocated.is_some() {
            Err(native::uncertain())
        } else {
            checkpoint("")?;
            web::create_playlist(&self.legacy(), title, description, self.cancel)
        }
    }

    pub(crate) fn update(
        &self,
        id: &str,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<(), ProviderError> {
        super::validate_playlist(id)?;
        if title.is_some_and(|t| t.trim().is_empty()) || (title.is_none() && description.is_none())
        {
            return Err(invalid_input(PROVIDER));
        }
        if self.bound() {
            self.write(async |session| native::update(session, id, title, description).await)
        } else {
            self.web_owner(id)?;
            let mut body = serde_json::json!({});
            if let Some(t) = title {
                body["name"] = t.into();
            }
            if let Some(d) = description {
                body["description"] = d.into();
            }
            web::update_playlist(&self.legacy(), id, body, self.cancel)
        }
    }

    pub(crate) fn set_public(&self, id: &str, public: bool) -> Result<(), ProviderError> {
        super::validate_playlist(id)?;
        if self.bound() {
            self.write(async |session| native::change_root(session, id, Some(public)).await)
        } else {
            self.web_owner(id)?;
            if !playlist_write_scope(self.credentials, Some(public)) {
                return Err(write_denied());
            }
            web::update_playlist(
                &self.legacy(),
                id,
                serde_json::json!({"public":public}),
                self.cancel,
            )
        }
    }

    pub(crate) fn delete(&self, id: &str) -> Result<(), ProviderError> {
        super::validate_playlist(id)?;
        if self.bound() {
            self.write(async |session| native::change_root(session, id, None).await)
        } else {
            self.web_owner(id)?;
            web::delete(&self.legacy(), id, self.cancel)
        }
    }

    pub(crate) fn upload_cover(&self, id: &str, bytes: &[u8]) -> Result<(), ProviderError> {
        super::validate_playlist(id)?;
        check_cancelled(self.cancel)?;
        let jpeg = super::cover_payload(bytes)?;
        if self.bound() {
            self.write(async |session| native::upload(session, id, &jpeg).await)
        } else {
            if !granted(self.credentials, |s| s.upload_image) {
                return Err(write_denied());
            }
            self.web_owner(id)?;
            web::upload(&self.legacy(), id, &jpeg, self.cancel)
        }
    }

    pub(in crate::providers) fn cover_url(
        &self,
        id: &str,
        url: &str,
    ) -> Result<bool, ProviderError> {
        super::validate_playlist(id)?;
        if !is_public_artwork_url(url)
            || (!self.bound() && !granted(self.credentials, |s| s.upload_image))
        {
            return Ok(false);
        }
        let mut response = transfer::request(PROVIDER, self.cancel, || agent().get(url).call())?;
        let bytes = response
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_to_vec()
            .map_err(|error| transport::network(PROVIDER, error))?;
        self.upload_cover(id, &bytes)?;
        Ok(true)
    }

    fn edit(&self, id: &str, revision: &str, edit: Edit<'_>) -> Result<String, ProviderError> {
        super::validate_playlist(id)?;
        if !self.bound() {
            return Err(write_denied());
        }
        self.write(async |session| {
            let before = native::snapshot(session, id).await?;
            native::apply(session, id, before, revision, edit).await
        })
    }

    pub(crate) fn remove(
        &self,
        id: &str,
        revision: &str,
        positions: &[usize],
    ) -> Result<(), ProviderError> {
        self.edit(id, revision, Edit::Remove(positions)).map(drop)
    }

    pub(crate) fn move_item(
        &self,
        id: &str,
        revision: &str,
        from: usize,
        to: usize,
    ) -> Result<(), ProviderError> {
        self.edit(id, revision, Edit::Move { from, to }).map(drop)
    }

    pub(in crate::providers) fn insert(
        &self,
        id: &str,
        ids: &[String],
        revision: Option<&str>,
        position: usize,
    ) -> Result<Option<String>, ProviderError> {
        super::validate_playlist(id)?;
        if ids.is_empty() || ids.len() > 100 {
            return Err(invalid_input(PROVIDER));
        }
        let revision = revision
            .filter(|r| !r.is_empty())
            .ok_or_else(super::conflict)?;
        if self.bound() {
            let uris = super::track_uris(ids)?;
            self.write(async |session| native::insert(session, id, &uris, revision, position).await)
                .map(Some)
        } else {
            web::playlist_call(self.cancel, || {
                let before = self.web_owner(id)?;
                if before.revision.as_deref() != Some(revision) || position > before.tracks.len() {
                    return Err(super::conflict());
                }
                web::append(&self.legacy(), id, ids, position, self.cancel)
            })
        }
    }

    pub(crate) fn append_missing(
        &self,
        id: &str,
        ids: &[String],
        verify_binding: impl Fn() -> Result<(), ProviderError>,
    ) -> Result<(), ProviderError> {
        super::validate_playlist(id)?;
        if ids.is_empty() || ids.len() > 100 {
            return Err(invalid_input(PROVIDER));
        }
        let uris = super::track_uris(ids)?;
        if self.bound() {
            self.write(async |session| {
                let before = native::snapshot(session, id).await?;
                if !before.editable {
                    return Err(write_denied());
                }
                let mut present = before.uris.iter().collect::<std::collections::HashSet<_>>();
                let missing = uris
                    .iter()
                    .filter(|uri| present.insert(uri))
                    .cloned()
                    .collect::<Vec<_>>();
                if missing.is_empty() {
                    return Ok(());
                }
                let position = before.uris.len();
                let revision = before.revision.clone();
                verify_binding()?;
                native::apply(
                    session,
                    id,
                    before,
                    &revision,
                    Edit::Insert {
                        uris: &missing,
                        position,
                    },
                )
                .await
                .map(drop)
            })
        } else {
            web::playlist_call(self.cancel, || {
                self.verify_writable(id)?;
                let before = self.read(id)?;
                let mut present = before
                    .tracks
                    .iter()
                    .filter_map(|t| t.id.as_ref())
                    .collect::<std::collections::HashSet<_>>();
                let missing = ids
                    .iter()
                    .filter(|id| present.insert(id))
                    .cloned()
                    .collect::<Vec<_>>();
                if missing.is_empty() {
                    return Ok(());
                }
                verify_binding()?;
                web::append(
                    &self.legacy(),
                    id,
                    &missing,
                    before.tracks.len(),
                    self.cancel,
                )
                .map(drop)
            })
        }
    }
}

#[cfg(all(test, windows))]
fn guest_playlist(id: &str) -> Result<bool, ProviderError> {
    let url = format!("https://open.spotify.com/embed/playlist/{id}");
    let client = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .build()
        .new_agent();
    let mut response = client
        .get(&url)
        .call()
        .map_err(|err| transport::network(PROVIDER, err))?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_string()
        .map_err(|err| transport::network(PROVIDER, err))?;
    let entity = body
        .split_once("<script id=\"__NEXT_DATA__\" type=\"application/json\">")
        .and_then(|(_, tail)| tail.split_once("</script>"))
        .and_then(|(json, _)| serde_json::from_str::<serde_json::Value>(json).ok());
    let visible = entity
        .as_ref()
        .and_then(|root| root.pointer("/props/pageProps/state/data/entity/id"))
        .and_then(serde_json::Value::as_str);
    let page_status = entity
        .as_ref()
        .and_then(|root| root.pointer("/props/pageProps/status"))
        .and_then(serde_json::Value::as_u64);
    eprintln!(
        "guest embed HTTP {status}, page {page_status:?}, visible={}",
        visible == Some(id)
    );
    if status == 404
        || (status == 200 && visible.is_none() && matches!(page_status, Some(403 | 404)))
    {
        return Ok(false);
    }
    if status != 200 || visible != Some(id) {
        return Err(transport::invalid_response(PROVIDER));
    }
    Ok(true)
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "uses a private disposable playlist on a signed-in Spotify account"]
fn live_native_playlist() -> Result<(), String> {
    use crate::providers::{playlist_edit, transfer::TransferProvider};
    use std::io::Cursor;
    if std::env::var("MEDIADEKA_TRANSFER_TEMPORARY").as_deref() != Ok("1") {
        return Err("temporary QA disabled".into());
    }
    let (_dir, store) = crate::storage::test_support::copy_profile();
    let account = store.preferred_account(PROVIDER).unwrap().unwrap();
    let credentials = store.credentials(&account).unwrap().unwrap();
    let cancel = AtomicBool::new(false);
    let adapter = PlaylistAdapter::new(&credentials, &account.profile, &cancel);
    assert!(adapter.bound());
    let transfer =
        TransferProvider::new(&Session::new(account.profile.clone(), credentials.clone())).unwrap();
    let title = format!("Mediadeka QA {:016x}", getrandom::u64().unwrap());
    let initial = adapter.list().map_err(|e| e.to_string())?;
    let allocated = std::cell::OnceCell::new();
    let interrupted = adapter.create(&title, Some("Mediadeka test"), None, |id| {
        if id.is_empty() {
            return Ok(());
        }
        allocated.set(id.to_owned()).unwrap();
        Err(native::uncertain())
    });
    let Some(allocated) = allocated.get() else {
        return Err(interrupted.err().ok_or("missing checkpoint")?.to_string());
    };
    let id = match adapter.create(&title, Some("Mediadeka test"), Some(allocated), |_| {
        Err(native::uncertain())
    }) {
        Ok(id) => id,
        Err(e) => {
            let lists = adapter.list().map_err(|e| e.to_string())?;
            let candidates = lists
                .iter()
                .filter(|p| p.owned && p.title == title && initial.iter().all(|i| i.id != p.id))
                .collect::<Vec<_>>();
            if let [created] = candidates.as_slice() {
                adapter.delete(&created.id).map_err(|e| e.to_string())?;
            }
            return Err(e.to_string());
        }
    };
    let run = || -> Result<(), ProviderError> {
        let check = |ok: bool, stage: &str| {
            eprintln!("{stage}: {ok}");
            ok.then_some(()).ok_or_else(|| {
                ProviderError::new(
                    crate::providers::ErrorKind::InvalidResponse,
                    stage.to_owned(),
                )
            })
        };
        check(
            interrupted == Err(native::uncertain()) && &id == allocated,
            "same ID after interrupted create",
        )?;
        check(
            guest_playlist("37i9dQZF1DXcBWIGoYBM5M")? && !guest_playlist(&id)?,
            "independent public control and hidden QA",
        )?;
        let list = transfer.editable_playlist(&id, &cancel)?;
        check(
            list.playlist.private == Some(true)
                && list.playlist.title == title
                && list.tracks.is_empty(),
            "private initial state",
        )?;
        check(
            playlist_edit::writable(PROVIDER, &credentials, &account.profile, &cancel)?
                .iter()
                .any(|entry| entry.id == id),
            "menu target",
        )?;
        let keys = |order: Vec<source::Occurrence>| {
            order.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
        };
        let a = "4uLU6hMCjMI75M1A2tKUQC";
        let b = "11dFghVXANMlKmJXsNCbNl";
        let c = "0VjIjW4GlUZAMYd2vXMi3b";
        playlist_edit::append(PROVIDER, &credentials, &account.profile, &id, a, &cancel)?;
        let batch = [a, b, c].map(str::to_owned);
        adapter.append_missing(&id, &batch, || Ok(()))?;
        adapter.append_missing(&id, &batch, || Ok(()))?;
        let opened = crate::providers::read_playlist(PROVIDER, Some(&credentials), &id, &cancel)?;
        let (before, order) = adapter.inspect(&id, true)?;
        check(
            opened.source_revision == before.revision
                && opened
                    .tracks
                    .iter()
                    .map(|t| (&t.id, &t.added))
                    .eq(order.iter().map(|(id, added)| (id, added))),
            "same order on playlist page",
        )?;
        check(keys(order) == batch, "context and repeated batch")?;
        let rev = before.revision.as_deref().ok_or_else(super::conflict)?;
        let revision = transfer
            .append(&id, &[a.to_owned()], Some(rev), 2, &cancel)?
            .ok_or_else(super::conflict)?;
        check(
            adapter.move_item(&id, rev, 0, 1) == Err(super::conflict()),
            "stale revision rejected",
        )?;
        adapter.move_item(&id, &revision, 0, 3)?;
        let (moved, order) = adapter.inspect(&id, true)?;
        check(keys(order) == [b, a, c, a], "move with duplicates")?;
        adapter.remove(
            &id,
            moved.revision.as_deref().ok_or_else(super::conflict)?,
            &[0, 3],
        )?;
        let (after, order) = adapter.inspect(&id, true)?;
        check(
            keys(order) == [a, c] && after.playlist.private == Some(true),
            "positional batch removal",
        )?;
        let full = batch.iter().cycle().take(100).cloned().collect::<Vec<_>>();
        let revision = transfer
            .append(&id, &full, after.revision.as_deref(), 2, &cancel)?
            .ok_or_else(super::conflict)?;
        let (paged, order) = adapter.inspect(&id, true)?;
        check(
            paged.revision.as_deref() == Some(&revision)
                && order.len() == 102
                && order[2..].iter().map(|(id, _)| id).eq(&full),
            "two pages and full insert batch",
        )?;
        adapter.remove(&id, &revision, &(2..102).collect::<Vec<_>>())?;
        check(
            keys(adapter.inspect(&id, true)?.1) == [a, c],
            "full removal batch",
        )?;
        adapter.update(&id, Some("Mediadeka QA · edit"), Some("Private QA"))?;
        adapter.set_public(&id, false)?;
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(640, 640)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        adapter.upload_cover(&id, bytes.get_ref())?;
        let after = transfer.playlist(&id, &cancel)?;
        check(
            after.playlist.title == "Mediadeka QA · edit"
                && after.playlist.private == Some(true)
                && after.playlist.description.as_deref() == Some("Private QA")
                && after.playlist.artwork.is_some(),
            "title description visibility and cover",
        )?;
        Ok(())
    };
    let result = run();
    adapter
        .delete(&id)
        .map_err(|e| format!("cleanup {title}: {e}"))?;
    eprintln!("cleanup confirmed");
    let final_lists = adapter.list().map_err(|e| e.to_string())?;
    if final_lists.iter().any(|p| p.id == id) {
        return Err("QA playlist still listed".into());
    }
    result.map_err(|e| e.to_string())
}
