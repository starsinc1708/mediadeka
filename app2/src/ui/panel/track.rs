//! The track tab of the right panel: the selected playlist row, otherwise
//! the sounding record.

mod controls;

use std::time::Instant;

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, Role, SpanId, Stateful, Window, div,
    prelude::*, px,
};
use guise::{Icon, IconName};

use crate::{
    playback::{QueueEntry, SoundDetails, SoundSource, can_resolve},
    playlist::PlaylistKey,
    ui::{
        MainView,
        assets::provider_mark,
        components::{
            Activate, button,
            content_state::empty_state,
            entity_link,
            glass_control::Material,
            music::{fluid_cover, time_label},
            scroll_viewport::{Density, FluidScrollViewport},
            scrollbar::ScrollSurface,
        },
        design_system::{
            controls::{ControlState, ControlVariant},
            motion::{MOTION, out_quad},
        },
        fluid_glass::{
            artwork::Seed,
            tokens::{size, space, text},
        },
        labels::readable_date,
        music::{
            detail::hero_motion::{HeroMotion, cover_span, shared_artwork},
            detail_style::Ink,
        },
        playlist::navigation::{self, Destination, track_target},
        theme::playlist::metrics,
        workspace::Page,
    },
};

const INSPECTOR_ARTWORK_SPAN: SpanId = 0x6d65646961696e73;

pub(in crate::ui) fn playlist_track_artwork_span(key: &PlaylistKey, index: usize) -> SpanId {
    cover_span(("playlist-track", Seed::collection(key), index))
}

#[derive(Default)]
pub(super) struct InspectorTransition {
    started: Option<Instant>,
    artwork: Option<HeroMotion>,
    source: Option<SpanId>,
}

impl MainView {
    pub(in crate::ui) fn point_inspector_at_playlist_track(
        &mut self,
        source: SpanId,
        use_artwork: bool,
        window: &Window,
        cx: &Context<Self>,
    ) {
        self.panel.follow_playing_track = false;
        if self.reduced_motion
            || cx.reduce_motion()
            || self.fluid_high_contrast(cx)
            || self.capture_time.is_some()
        {
            return;
        }
        let already_open = self.panel.open && self.panel.tab == crate::storage::PanelTab::Track;
        let artwork = use_artwork
            .then(|| {
                window.rendered_span(if already_open {
                    INSPECTOR_ARTWORK_SPAN
                } else {
                    source
                })
            })
            .flatten()
            .map(|origin| {
                let duration = if already_open {
                    MOTION.fast()
                } else {
                    MOTION.slow()
                };
                HeroMotion::with_duration(origin, INSPECTOR_ARTWORK_SPAN, duration)
            });
        self.panel.inspector = InspectorTransition {
            started: Some(Instant::now()),
            artwork,
            source: artwork.filter(|_| !already_open).map(|_| source),
        };
    }

    pub(in crate::ui) fn inspector_is_moving(&self, source: SpanId) -> bool {
        self.panel.open
            && self.panel.inspector.source == Some(source)
            && self.panel.inspector.artwork.is_some_and(HeroMotion::active)
    }

