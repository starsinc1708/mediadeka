use gpui::{Context, Div, ElementId, SharedString, div, prelude::*, px};
use guise::{Button, Size, Variant};

use crate::{
    model::PublicLink,
    music::library::native_watch::Availability,
    playback::QueueEntry,
    playlist::{Media, PlaylistKey},
    runtime,
    storage::StoreError,
    ui::{
        MainView,
        design_system::controls::ControlVariant,
        fluid_glass::tokens::{space, text},
        music::status,
    },
};

use super::{QualityProfile, WatchKind};

impl MainView {
    pub(in crate::ui) fn watch_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        cx: &Context<Self>,
    ) -> Button {
        ControlVariant::SecondaryButton.text_button(
            Button::new(id, label)
                .variant(Variant::Light)
                .size(Size::Xs),
            self.glass_controls(cx),
        )
    }

    pub(in crate::ui) fn watch_card_controls(
        &self,
        link: &PublicLink,
        title: &str,
        details_open: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let kind = WatchKind::from_link(link)?;
        let state = &self.native_library;
        let snapshot = state.snapshot.as_ref();
        let followed = snapshot.is_some_and(|s| {
            s.watches
                .iter()
                .any(|w| w.kind == kind && w.mbid == link.id)
        });
        let label = match (kind, followed) {
            (WatchKind::Artist, false) => crate::tr!("watch.follow-artist"),
            (WatchKind::Artist, true) => crate::tr!("watch.unfollow-artist"),
            (WatchKind::ReleaseGroup, false) => crate::tr!("watch.follow-group"),
            (WatchKind::Edition, false) => crate::tr!("watch.follow-edition"),
            (_, true) => crate::tr!("watch.unfollow-release"),
        };
        let id = link.id.clone();
        let title = title.to_owned();
        let enable = snapshot.is_some() && state.write.is_none() && state.read.is_none();
        let button = self
            .watch_button("native-follow", label, cx)
            .tab_order(34)
            .disabled(!enable)
            .on_click(cx.listener(move |view, _, _, cx| {
                let id = id.clone();
                let title = title.clone();
                view.change_native_library(
                    move |store| store.set_native_watch(kind, &id, &title, !followed),
                    !followed,
                    cx,
                );
            }));
        let button = if let Some(focus) = &state.follow_focus {
            button.track_focus(focus)
        } else {
            button
        };
        let release = snapshot.and_then(|s| {
            s.releases
                .iter()
                .chain(s.edition.iter())
                .find(|r| r.kind == kind && r.mbid == link.id)
        });
        let play =
            release
                .filter(|r| {
                    r.kind == WatchKind::Edition
                        && r.present > 0
                        && matches!(
                            r.availability,
                            Availability::Available | Availability::Partial
                        )
                })
                .map(|r| {
                    let mbid = r.mbid.clone();
                    self.watch_button("native-play-local", crate::tr!("watch.play-local"), cx)
                        .disabled(state.playback.is_some())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.play_local_edition(mbid.clone(), cx)
                        }))
                });
        Some(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::XS))
                        .child(button)
                        .children(play),
                )
                .when(
                    details_open
                        && kind == WatchKind::Edition
                        && snapshot.is_some()
                        && release.is_none(),
                    |root| {
                        root.child(
                            status("native-watch-unknown", crate::tr!("watch.unverified"))
                                .text_size(px(text::CAPTION)),
                        )
                    },
                )
                .children(release.filter(|_| details_open).map(|r| {
                    status("native-watch-progress", super::releases::progress(r))
                        .text_size(px(text::CAPTION))
                }))
                .children(state.error.as_ref().map(|message| {
                    status("native-watch-card-error", message.clone()).text_size(px(text::CAPTION))
                })),
        )
    }

    fn play_local_edition(&mut self, mbid: String, cx: &mut Context<Self>) {
        let Some(store) = self.native_library.store.clone() else {
            return;
        };
        let selection = self.workspace.routes.selection().0;
        let revision = self.player.read(cx).queue_playback_revision();
        self.native_library.playback = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    let mut entries = Vec::new();
                    for path in store.native_watch_local_paths(&mbid)? {
                        let Some(name) = path.to_str() else { continue };
                        if !path.is_file() {
                            continue;
                        }
                        if let Some((id, track)) = store.local_library_track(name)?
                            && matches!(&track.media,Some(Media::File(file)) if *file==path)
                        {
                            entries.push(QueueEntry {
                                playlist: PlaylistKey::Local(id),
                                playlist_revision: None,
                                recommendations: Vec::new(),
                                index: entries.len(),
                                track,
                            });
                        }
                    }
                    Ok::<_, StoreError>(entries)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.native_library.playback = None;
                if view.workspace.routes.selection().0 != selection
                    || view.player.read(cx).queue_playback_revision() != revision
                {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(entries) if !entries.is_empty() => view.player.update(cx, |bar, cx| {
                        bar.command(cx, |player| player.play(entries, 0))
                    }),
                    Ok(_) => {
                        view.native_library.error =
                            Some(crate::tr!("watch.files-not-found").into());
                        view.reload_native_library(cx);
                    }
                    Err(error) => view.native_library.error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn watch_frequency_control(
        &self,
        interactive: bool,
        cx: &Context<Self>,
    ) -> Div {
        let state = &self.native_library;
        let interval = state.snapshot.as_ref().map(|s| s.interval);
        let enabled = interactive && interval.is_some() && state.write.is_none();
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::XS))
            .child(
                div()
                    .child(crate::tr!("watch.refresh-frequency"))
                    .text_size(px(text::CARD_TITLE)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::XS))
                    .children(
                        [6u32, 24, 72, 168]
                            .into_iter()
                            .enumerate()
                            .map(|(i, hours)| {
                                let selected = interval == Some(hours);
                                self.watch_button(
                                    ("native-watch-interval", i),
                                    crate::trf!("watch.hours", hours),
                                    cx,
                                )
                                .disabled(!enabled || selected)
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.change_native_library(
                                            move |store| {
                                                store.set_native_watch_interval_hours(hours)
                                            },
                                            false,
                                            cx,
                                        )
                                    },
                                ))
                            }),
                    )
                    .child(
                        self.watch_button("native-watch-refresh", crate::tr!("watch.check"), cx)
                            .disabled(
                                !enabled
                                    || state.job.is_some()
                                    || state.snapshot.as_ref().is_none_or(|s| s.watches.is_empty()),
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.change_native_library(
                                    |store| store.native_watch_refresh_now(),
                                    true,
                                    cx,
                                )
                            })),
                    ),
            )
            .children(interval.map(|hours| {
                status(
                    "native-watch-interval-current",
                    crate::trf!("watch.current-frequency", hours),
                )
                .text_size(px(text::CAPTION))
            }))
            .children(state.error.as_ref().map(|e| {
                status("native-watch-settings-error", e.clone()).text_size(px(text::CAPTION))
            }))
    }

    pub(super) fn quality_controls(&self, cx: &Context<Self>) -> Div {
        let state = &self.native_library;
        div()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::XS))
            .child(
                div()
                    .text_size(px(text::CAPTION))
                    .child(crate::tr!("watch.quality")),
            )
            .children(
                [
                    (QualityProfile::Any, crate::tr!("watch.any-quality")),
                    (QualityProfile::Flac, "FLAC"),
                    (QualityProfile::Mp3, "MP3"),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (kind, label))| {
                    self.watch_button(("native-watch-quality", i), label, cx)
                        .disabled(
                            state.write.is_some()
                                || state.snapshot.as_ref().is_none_or(|s| s.quality == kind),
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.change_native_library(
                                move |store| store.set_native_watch_quality_profile(kind),
                                false,
                                cx,
                            )
                        }))
                }),
            )
    }
}
