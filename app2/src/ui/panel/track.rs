//! The track tab of the right panel: the selected playlist row, otherwise
//! the sounding record.

mod controls;
mod report;

use std::time::Instant;

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, Role, SpanId, Stateful, Window, div, point,
    prelude::*, px,
};
use guise::{Icon, IconName};

use crate::{
    playback::{QueueEntry, SoundDetails, SoundSource, can_resolve},
    playlist::{Media, PlaylistKey, PlaylistTrack},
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

struct Subject<'a> {
    key: &'a PlaylistKey,
    revision: Option<u64>,
    index: usize,
    track: &'a PlaylistTrack,
    follows_current: bool,
    list_selection: bool,
}

impl<'a> Subject<'a> {
    fn from_entry(entry: &'a QueueEntry, follows_current: bool) -> Self {
        Self {
            key: &entry.playlist,
            revision: entry.playlist_revision,
            index: entry.index,
            track: &entry.track,
            follows_current,
            list_selection: false,
        }
    }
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
            || window.viewport_size().height < px(500.)
            || !super::inline(window)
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

    fn inspector_subject<'a>(&'a self, cx: &'a Context<Self>) -> Option<Subject<'a>> {
        if !self.panel.follow_playing_track {
            if let Some((key, revision, index, track)) = self.selected_playlist_track() {
                return Some(Subject {
                    key,
                    revision,
                    index,
                    track,
                    follows_current: false,
                    list_selection: true,
                });
            }
            if let Some(entry) = self.panel.inspected_track.as_ref() {
                return Some(Subject::from_entry(entry, false));
            }
        }
        self.player
            .read(cx)
            .current_entry()
            .map(|entry| Subject::from_entry(entry, true))
    }

    pub(super) fn prepare_inspector_scroll(&mut self, cx: &Context<Self>) {
        if !self.panel.open || self.panel.tab != crate::storage::PanelTab::Track {
            return;
        }
        let subject = self.inspector_subject(cx);
        let same = match (&self.panel.track_scroll_subject, &subject) {
            (Some((key, id)), Some(subject)) => key == subject.key && id == &subject.track.id,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.panel.track_scroll_subject =
                subject.map(|subject| (subject.key.clone(), subject.track.id.clone()));
            self.panel.track_scroll.set_offset(point(px(0.), px(0.)));
        }
    }