    pub(super) fn track_section(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let player = self.player.read(cx);
        let playlist_view = self.music_page() == Page::Playlist;
        let controls = self.glass_controls(cx);
        let ink = Ink::new(true, self.fluid_high_contrast(cx));
        let selected = if self.panel.follow_playing_track {
            None
        } else {
            self.selected_playlist_track()
        };
        let subject = selected
            .map(|(key, revision, index, track)| (key, revision, index, track, false))
            .or_else(|| {
                self.panel
                    .inspected_track
                    .as_ref()
                    .filter(|_| !self.panel.follow_playing_track)
                    .map(|entry| {
                        (
                            &entry.playlist,
                            entry.playlist_revision,
                            entry.index,
                            &entry.track,
                            false,
                        )
                    })
            })
            .or_else(|| {
                player.current_entry().map(|entry| {
                    (
                        &entry.playlist,
                        entry.playlist_revision,
                        entry.index,
                        &entry.track,
                        true,
                    )
                })
            });
        let Some((key, revision, index, track, playing)) = subject else {
            return empty_state(
                "right-panel-track-empty",
                crate::tr!("track.not-selected"),
                Some(crate::tr!("track.open-instruction")),
                IconName::Music2,
                cx,
            )
            .into_any_element();
        };
        let playable = can_resolve(key, track);
        let sounding = player.current_entry().is_some_and(|entry| {
            &entry.playlist == key && entry.playlist_revision == revision && entry.index == index
        });
        let url: Option<String> = track_target(key, track).and_then(|target| target.object.url());
        let entry = selected.is_none().then(|| QueueEntry {
            playlist: key.clone(),
            playlist_revision: revision,
            recommendations: Vec::new(),
            index,
            track: track.clone(),
        });
        let compact = window.viewport_size().height < px(500.);
        let (artwork_edge, title_size, title_line) = if compact {
            (76., 19., 24.)
        } else {
            (155., 23., 30.)
        };
        let artwork = fluid_cover(
            track.artwork.as_deref(),
            Seed::track(track),
            artwork_edge,
            8.,
        );
        let transition = &self.panel.inspector;
        let artwork = shared_artwork(artwork, INSPECTOR_ARTWORK_SPAN, transition.artwork);
        let artwork_target = navigation::album(key, track)
            .filter(|(_, target)| matches!(target, Destination::Object(_)))
            .or_else(|| {
                navigation::track_destination(key, track)
                    .map(|target| (track.localized_title(), target))
            });
        let artwork = if let Some((name, target)) = artwork_target {
            entity_link::artwork(
                artwork,
                "playlist-inspector-artwork-link",
                name,
                target,
                Some(INSPECTOR_ARTWORK_SPAN),
                593,
                cx,
            )
        } else {
            artwork
        };
        let opacity = transition.started.map_or(1., |started| {
            let phase = started.elapsed().as_secs_f32() / MOTION.normal().as_secs_f32();
            if phase < 1. && window.is_visible() && window.is_window_active() {
                window.request_animation_frame();
            }
            0.78 + 0.22 * out_quad(phase)
        });
        let short = compact;
        let artwork = div()
            .flex_none()
            .pt(px(if short { 0. } else { space::XS }))
            .child(artwork);
        let text = div()
            .min_w_0()
            .flex()
            .flex_col()
            .opacity(opacity)
            .gap(px(space::XS))
            .child(entity_link::text(
                div()
                    .line_clamp(2)
                    .text_size(px(title_size))
                    .line_height(px(title_line))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink.primary),
                "playlist-inspector-title",
                track.localized_title(),
                navigation::track_destination(key, track),
                594,
                cx,
            ))
            .when(!track.artist.trim().is_empty(), |info| {
                info.child(entity_link::artist_names(
                    div()
                        .text_size(px(text::METADATA))
                        .line_height(px(17.))
                        .text_color(ink.secondary),
                    "playlist-inspector-artist-link",
                    key,
                    track,
                    594,
                    cx,
                ))
            });
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::SM))
            .child(self.inspector_play(playable, playing, index, entry.as_ref(), cx))
            .child(self.like_control("playlist-inspector-like", 595, key, track, cx))
            .child(self.inspector_enqueue(playable, entry, index, cx));
        let overview = div()
            .min_w_0()
            .flex()
            .gap(px(space::MD))
            .when(short, |overview| overview.items_start())
            .when(!short, |overview| overview.flex_col())
            .child(artwork)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(space::SM))
                    .child(text)
                    .child(actions),
            );
        let details = div()
            .border_t_1()
            .opacity(opacity)
            .border_color(ink.rule)
            .pt(px(space::MD))
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(space::SM))
            .children(navigation::album(key, track).map(|(name, target)| {
                property(
                    crate::tr!("track.album"),
                    entity_link::text(
                        div().truncate(),
                        "playlist-inspector-album-link",
                        name,
                        Some(target),
                        596,
                        cx,
                    ),
                    ink,
                )
            }))
            .children(track.duration.map(|duration| {
                property(
                    crate::tr!("track.duration"),
                    time_label(f64::from(duration)),
                    ink,
                )
            }))
            .children(
                track
                    .added
                    .as_deref()
                    .map(|value| property(crate::tr!("track.added"), readable_date(value), ink)),
            )
            .children(key.provider().map(|provider| {
                property(
                    crate::tr!("track.service"),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::XS))
                        .child(provider_mark(provider, 16.))
                        .child(provider.display_name()),
                    ink,
                )
            }));
        let audio = if sounding {
            let (source, report) = player.sound_report();
            source.map(|source| current_sound(source, report, ink))
        } else {
            None
        };
        let split_details =
            short && !super::inline(window) && window.viewport_size().width >= px(760.);
        let metadata = div()
            .flex()
            .gap(px(space::LG))
            .when(!split_details, |metadata| metadata.flex_col())
            .child(details.when(split_details, |column| column.flex_1()))
            .children(audio.map(|audio| audio.when(split_details, |column| column.flex_1())));
        let mut panel = div()
            .id("playlist-inspector")
            .accessibility_id("playlist-inspector")
            .role(Role::Group)
            .aria_label(if playing {
                crate::tr!("player.now-playing")
            } else {
                crate::tr!("track.selected")
            })
            .relative()
            .flex()
            .flex_col()
            .gap(px(if compact { space::SM } else { space::LG }))
            .p(px(space::MD))
            .w_full()
            .bg(gpui::transparent_black())
            .rounded_none()
            .border_0()
            .child(
                div()
                    .text_size(px(text::CAPTION))
                    .text_color(ink.secondary)
                    .child(if playing {
                        crate::tr!("player.now-playing")
                    } else {
                        crate::tr!("track.selected")
                    }),
            )
            .child(overview)
            .child(metadata);
        if let Some(url) = url {
            panel = panel.child(
                div()
                    .border_t_1()
                    .border_color(ink.rule)
                    .pt(px(5.))
                    .when(playlist_view, |links| links.pt(px(metrics::GAP_SMALL)))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        jump(
                            "playlist-inspector-open-source",
                            crate::tr!("track.open-on-service"),
                            IconName::ExternalLink,
                            600,
                            controls,
                        )
                        .on_activate(move |_, _, cx| cx.open_url(&url)),
                    ),
            );
        }
        let body = div()
            .id("right-panel-track-body")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.panel.track_scroll)
            .px(px(space::XS))
            .pb(px(space::MD))
            .child(panel);
        FluidScrollViewport::new(
            body,
            ScrollSurface::Area(self.panel.track_scroll.clone()),
            true,
            Density::Panel,
        )
        .into_any_element()
    }

    fn restart_current(&mut self, cx: &mut Context<Self>) {
        self.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| {
                if let Some(index) = playback.current_index() {
                    playback.play_queued(index);
                }
            })
        });
    }

    fn enqueue_entry(&mut self, entry: QueueEntry, cx: &mut Context<Self>) {
        self.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| playback.append(vec![entry]))
        });
    }
}

