use gpui::{Context, Div, IntoElement, div, prelude::*, px};
use guise::{Button, Icon, IconName, Size, Variant};

use crate::{
    music::ObjectKind,
    playback::QueueEntry,
    playlist::Media,
    ui::{
        MainView,
        components::{entity_link, music::time_label},
        fluid_glass::artwork::Seed,
        music::{
            TRACK_LYRICS_ORDER,
            detail_style::{self, Ink},
            heading,
        },
        playlist::navigation,
        workspace::LocalTrackTarget,
    },
};

use super::{
    hero::{Hero, HeroArtwork},
    track_caption,
    track_header::{ActionContext, direct},
};

impl MainView {
    pub(super) fn track_lyrics_action(
        &self,
        entry: QueueEntry,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        Button::new("music-object-lyrics", crate::tr!("player.lyrics"))
            .variant(Variant::Subtle)
            .size(Size::Xs)
            .tab_order(TRACK_LYRICS_ORDER)
            .track_focus(&self.music.track_lyrics_focus)
            .left_section(Icon::new(IconName::Captions).pixel_size(px(15.)))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.show_track_lyrics(entry.clone(), window, cx)
            }))
    }

    pub(super) fn local_track_detail(
        &self,
        target: &LocalTrackTarget,
        compact: bool,
        content_width: f32,
        short: bool,
        cx: &Context<Self>,
    ) -> Div {
        let key = &target.key;
        let track = &target.track;
        let source = match &track.media {
            Some(Media::File(_)) => Some(crate::tr!("sound.local-file")),
            Some(Media::Url(_)) => Some(crate::tr!("catalog.imported-track")),
            _ => None,
        };
        let high_contrast = self.fluid_high_contrast(cx);
        let ink = Ink::new(true, high_contrast);
        let hero = Hero::new(ObjectKind::Track, content_width, compact || short);
        let current = self.player.read(cx).recording_status(key, track).is_some();
        let file = match &track.media {
            Some(Media::File(file)) => Some(file.as_path()),
            _ => None,
        };
        let title =
            track_caption::display_title(track.localized_title(), file, crate::tr!("panel.track"));
        let body = hero
            .body()
            .child(
                detail_style::catalog_metadata_row()
                    .child(detail_style::eyebrow(
                        crate::tr!("panel.track"),
                        ink,
                        compact || short,
                    ))
                    .children(source.map(|caption| {
                        detail_style::catalog_fact(
                            "music-track-source",
                            caption.to_owned(),
                            ink,
                            compact || short,
                        )
                    })),
            )
            .child(
                hero.title(heading("music-object-title", title.to_owned()), title)
                    .tooltip(guise::tooltip(title.to_owned())),
            )
            .child(entity_link::artist_list(
                div().text_color(ink.secondary),
                "local-track-artist",
                34,
                navigation::artists(key, track),
                |node, id, name, target, order| {
                    entity_link::text(node, id, name, direct(target), order, cx)
                },
            ))
            .children(navigation::album(key, track).map(|(name, destination)| {
                entity_link::text(
                    div().truncate().text_color(ink.secondary),
                    "local-track-album",
                    name,
                    direct(destination),
                    35,
                    cx,
                )
            }))
            .children(
                track
                    .duration
                    .filter(|seconds| *seconds > 0)
                    .map(|seconds| {
                        detail_style::catalog_fact(
                            "music-track-facts",
                            time_label(f64::from(seconds)),
                            ink,
                            compact || short,
                        )
                    }),
            )
            .when(current, |body| {
                body.children(self.player.read(cx).sound_details(false))
            })
            .child(self.track_actions(
                super::object_entry(key, 0, track),
                ActionContext::Local,
                compact || short,
                cx,
            ));
        hero.frame(
            HeroArtwork {
                image: track.artwork.as_deref(),
                banner: None,
                fallback: Seed::queue_track(key, track),
                scale: 1.,
            },
            body,
            None,
            high_contrast,
            self.music_hero_motion(),
        )
    }
}
