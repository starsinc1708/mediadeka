use gpui::{
    AnyElement, App, Context, Div, IntoElement, Role, Stateful, Task, Window, div, prelude::*, px,
};

use crate::{
    music::{
        likes::LikeIdentity,
        recommendations::{Reaction, hybrid::Basis, set_reaction, taste::Reason},
    },
    playback::{QueueEntry, RecommendationOrigin},
    storage::Store,
    ui::{
        MainView,
        components::Activate,
        design_system::icons,
        fluid_glass::tokens::text,
        theme::{primary, secondary},
    },
};

#[derive(Default)]
pub(super) struct FeedbackUi {
    task: Option<Task<()>>,
    pending_local_hide: bool,
    notice: Option<(LikeIdentity, String)>,
}

fn queue_action(
    id: &'static str,
    label: &'static str,
    order: isize,
    enabled: bool,
    cx: &App,
    activate: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> AnyElement {
    icons::text_action(id, label, None, false, text::CAPTION, order, enabled, cx)
        .when(!enabled, |button| {
            button.a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
        })
        .when(enabled, |button| button.on_activate(activate))
        .into_any_element()
}

impl FeedbackUi {
    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.task.is_some()
    }

    pub(super) fn local_hide_pending(&self) -> bool {
        self.pending_local_hide && self.is_saving()
    }
}

fn hides_local_mix_recording(identity: &LikeIdentity, reaction: Reaction) -> bool {
    reaction == Reaction::Hide && identity.provider.is_none() && identity.profile.is_none()
}

fn feedback_status(id: &'static str, message: &str) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Status)
        .aria_label(message.to_owned())
        .text_size(px(11.))
        .text_color(secondary())
        .child(message.to_owned())
}

pub(in crate::ui::home) fn explanation(reasons: &[Basis]) -> Option<String> {
    reasons
        .iter()
        .filter_map(|reason| {
            Some(match reason {
                Basis::Requested => (0, crate::tr!("home.why-requested").to_owned()),
                Basis::Taste(Reason::LikedRecording) => {
                    (1, crate::tr!("home.why-liked").to_owned())
                }
                Basis::PreferredArtist => (2, crate::tr!("home.why-preferred-artist").to_owned()),
                Basis::Taste(Reason::Genre(name)) => {
                    (3, crate::trf!("home.why-genre", name = name))
                }
                Basis::Taste(Reason::SimilarArtist(name)) => {
                    (3, crate::trf!("home.why-similar-artist", name = name))
                }
                Basis::Taste(Reason::LikedArtist(name) | Reason::KnownArtist(name)) => {
                    (4, crate::trf!("home.why-artist", name = name))
                }
                Basis::History(count) => (5, crate::trf!("home.why-starts", count = count)),
                Basis::ListenBrainz => (6, crate::tr!("home.why-listenbrainz").to_owned()),
                Basis::AcousticSimilarity => (6, crate::tr!("home.why-acoustic").to_owned()),
                Basis::NotInRecentHistory => (7, crate::tr!("home.why-unheard").to_owned()),
                Basis::LocalLibrary => (8, crate::tr!("home.why-library").to_owned()),
                Basis::NativePlaylist | Basis::Taste(_) => return None,
            })
        })
        .min_by_key(|(priority, _)| *priority)
        .map(|(_, text)| text)
}

fn recommendation_text(
    engine: Option<String>,
    origin: Option<&RecommendationOrigin>,
) -> Option<String> {
    let source = origin.map(|origin| {
        if origin.playlist.trim().is_empty() {
            crate::trf!(
                "home.why-provider",
                provider = origin.provider.display_name()
            )
        } else {
            let name: String = origin.playlist.trim().chars().take(100).collect();
            crate::trf!(
                "home.why-playlist",
                provider = origin.provider.display_name(),
                name = name
            )
        }
    });
    match (engine, source) {
        (Some(reason), Some(source)) => {
            Some(crate::trf!("home.why-reason-with-source", reason, source))
        }
        (reason, source) => reason.or(source),
    }
}

#[cfg(test)]
#[test]
fn recommendation_text_preserves_independent_reason_and_source() {
    let origin = RecommendationOrigin {
        provider: crate::providers::ProviderId::Spotify,
        playlist_id: "fixture".into(),
        playlist: "Acoustic sampler".into(),
    };
    for locale in crate::localization::Locale::ALL {
        crate::localization::activate(locale);
        let reason = explanation(&[Basis::Requested]).unwrap();
        let both = recommendation_text(Some(reason.clone()), Some(&origin)).unwrap();
        assert!(both.contains(&reason));
        assert!(both.contains("Spotify"));
        assert!(both.contains("Acoustic sampler"));
        let origin_only =
            recommendation_text(explanation(&[Basis::NativePlaylist]), Some(&origin)).unwrap();
        assert!(origin_only.contains("Acoustic sampler"));
        assert!(!origin_only.contains(&reason));
        assert_eq!(
            recommendation_text(Some(reason.clone()), None),
            Some(reason)
        );
        assert_eq!(recommendation_text(None, None), None);
    }
}

