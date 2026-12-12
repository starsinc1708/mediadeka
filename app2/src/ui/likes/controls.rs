use crate::{tr, trf};

use std::{rc::Rc, time::Duration};

use gpui::{App, Context, Div, ElementId, KeyDownEvent, MouseButton, Window, div, prelude::*};
use guise::IconName;

use crate::{
    music::{
        library::Scope,
        likes::{LikeIdentity, Subject},
    },
    playlist::{PlaylistKey, PlaylistTrack},
    ui::{
        MainView,
        components::music::compact_control,
        design_system::{
            controls::{self, ControlState, ControlVariant},
            icons::{self, Glyph},
        },
        theme::playlist,
        workspace::Page,
    },
};

use super::{Gesture, LikeAction, LikeUi, Provider, effective_defaults};

const PRESS_DURATION: Duration = Duration::from_millis(450);

impl LikeUi {
    fn row_mark(
        &self,
        identities: &[LikeIdentity],
        destination: Provider,
        profile: Option<&str>,
    ) -> Option<bool> {
        if self.profile(destination) != profile {
            return None;
        }
        identities
            .iter()
            .find_map(|identity| self.pending_mark(identity, destination, profile))
            .or_else(|| {
                identities
                    .iter()
                    .filter_map(|identity| self.cached_marks.get(identity)?.get(&destination))
                    .max_by_key(|mark| mark.revision)
                    .map(|mark| mark.liked)
            })
    }
}

impl MainView {
    pub(in crate::ui) fn track_destination_mark(
        &self,
        identities: &[LikeIdentity],
        scope: &Scope,
        known_liked: bool,
    ) -> bool {
        let destination = scope.provider();
        let profile = match scope {
            Scope::Local => None,
            Scope::Provider { profile, .. } => Some(profile.as_str()),
        };
        self.likes
            .row_mark(identities, destination, profile)
            .unwrap_or_else(|| {
                known_liked
                    || identities.iter().any(|identity| {
                        (destination.is_none()
                            || (identity.provider == destination
                                && identity.profile.as_deref() == profile))
                            && self
                                .playlist
                                .favorites
                                .destination_mark(identity, destination)
                                == Some(true)
                    })
            })
    }

    pub(in crate::ui) fn track_like_action(
        &self,
        key: &PlaylistKey,
        track: &PlaylistTrack,
        known_liked: &[Provider],
    ) -> Option<LikeAction> {
        self.track_like_state(key, track, known_liked)
            .map(|(action, _)| action)
    }

    pub(in crate::ui) fn track_like_state(
        &self,
        key: &PlaylistKey,
        track: &PlaylistTrack,
        known_liked: &[Provider],
    ) -> Option<(LikeAction, bool)> {
        let identity = LikeIdentity::from_track(key, track)?;
        let marks = self.likes.cached_marks.get(&identity);
        let selected = effective_defaults(&self.likes.defaults, |id| {
            id.is_none_or(|provider| self.likes.accounts.contains_key(&provider))
        });
        let (mut saved, mut total) = (0usize, 0usize);
        let action = LikeAction::for_destinations(selected, |destination| {
            total += 1;
            let mark = self
                .likes
                .pending_mark(&identity, destination, self.likes.profile(destination))
                .or_else(|| marks.and_then(|marks| marks.get(&destination).map(|mark| mark.liked)))
                .or_else(|| known_liked.contains(&destination).then_some(true))
                .or_else(|| {
                    self.playlist
                        .favorites
                        .destination_mark(&identity, destination)
                });
            saved += usize::from(mark == Some(true));
            mark
        });
        let partial = saved > 0 && saved < total;
        Some((
            if self.likes.has_pending(&identity) {
                LikeAction::Pending {
                    marked: action == LikeAction::Remove,
                }
            } else {
                action
            },
            partial,
        ))
    }

    pub(in crate::ui) fn like_control(
        &self,
        id: impl Into<ElementId>,
        order: isize,
        key: &PlaylistKey,
        track: &PlaylistTrack,
        cx: &Context<Self>,
    ) -> Div {
        self.like_control_with_mark(id, order, key, track, &[], cx)
    }

