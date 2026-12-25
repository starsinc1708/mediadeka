use super::{
    feature_action, object_entry, playlist_key,
    track_availability::{self, Availability, SourceAvailability},
    track_caption,
};
use crate::{
    model::ContentVersion,
    music::{MusicPage, ObjectKind},
    playback::{Playback, QueueEntry, SoundSource, Status, available_sources},
    playlist::{Media, PlaylistKey},
    ui::{
        MainView,
        components::{
            Activate, entity_link,
            music::{control, time_label},
        },
        design_system::icons::{GlyphState, hero_play},
        music::{
            PlaybackAction,
            detail_style::{self, Ink},
        },
        playlist::{
            navigation::{self, Destination},
            popup::MenuKind,
        },
        workspace::Route,
    },
};
use gpui::{AnyElement, Context, Div, Stateful, Task, div, prelude::*, px};
use guise::IconName;
use std::sync::Arc;

pub(super) enum ActionContext {
    Local,
    Provider,
}

pub(super) fn direct(target: Destination) -> Option<Destination> {
    matches!(target, Destination::Object(_) | Destination::LocalGroup(_)).then_some(target)
}

pub(super) fn artists(
    node: Div,
    page: &MusicPage,
    key: &PlaylistKey,
    cx: &Context<MainView>,
) -> Option<Div> {
    entity_link::page_artists_with(node, page, key, |node, id, name, target, order| {
        let source = direct(target).or_else(|| {
            let (_, target) = navigation::artists(key, page.tracks.first()?)
                .find(|(artist, _)| *artist == name)?;
            direct(target)
        });
        entity_link::text(node, id, name, source, order, cx)
    })
}

pub(super) fn album(
    page: &MusicPage,
    key: &PlaylistKey,
    ink: Ink,
    cx: &Context<MainView>,
) -> Option<AnyElement> {
    let (name, target) = album_relation(page, key)?;
    Some(entity_link::text(
        div().truncate().text_color(ink.secondary),
        "music-object-album",
        name,
        target,
        36,
        cx,
    ))
}

fn album_relation<'a>(
    page: &'a MusicPage,
    key: &PlaylistKey,
) -> Option<(&'a str, Option<Destination>)> {
    let row_album = page
        .tracks
        .first()
        .and_then(|track| navigation::album(key, track));
    let name = page
        .album
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .or_else(|| row_album.as_ref().map(|(name, _)| *name))?;
    let target = navigation::related(key, ObjectKind::Album, name, page.album_ref.as_ref())
        .and_then(direct)
        .or_else(|| {
            let (album, target) = row_album?;
            (album == name).then(|| direct(target)).flatten()
        });
    Some((name, target))
}

pub(super) fn facts(page: &MusicPage, ink: Ink, compact: bool) -> Option<Stateful<Div>> {
    let rating = match page.content_version() {
        ContentVersion::Explicit => Some(crate::tr!("playback.version-explicit")),
        ContentVersion::Clean => Some(crate::tr!("playback.version-clean")),
        ContentVersion::Unknown => None,
    };
    let duration = page
        .duration
        .filter(|ms| *ms > 0)
        .map(|ms| time_label(f64::from(ms) / 1000.))
        .or_else(|| {
            page.tracks
                .first()?
                .duration
                .filter(|s| *s > 0)
                .map(|s| time_label(f64::from(s)))
        });
    Some(detail_style::catalog_fact(
        "music-track-facts",
        track_caption::caption(page.year, page.version.as_deref(), rating, duration)?,
        ink,
        compact,
    ))
}

fn can_check_local_twin(entry: &QueueEntry) -> bool {
    entry
        .playlist
        .connected_source()
        .is_none_or(|(_, profile)| profile.is_none())
        && crate::music::sound::recording(&entry.playlist, &entry.track).is_some_and(|recording| {
            !recording.provider.is_profile_scoped()
                && !crate::playback::is_opensubsonic_track(&entry.playlist, &entry.track)
        })
}

pub(in crate::ui::music) struct TrackFileCheck {
    entry: QueueEntry,
    available: Option<bool>,
    request: Arc<()>,
    _job: Task<()>,
}