impl MainView {
    pub(in crate::ui) fn recommendation_reaction_pending(&self) -> bool {
        self.home.mix.feedback.is_saving()
    }

    pub(in crate::ui) fn queue_recommendation_controls(&self, cx: &Context<Self>) -> Option<Div> {
        let running = self.recommendation_wave_running();
        let radio = self.contextual_radio_running();
        let radio_notice = self.home.mix.radio_notice.as_deref();
        let bar = self.player.read(cx);
        let revision = bar.queue_replacement_revision();
        let current = bar.current();
        let identity =
            current.and_then(|entry| LikeIdentity::from_track(&entry.playlist, &entry.track));
        let reason = current.and_then(|entry| self.recommendation_explanation(entry, revision));
        let recommended = current.filter(|entry| {
            identity.is_some() && (reason.is_some() || !entry.recommendations.is_empty())
        });
        if !running && !radio && radio_notice.is_none() && recommended.is_none() {
            return None;
        }
        let mix = &self.home.mix;
        let busy = mix.feedback.is_saving() || mix.starting.is_some();
        let actions = recommended.into_iter().flat_map(|entry| {
            [
                (
                    "queue-recommendation-more",
                    crate::tr!("home.more-like-this"),
                    Reaction::MoreLikeThis,
                ),
                (
                    "queue-recommendation-hide",
                    crate::tr!("home.hide-recommendation"),
                    Reaction::Hide,
                ),
            ]
            .into_iter()
            .enumerate()
            .map(move |(index, (id, label, reaction))| {
                let target = entry.clone();
                queue_action(
                    id,
                    label,
                    610 + index as isize,
                    !busy,
                    cx,
                    cx.listener(move |view, _, _, cx| {
                        view.save_queue_reaction(target.clone(), revision, reaction, cx)
                    }),
                )
            })
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .pb(px(6.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .children(actions)
                        .when(running, |row| {
                            row.child(queue_action(
                                "queue-wave-stop",
                                crate::tr!("home.wave-stop"),
                                612,
                                true,
                                cx,
                                cx.listener(|view, _, window, cx| {
                                    view.stop_recommendation_wave(cx);
                                    window.focus(&view.focus, cx);
                                }),
                            ))
                        })
                        .when(radio, |row| {
                            row.child(queue_action(
                                "queue-radio-stop",
                                crate::tr!("home.radio-stop"),
                                613,
                                true,
                                cx,
                                cx.listener(|view, _, window, cx| {
                                    view.stop_contextual_radio(cx);
                                    window.focus(&view.focus, cx);
                                }),
                            ))
                        }),
                )
                .children(reason.map(|text| feedback_status("queue-mix-reason", &text)))
                .children(radio_notice.map(|notice| feedback_status("queue-radio-status", notice)))
                .children(
                    mix.feedback
                        .notice
                        .as_ref()
                        .filter(|(identity, _)| {
                            recommended
                                .and_then(|entry| {
                                    LikeIdentity::from_track(&entry.playlist, &entry.track)
                                })
                                .as_ref()
                                == Some(identity)
                        })
                        .map(|(_, message)| {
                            feedback_status("queue-recommendation-status", message)
                        }),
                ),
        )
    }

    pub(in crate::ui::home) fn home_recommendation_context(
        &self,
        sources: &[&crate::ui::home::FeedSource],
        compact: bool,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let bar = self.player.read(cx);
        let revision = bar.queue_replacement_revision();
        let entry = bar.current()?;
        let local = self.home.space.is_local() || self.home.space.is_all();
        let visible = match entry.playlist.connected_source() {
            None => local && matches!(entry.playlist, crate::playlist::PlaylistKey::Local(_)),
            Some((provider, Some(profile))) => sources.iter().any(|source| {
                source.provider == provider && source.profile.as_deref() == Some(profile)
            }),
            Some((_, None)) => false,
        };
        if !visible {
            return None;
        }
        let reason = self.recommendation_explanation(entry, revision)?;
        let identity = LikeIdentity::from_track(&entry.playlist, &entry.track);
        let mix = &self.home.mix;
        let allow_actions = !self.panel_is_open_on_queue() && identity.is_some();
        let busy = mix.feedback.is_saving() || mix.starting.is_some();
        let actions = [
            (
                "home-recommendation-more",
                crate::tr!("home.more-like-this"),
                Reaction::MoreLikeThis,
            ),
            (
                "home-recommendation-hide",
                crate::tr!("home.hide-recommendation"),
                Reaction::Hide,
            ),
        ];
        Some(
            div()
                .id("home-recommendation-context")
                .role(Role::Group)
                .aria_label(crate::tr!("home.why-this-track"))
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(text::CAPTION))
                        .text_color(secondary())
                        .child(crate::tr!("home.why-this-track")),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(text::BODY))
                        .text_color(primary())
                        .child(entry.track.localized_title().to_owned()),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(text::CAPTION))
                        .text_color(secondary())
                        .when(compact, |label| label.line_clamp(2).text_ellipsis())
                        .child(reason),
                )
                .when(allow_actions, |row| {
                    row.child(
                        div().flex().flex_wrap().gap(px(4.)).children(
                            actions.into_iter().enumerate().map(
                                |(index, (id, label, reaction))| {
                                    let target = entry.clone();
                                    queue_action(
                                        id,
                                        label,
                                        39 + index as isize,
                                        !busy,
                                        cx,
                                        cx.listener(move |view, _, _, cx| {
                                            view.save_queue_reaction(
                                                target.clone(),
                                                revision,
                                                reaction,
                                                cx,
                                            );
                                        }),
                                    )
                                },
                            ),
                        ),
                    )
                })
                .children(
                    mix.feedback
                        .notice
                        .as_ref()
                        .filter(|(target, _)| identity.as_ref() == Some(target))
                        .map(|(_, message)| feedback_status("home-recommendation-status", message)),
                ),
        )
    }

    fn recommendation_explanation(&self, entry: &QueueEntry, replacement: u64) -> Option<String> {
        let identity = LikeIdentity::from_track(&entry.playlist, &entry.track);
        let engine = self
            .home
            .mix
            .reasons
            .as_ref()
            .filter(|(revision, _)| *revision == replacement)
            .and_then(|(_, candidates)| {
                candidates
                    .iter()
                    .find(|(id, _)| Some(id) == identity.as_ref())
            })
            .and_then(|(_, reasons)| explanation(reasons));
        recommendation_text(engine, entry.recommendations.first())
    }

    fn save_queue_reaction(
        &mut self,
        target: QueueEntry,
        revision: u64,
        reaction: Reaction,
        cx: &mut Context<Self>,
    ) {
        let player = self.player.read(cx);
        if player.queue_replacement_revision() != revision
            || !player
                .current()
                .is_some_and(|entry| entry.same_recording(&target))
        {
            return;
        }
        let mix = &mut self.home.mix;
        if mix.feedback.is_saving() || mix.starting.is_some() {
            return;
        }
        let Some(identity) = LikeIdentity::from_track(&target.playlist, &target.track) else {
            return;
        };
        mix.wave.cancel_refill();
        mix.feedback.notice = None;
        let local_hide = hides_local_mix_recording(&identity, reaction);
        mix.feedback.pending_local_hide = local_hide;
        mix.feedback.task = Some(cx.spawn(async move |view, cx| {
            let stored = crate::runtime::database()
                .spawn(move || set_reaction(&Store::open_default()?, &target, reaction))
                .await;
            let _ = view.update(cx, |view, cx| {
                if stored.is_ok() && local_hide {
                    view.daily_local_recommendation_hidden(&identity, cx);
                }
                let feedback = &mut view.home.mix.feedback;
                feedback.task = None;
                feedback.pending_local_hide = false;
                feedback.notice = Some((
                    identity,
                    match stored {
                        Ok(()) => match reaction {
                            Reaction::MoreLikeThis => crate::tr!("home.saved-more-like-this"),
                            Reaction::Hide => crate::tr!("home.saved-hide"),
                        },
                        Err(error) => {
                            eprintln!("Не удалось сохранить реакцию Mediadeka: {error}");
                            crate::tr!("home.reaction-failed")
                        }
                    }
                    .into(),
                ));
                view.recommendation_player_changed(cx);
                view.autoplay_player_changed(cx);
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        self.autoplay_player_changed(cx);
        cx.notify();
    }
}

#[cfg(test)]
#[test]
fn only_local_hide_is_a_daily_play_barrier() {
    use crate::providers::ProviderId;

    let local = LikeIdentity {
        provider: None,
        profile: None,
        id: "same".into(),
    };
    let other_profile = LikeIdentity {
        profile: Some("other".into()),
        ..local.clone()
    };
    let provider = LikeIdentity {
        provider: Some(ProviderId::YandexMusic),
        profile: Some("account".into()),
        ..local.clone()
    };
    assert!(hides_local_mix_recording(&local, Reaction::Hide));
    assert!(!hides_local_mix_recording(&local, Reaction::MoreLikeThis));
    assert!(!hides_local_mix_recording(&other_profile, Reaction::Hide));
    assert!(!hides_local_mix_recording(&provider, Reaction::Hide));
}