    pub(in crate::ui) fn like_control_with_mark(
        &self,
        id: impl Into<ElementId>,
        order: isize,
        key: &PlaylistKey,
        track: &PlaylistTrack,
        known_liked: &[Provider],
        cx: &Context<Self>,
    ) -> Div {
        let subject = Subject::new(key, track);
        let (liked, partial) = self
            .track_like_state(key, track, known_liked)
            .map_or((None, false), |(action, partial)| (Some(action), partial));
        let snapshot = self.library_action_token();
        like_button(
            id,
            order,
            "",
            liked,
            partial,
            self.music_page() == Page::Playlist,
            cx as &App,
            cx.listener(move |view, gesture, window, cx| {
                if view.accepts_library_action(snapshot.as_ref())
                    && let Some(subject) = &subject
                {
                    view.like_gesture(subject.clone(), *gesture, window, cx);
                }
            }),
        )
    }

    pub(in crate::ui) fn like_gesture(
        &mut self,
        subject: Subject,
        gesture: Gesture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match gesture {
            Gesture::BeginPress => {
                self.likes.held = None;
                let snapshot = self.library_action_token();
                self.likes.pressed = Some(cx.spawn_in(window, async move |view, cx| {
                    cx.background_executor().timer(PRESS_DURATION).await;
                    let _ = view.update_in(cx, |view, window, cx| {
                        if !view.accepts_library_action(snapshot.as_ref()) {
                            return;
                        }
                        view.likes.held = Some(subject.identity.clone());
                        view.open_like_destinations(subject, false, window, cx);
                    });
                }));
            }
            Gesture::EndPress => self.likes.pressed = None,
            Gesture::Open => {
                self.likes.pressed = None;
                self.open_like_destinations(subject, false, window, cx);
            }
            Gesture::Activate => {
                self.likes.pressed = None;
                if self.likes.held.take().as_ref() != Some(&subject.identity) {
                    self.open_like_destinations(subject, true, window, cx);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn like_button(
    id: impl Into<ElementId>,
    order: isize,
    subject_label: &str,
    liked: Option<LikeAction>,
    partial: bool,
    playlist_presentation: bool,
    fluid: &App,
    action: impl Fn(&Gesture, &mut Window, &mut App) + 'static,
) -> Div {
    let enabled = liked.is_some();
    let filled = matches!(
        liked,
        Some(LikeAction::Remove | LikeAction::Pending { marked: true })
    );
    let active = filled || partial;
    let pending = matches!(liked, Some(LikeAction::Pending { .. }));
    let id = id.into();
    let label = match liked {
        Some(LikeAction::Remove) => trf!("likes.remove-subject", subject = subject_label),
        Some(LikeAction::Save) => trf!("likes.save-subject", subject = subject_label),
        Some(LikeAction::Choose) => tr!("likes.destinations").into(),
        Some(LikeAction::Check) => tr!("likes.edit-mark").into(),
        Some(LikeAction::Pending { .. }) => tr!("likes.pending").into(),
        None => tr!("likes.unavailable").into(),
    };
    let action = Rc::new(action);
    let click = action.clone();
    let right = action.clone();
    let hold = action.clone();
    let up = action.clone();
    let outside = action.clone();
    div()
        .flex_none()
        .child(
            div()
                .id((id.clone(), "row-visibility"))
                .when(
                    playlist_presentation
                        && enabled
                        && !active
                        && !controls::material(fluid).contrast(),
                    |control| {
                        control
                            .focusable()
                            .tab_stop(false)
                            .opacity(0.65)
                            .group_hover(crate::ui::components::track_row::HOVER_GROUP, |control| {
                                control.opacity(1.)
                            })
                            .in_focus(|control| control.opacity(1.))
                    },
                )
                .child(
                    compact_control(id.clone(), label, IconName::Heart, order, enabled, active)
                        .when(playlist_presentation, |button| {
                            button
                                .pixel_size(gpui::px(playlist::metrics::CONTROL_SMALL))
                                .color(gpui::Hsla::from(gpui::rgb(if active {
                                    playlist::SIGNAL
                                } else {
                                    playlist::INK_SECONDARY
                                })))
                        })
                        .toggled(active)
                        .surface_style(ControlVariant::GhostIcon.surface(
                            controls::material(fluid),
                            ControlState {
                                active,
                                ..ControlState::default()
                            },
                        ))
                        .glyph_content(icons::animated_glyph(
                            id,
                            Glyph::Like,
                            filled,
                            16.,
                            None,
                            fluid,
                        ))
                        .when(enabled, |button| {
                            button
                                .accessible_description(tr!("likes.open-destinations"))
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    if !pending {
                                        click(&Gesture::Activate, window, cx);
                                    }
                                })
                        }),
                ),
        )
        .when(enabled, |wrapper| {
            wrapper
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    right(&Gesture::Open, window, cx);
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    hold(&Gesture::BeginPress, window, cx)
                })
                .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                    up(&Gesture::EndPress, window, cx)
                })
                .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                    outside(&Gesture::EndPress, window, cx)
                })
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if (event.keystroke.key == "f10" && event.keystroke.modifiers.shift)
                        || event.keystroke.key == "menu"
                    {
                        cx.stop_propagation();
                        action(&Gesture::Open, window, cx);
                    }
                })
        })
}