impl MainView {
    pub(in crate::ui) fn refresh_track_file(&mut self, force: bool, cx: &mut Context<Self>) {
        let selected = match self.workspace.routes.current() {
            Route::LocalTrack(target) => Some(object_entry(&target.key, 0, &target.track)),
            Route::Object(target) | Route::Catalog { hint: target, .. }
                if target.object.kind == ObjectKind::Track =>
            {
                self.music
                    .object
                    .as_ref()
                    .and_then(|detail| detail.data.as_ref())
                    .and_then(|data| {
                        Some(object_entry(
                            &playlist_key(data),
                            0,
                            data.page.tracks.first()?,
                        ))
                    })
            }
            _ => None,
        };
        let Some(entry) = selected.filter(|entry| {
            matches!(entry.track.media, Some(Media::File(_))) || can_check_local_twin(entry)
        }) else {
            self.music.track_file = None;
            return;
        };
        if !force
            && self
                .music
                .track_file
                .as_ref()
                .is_some_and(|check| check.entry == entry)
        {
            return;
        }
        let worker_entry = entry.clone();
        let request = Arc::new(());
        let worker_request = request.clone();
        let job = cx.spawn(async move |view, cx| {
            let available = if let Some(Media::File(path)) = worker_entry.track.media.as_ref() {
                let path = path.clone();
                crate::runtime::disk()
                    .spawn(move || track_availability::file_available(&path))
                    .await
            } else {
                crate::runtime::database()
                    .spawn(move || {
                        available_sources(&worker_entry).iter().any(|option| {
                            option.source == SoundSource::LocalFile
                                && option.readiness_label().is_none()
                        })
                    })
                    .await
            };
            let _ = view.update(cx, |view, cx| {
                if let Some(check) = &mut view.music.track_file
                    && Arc::ptr_eq(&check.request, &worker_request)
                {
                    check.available = Some(available);
                    cx.notify();
                }
            });
        });
        self.music.track_file = Some(TrackFileCheck {
            entry,
            available: None,
            request,
            _job: job,
        });
        cx.notify();
    }

    fn checked_file(&self, entry: &QueueEntry) -> Option<bool> {
        self.music
            .track_file
            .as_ref()
            .filter(|check| check.entry == *entry)
            .and_then(|check| check.available)
    }

    fn origin_connected_for_header(&self, entry: &QueueEntry) -> bool {
        let key = &entry.playlist;
        crate::music::sound::recording(key, &entry.track).is_some_and(|recording| {
            match key.connected_source() {
                Some((provider, Some(_))) if provider == recording.provider => {
                    self.history_source_available(key)
                }
                _ => self
                    .connected_provider_profile(recording.provider)
                    .is_some(),
            }
        })
    }

    fn recording_header_availability(&self, entry: &QueueEntry) -> Availability {
        let track = &entry.track;
        let source = match &track.media {
            Some(Media::File(_)) => SourceAvailability::File(self.checked_file(entry)),
            Some(Media::Url(_)) => SourceAvailability::Other(true),
            _ if self.origin_connected_for_header(entry) => SourceAvailability::Other(true),
            _ if can_check_local_twin(entry) => SourceAvailability::File(self.checked_file(entry)),
            _ => SourceAvailability::Other(false),
        };
        track_availability::evaluate(&track.id, entry.is_playable(), source)
    }
}