fn property(label: &'static str, value: impl IntoElement, ink: Ink) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .text_size(px(13.))
        .child(
            div()
                .w(px(104.))
                .flex_none()
                .text_color(ink.secondary)
                .child(label),
        )
        .child(div().flex_1().min_w_0().truncate().child(value))
}

fn current_sound(source: SoundSource, details: &SoundDetails, ink: Ink) -> Stateful<Div> {
    let label = details.quality.as_ref().map_or_else(
        || source.label().to_owned(),
        |quality| format!("{} · {}", source.label(), quality.label()),
    );
    let rows = div().flex().flex_col().gap(px(space::SM)).child(property(
        crate::tr!("track.source"),
        source.label(),
        ink,
    ));
    div()
        .id("track-panel-sound-details")
        .accessibility_id("track-panel-sound-details")
        .role(Role::Group)
        .aria_label(label)
        .min_w_0()
        .border_t_1()
        .border_color(ink.rule)
        .pt(px(space::MD))
        .child(rows.when_some(details.quality.as_ref(), |rows, quality| {
            rows.child(property(
                crate::tr!("track.format"),
                quality.codec_label(),
                ink,
            ))
            .children(
                quality
                    .bitrate_label()
                    .map(|bitrate| property(crate::tr!("track.bitrate"), bitrate, ink)),
            )
            .child(property(
                crate::tr!("track.frequency"),
                quality.sample_rate_label(),
                ink,
            ))
        }))
}

fn jump(
    id: &'static str,
    label: &'static str,
    glyph: IconName,
    order: isize,
    controls: Material,
) -> Stateful<Div> {
    let link = button(id, label, order)
        .w_full()
        .h(px(29.))
        .px(px(6.))
        .gap(px(8.))
        .rounded(px(6.))
        .text_size(px(13.));
    let icon = Icon::new(glyph).pixel_size(px(15.));
    let chevron = Icon::new(IconName::ChevronRight).pixel_size(px(14.));
    let link = ControlVariant::TextAction.paint(
        link.h(px(size::SM)).px(px(space::SM)).gap(px(space::SM)),
        controls,
        ControlState::default(),
    );
    link.child(icon)
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(chevron)
}