#[cfg(test)]
#[test]
fn row_like_marks_use_the_current_profile_before_projected_members() {
    use std::sync::{Arc, atomic::AtomicBool};

    use crate::providers::ProviderId::{Spotify, YouTubeMusic};

    use super::{PendingWrite, Work};

    let spotify = LikeIdentity {
        provider: Some(Spotify),
        profile: Some("current".into()),
        id: "spotify-track".into(),
    };
    let youtube = LikeIdentity {
        provider: Some(YouTubeMusic),
        profile: Some("youtube-account".into()),
        id: "youtube-track".into(),
    };
    let identities = [spotify.clone(), youtube.clone()];
    let destination = Some(Spotify);
    let mut likes = LikeUi::default();
    likes.accounts.insert(Spotify, "current".into());
    let menu_revision = likes.next_mark_revision();
    likes.cache_mark_snapshot(spotify.clone(), menu_revision, [(destination, true)]);
    likes.writes.insert(
        (youtube.clone(), destination),
        PendingWrite {
            work: Work {
                cancelled: Arc::new(AtomicBool::new(false)),
                _task: gpui::Task::ready(()),
            },
            profile: Some("current".into()),
            liked: false,
            staging: false,
            retry_at: None,
        },
    );
    let projected_spotify_mark = true;
    assert!(
        !likes
            .row_mark(&identities, destination, Some("current"))
            .unwrap_or(projected_spotify_mark)
    );
    assert_eq!(
        likes.row_mark(&identities, destination, Some("other")),
        None
    );

    likes.writes.clear();
    likes.cache_confirmed_marks([youtube.clone()], destination, false);
    for index in 0..126 {
        let revision = likes.next_mark_revision();
        likes.cache_mark_snapshot(
            LikeIdentity {
                id: format!("other-track-{index}"),
                ..spotify.clone()
            },
            revision,
            [(destination, true)],
        );
    }
    likes.cache_mark_snapshot(spotify.clone(), menu_revision, [(destination, true)]);
    assert!(
        !likes
            .row_mark(&identities, destination, Some("current"))
            .unwrap_or(projected_spotify_mark)
    );

    let menu_revision = likes.next_mark_revision();
    likes.cache_mark_snapshot(spotify, menu_revision, [(destination, false)]);
    likes.cache_confirmed_marks([youtube.clone()], destination, true);
    likes.cache_mark_snapshot(youtube, menu_revision, [(destination, false)]);
    assert_eq!(
        likes.row_mark(&identities, destination, Some("current")),
        Some(true)
    );

    likes.remove_account(Spotify);
    likes.accounts.insert(Spotify, "other".into());
    assert_eq!(
        likes.row_mark(&identities, destination, Some("other")),
        None
    );
}

#[cfg(test)]
#[test]
fn removing_the_row_representative_preserves_the_confirmed_mark_on_its_alias() {
    use crate::providers::ProviderId::{Spotify, YouTubeMusic};

    let spotify = LikeIdentity {
        provider: Some(Spotify),
        profile: Some("spotify-account".into()),
        id: "spotify-track".into(),
    };
    let youtube = LikeIdentity {
        provider: Some(YouTubeMusic),
        profile: Some("youtube-account".into()),
        id: "youtube-track".into(),
    };
    let destination = Some(Spotify);
    let mut likes = LikeUi::default();
    likes.accounts.insert(Spotify, "spotify-account".into());
    let menu_revision = likes.next_mark_revision();
    likes.cache_mark_snapshot(youtube.clone(), menu_revision, [(destination, true)]);
    likes.cache_confirmed_marks([spotify, youtube.clone()], destination, false);

    assert_eq!(
        likes.row_mark(&[youtube], destination, Some("spotify-account")),
        Some(false)
    );
}