impl MainView {
    pub(super) fn track_actions(
        &self,
        entry: QueueEntry,
        context: ActionContext,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let local = matches!(context, ActionContext::Local);
        let key = &entry.playlist;
        let track = &entry.track;
        let status = self.player.read(cx).recording_status(key, track);
        let playing = status == Some(&Status::Playing);
        let paused = status == Some(&Status::Paused);
        let loading = status == Some(&Status::Loading);
        let availability = self.recording_header_availability(&entry);
        let playable = availability == Availability::Ready;
        let mut row = div().flex().flex_wrap().items_center().gap(px(8.));
        if availability != Availability::Ready {
            let caption = match availability {
                Availability::Checking => crate::tr!("playlist.checking-files"),
                _ => crate::tr!("catalog.audio-unavailable"),
            };
            row = row.child(detail_style::catalog_fact(
                "music-track-availability",
                caption.to_owned(),
                Ink::new(true, self.fluid_high_contrast(cx)),
                compact,
            ));
        }
        if playable || playing || loading {
            let play = entry.clone();
            let label = if loading {
                crate::tr!("status.loading")
            } else if playing {
                crate::tr!("action.pause")
            } else if paused {
                crate::tr!("action.continue")
            } else {
                crate::tr!("action.listen")
            };
            let state = if loading {
                GlyphState::Loading
            } else {
                GlyphState::Rest
            };
            row = row.child(
                hero_play(
                    "music-object-play",
                    label,
                    playing,
                    if compact { 40. } else { 56. },
                    37,
                    state,
                    cx,
                )
                .when(!loading, |transport| {
                    transport.on_activate(cx.listener(move |view, _, _, cx| {
                        let status = view
                            .player
                            .read(cx)
                            .recording_status(&play.playlist, &play.track)
                            .cloned();
                        match status {
                            Some(Status::Loading) => {}
                            Some(Status::Playing) => view
                                .player
                                .update(cx, |bar, cx| bar.command(cx, Playback::toggle_pause)),
                            Some(Status::Paused)
                                if view.recording_header_availability(&play)
                                    == Availability::Ready =>
                            {
                                view.player
                                    .update(cx, |bar, cx| bar.command(cx, Playback::toggle_pause))
                            }
                            _ if view.recording_header_availability(&play)
                                == Availability::Ready =>
                            {
                                view.play_music_tracks(
                                    [(play.playlist.clone(), &play.track)],
                                    PlaybackAction::Play,
                                    cx,
                                );
                            }
                            _ => {}
                        }
                    }))
                }),
            );
        }
        if playable {
            let append = entry.clone();
            row = row.child(
                detail_style::secondary_icon(
                    feature_action(control(
                        "music-object-enqueue",
                        crate::tr!("player.add-to-queue"),
                        IconName::ListEnd,
                        39,
                        true,
                        false,
                        false,
                    )),
                    self.glass_controls(cx),
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view.recording_header_availability(&append) == Availability::Ready {
                        view.play_music_tracks(
                            [(append.playlist.clone(), &append.track)],
                            PlaybackAction::Append,
                            cx,
                        );
                    }
                })),
            );
        }
        let origin_connected = self.origin_connected_for_header(&entry);
        if local || origin_connected {
            row = row.child(self.like_control(
                if local {
                    "local-track-like"
                } else {
                    "music-object-track-like"
                },
                40,
                key,
                track,
                cx,
            ));
        }
        row.child(self.track_lyrics_action(entry, cx)).when(
            playable && !local && origin_connected,
            |row| {
                row.child(self.playlist_menu_trigger(
                    "music-object-track-menu",
                    crate::tr!("track.actions"),
                    IconName::Ellipsis,
                    43,
                    MenuKind::ObjectTrack(0),
                    cx,
                ))
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{music::ObjectRef, providers::ProviderId};

    #[test]
    fn local_twin_probe_is_allowed_only_for_unbound_unscoped_recordings() {
        let track = serde_json::from_value(
            serde_json::json!({"id":"42","title":"Track","artist":"Artist","duration":180}),
        )
        .unwrap();
        let key = |provider, profile: Option<&str>| PlaylistKey::Source {
            provider,
            profile: profile.map(str::to_owned),
            id: "track:42".into(),
        };
        assert!(can_check_local_twin(&object_entry(
            &key(ProviderId::YandexMusic, None),
            0,
            &track
        )));
        assert!(!can_check_local_twin(&object_entry(
            &key(ProviderId::YandexMusic, Some("revoked-profile")),
            0,
            &track
        )));
        assert!(!can_check_local_twin(&object_entry(
            &key(ProviderId::Jellyfin, None),
            0,
            &track
        )));
        assert!(!can_check_local_twin(&object_entry(
            &key(ProviderId::OpenSubsonic, None),
            0,
            &track
        )));
    }

    #[test]
    fn album_name_alone_is_not_navigation_and_exact_link_keeps_profile() {
        let provider = ProviderId::YandexMusic;
        let reference = ObjectRef::native(provider, ObjectKind::Track, "42".into()).unwrap();
        let mut page = MusicPage::new(reference, "Track".into());
        let key = PlaylistKey::Source {
            provider,
            profile: Some("profile-a".into()),
            id: "track:42".into(),
        };
        page.album = Some("Greatest Hits".into());
        assert!(matches!(
            album_relation(&page, &key),
            Some(("Greatest Hits", None))
        ));
        let edition = ObjectRef::native(provider, ObjectKind::Album, "850".into()).unwrap();
        page.album_ref = Some(edition.clone());
        let (_, Some(Destination::Object(target))) = album_relation(&page, &key).unwrap() else {
            panic!("expected direct album route")
        };
        assert_eq!(target.object, edition);
        assert_eq!(target.profile.as_deref(), Some("profile-a"));
    }
}
