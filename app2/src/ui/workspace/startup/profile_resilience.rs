use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use gpui::Context;
use serde_json::{Value, json};

use crate::{
    music::library::Scope,
    playlist::Media,
    providers::ProviderId,
    state::Intent,
    storage::{FolderScan, NewPin, PinId, PinnedKind, Store},
};

use super::MainView;

impl MainView {
    pub fn seed_resilience_folder_for_capture(
        path: &Path,
        playback_playlist: i64,
    ) -> gpui::Result<i64> {
        let store = Store::open_default()?;
        let (id, _) = store.connect_local_folder(path, &AtomicBool::new(false), |_| {})?;
        store.pin_object(&NewPin {
            id: PinId {
                kind: PinnedKind::Playlist,
                provider: None,
                profile: String::new(),
                object_id: playback_playlist.to_string(),
            },
            title: None,
            artwork: None,
            link: None,
        })?;
        Ok(id)
    }

    pub async fn scan_resilience_folder_for_capture(id: i64, root: PathBuf) -> gpui::Result<Value> {
        crate::runtime::database()
            .spawn(move || {
                let store = Store::open_default()?;
                let read = || -> gpui::Result<_> {
                    store
                        .local_playlist(id)?
                        .map(|playlist| playlist.tracks)
                        .ok_or_else(|| {
                            io::Error::other("Missing resilience folder playlist").into()
                        })
                };
                let before = read()?;
                let scan = store.rescan_local_folder(id, &root, &AtomicBool::new(false));
                let after = read()?;
                let present = after
                    .iter()
                    .filter(
                        |track| matches!(&track.media, Some(Media::File(path)) if path.is_file()),
                    )
                    .count();
                Ok(json!({
                    "mount_present": root.is_dir(),
                    "scan_failed": scan.is_err(),
                    "scan_unchanged": matches!(scan, Ok(FolderScan::Unchanged)),
                    "tracks": after.len(),
                    "same_tracks": before == after,
                    "files_present": present,
                }))
            })
            .await
    }

    pub fn switch_resilience_account_for_capture(
        &mut self,
        profile: String,
        cx: &mut Context<Self>,
    ) {
        self.run_account(ProviderId::Jellyfin, profile, cx);
    }

    pub fn disconnect_resilience_account_for_capture(&mut self, cx: &mut Context<Self>) {
        self.run(Intent::Disconnect(ProviderId::Jellyfin), cx);
    }

    pub fn clean_resilience_accounts_for_capture(
        root: &Path,
        accounts: &[(ProviderId, String)],
    ) -> gpui::Result<()> {
        if !root.join("profile-resilience-fixture").is_file() {
            return Err(io::Error::other("Missing isolated resilience profile").into());
        }
        std::thread::scope(|scope| {
            scope
                .spawn(|| -> gpui::Result<()> {
                    let store = Store::open(root)?;
                    for (provider, id) in accounts {
                        store.disconnect_account(*provider, id, || Some(()))?;
                    }
                    Ok(())
                })
                .join()
                .map_err(|_| io::Error::other("Resilience credential cleanup failed"))?
        })
    }

    pub fn resilience_state_for_capture(&self, cx: &gpui::App) -> Value {
        let player = self.player.read(cx);
        let home = self.state.home_view();
        let active = home.and_then(|(home, _)| home.session.scope());
        let account = match active {
            Some(Scope::Provider { profile, .. }) => {
                profile.rsplit_once('#').map(|(_, user)| user.to_owned())
            }
            _ => None,
        };
        let library_accounts = self
            .library_location(cx)
            .sources
            .into_iter()
            .filter_map(|scope| {
                let Scope::Provider { profile, .. } = scope else {
                    return None;
                };
                profile.rsplit_once('#').map(|(_, user)| user.to_owned())
            })
            .collect::<Vec<_>>();
        json!({
            "library_accounts": library_accounts,
            "jellyfin_connected": home.is_some_and(|(home, _)| home.accounts.iter().any(|account| account.provider == ProviderId::Jellyfin)),
            "ready": !self.workspace.startup.loading && home.is_some_and(|(_, busy)| !busy),
            "account": account,
            "pins": self.pinned_order_for_capture(),
            "lyrics_size": self.appearance.lyrics.size.as_str(),
            "queue": player.entries().map(|entry| &entry.track.title).collect::<Vec<_>>(),
            "current": player.current_index(),
            "position_seconds": player.position(),
            "dormant": player.dormant(),
            "paused": player.snapshot().status == crate::playback::Status::Paused,
            "local_sound": player.current_sound_source() == Some(crate::playback::SoundSource::LocalFile),
        })
    }
}