    pub(super) fn track_section(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let player = self.player.read(cx);
        let playlist_view = self.music_page() == Page::Playlist;
        let controls = self.glass_controls(cx);
        let ink = Ink::new(true, self.fluid_high_contrast(cx));
        let Some(Subject {
            key,
            revision,
            index,
            track,
            follows_current,
            list_selection,
        }) = self.inspector_subject(cx)
        else {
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
        let matches_current = player.current_entry().is_some_and(|entry| {
            &entry.playlist == key
                && entry.playlist_revision == revision
                && entry.index == index
                && entry.track.id == track.id
                && entry.track.media == track.media
        });
        let status = player.playback_status();
        let heading = report::heading(status, matches_current, follows_current);
        let url: Option<String> = track_target(key, track).and_then(|target| target.object.url());
        let entry = (!list_selection).then(|| QueueEntry {
            playlist: key.clone(),
            playlist_revision: revision,
            recommendations: Vec::new(),
            index,
            track: track.clone(),
        });
        let short = window.viewport_size().height < px(500.);
        let compact = short || (super::inline(window) && self.right_panel_width(window) <= 320.);
        let (artwork_edge, title_size, title_line) = if compact {
            (64., 19., 24.)
        } else {
            (124., 23., 30.)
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
            .child(self.inspector_play(playable, follows_current, index, entry.as_ref(), cx))
            .child(self.like_control("playlist-inspector-like", 595, key, track, cx))
            .child(self.inspector_enqueue(playable, entry, index, cx));
        let overview = div()
            .min_w_0()
            .flex()
            .gap(px(space::MD))
            .when(compact, |overview| overview.items_start())
            .when(!compact, |overview| overview.flex_col())
            .child(artwork)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(space::SM))
                    .child(text)
                    .child(actions),
            );
        let provider = match &track.media {
            Some(Media::Provider { provider, .. }) => Some(*provider),
            Some(Media::File(_)) => None,
            _ => key.provider(),
        };
        let local = matches!(&track.media, Some(Media::File(_)));
        let album = navigation::album(key, track);
        let duration = track.duration.filter(|duration| *duration > 0);
        let added = track
            .added
            .as_deref()
            .filter(|value| !value.trim().is_empty());
        let details = (album.is_some()
            || duration.is_some()
            || added.is_some()
            || provider.is_some()
            || local)
            .then(|| {
                div()
                    .border_t_1()
                    .opacity(opacity)
                    .border_color(ink.rule)
                    .pt(px(space::SM))
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(space::XS))
                    .children(album.map(|(name, target)| {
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
                    .children(duration.map(|duration| {
                        property(
                            crate::tr!("track.duration"),
                            time_label(f64::from(duration)),
                            ink,
                        )
                    }))
                    .children(added.map(|value| {
                        property(crate::tr!("track.added"), readable_date(value), ink)
                    }))
                    .children(provider.map(|provider| {
                        property(
                            crate::tr!("track.metadata-source"),
                            div()
                                .flex()
                                .min_w_0()
                                .items_center()
                                .gap(px(space::XS))
                                .child(provider_mark(provider, 16.))
                                .child(div().truncate().child(provider.display_name())),
                            ink,
                        )
                    }))
                    .when(local, |details| {
                        details.child(property(
                            crate::tr!("track.metadata-source"),
                            crate::tr!("library.on-computer"),
                            ink,
                        ))
                    })
            });
        let (source, sound) = player.sound_report();
        let audio = report::source_for_subject(
            status,
            matches_current,
            source,
            sound.audio_profile.as_deref(),
        )
        .map(|(source, profile)| current_sound(source, profile, sound, ink));
        let split_details =
            short && !super::inline(window) && window.viewport_size().width >= px(760.);
        let metadata = (details.is_some() || audio.is_some()).then(|| {
            div()
                .flex()
                .min_w_0()
                .gap(px(space::MD))
                .when(!split_details, |metadata| metadata.flex_col())
                .children(
                    details.map(|details| details.when(split_details, |column| column.flex_1())),
                )
                .children(audio.map(|audio| audio.when(split_details, |column| column.flex_1())))
        });
        let mut panel = div()
            .id("playlist-inspector")
            .accessibility_id("playlist-inspector")
            .role(Role::Group)
            .aria_label(heading)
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
                    .child(heading),
            )
            .child(overview)
            .children(metadata);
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
                .id(label)
                .w(px(104.))
                .flex_none()
                .truncate()
                .tooltip(guise::tooltip(label))
                .text_color(ink.secondary)
                .child(label),
        )
        .child(div().flex_1().min_w_0().truncate().child(value))
}

fn current_sound(
    source: SoundSource,
    profile: Option<&str>,
    details: &SoundDetails,
    ink: Ink,
) -> Stateful<Div> {
    let label = source.label();
    let source_label = profile.map_or_else(|| label.to_owned(), |name| format!("{label} · {name}"));
    let quality = details.quality.as_ref();
    let codec = quality
        .filter(|quality| !quality.codec.trim().is_empty())
        .map(|quality| quality.codec_label());
    let bitrate = quality
        .filter(|quality| quality.bitrate_bps.is_some_and(|bitrate| bitrate > 0))
        .and_then(|quality| quality.bitrate_label());
    let sample_rate = quality
        .filter(|quality| quality.sample_rate_hz > 0)
        .map(|quality| quality.sample_rate_label());
    let decoded = details.decoded_signal.as_ref().filter(|signal| {
        signal.sample_rate_hz > 0 && signal.channels > 0 && !signal.sample_format.trim().is_empty()
    });
    let output = details.output_signal.as_ref().filter(|signal| {
        signal.sample_rate_hz > 0 && signal.channels > 0 && !signal.sample_format.trim().is_empty()
    });
    let measured = codec.is_some()
        || bitrate.is_some()
        || sample_rate.is_some()
        || decoded.is_some()
        || output.is_some();
    div()
        .id("track-panel-sound-details")
        .accessibility_id("track-panel-sound-details")
        .role(Role::Group)
        .aria_label(if measured {
            crate::tr!("player.sound-quality").to_owned()
        } else {
            source_label.clone()
        })
        .min_w_0()
        .border_t_1()
        .border_color(ink.rule)
        .pt(px(space::SM))
        .flex()
        .flex_col()
        .gap(px(space::XS))
        .child(property(
            crate::tr!("track.audio-source"),
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(space::XS))
                .children(
                    source
                        .provider()
                        .map(|provider| provider_mark(provider, 16.)),
                )
                .child(
                    div()
                        .id("track-panel-audio-source-label")
                        .truncate()
                        .tooltip(guise::tooltip(source_label.clone()))
                        .child(source_label),
                ),
            ink,
        ))
        .children(codec.map(|codec| property(crate::tr!("track.codec"), codec, ink)))
        .children(bitrate.map(|bitrate| property(crate::tr!("track.bitrate"), bitrate, ink)))
        .children(sample_rate.map(|rate| property(crate::tr!("track.sample-rate"), rate, ink)))
        .children(
            decoded
                .map(|signal| property(crate::tr!("player.decoded-signal"), signal.label(), ink)),
        )
        .children(
            output.map(|signal| property(crate::tr!("player.output-signal"), signal.label(), ink)),
        )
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
