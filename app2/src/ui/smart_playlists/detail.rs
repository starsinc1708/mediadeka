use gpui::{Context, Div, Role, Window, div, prelude::*, px};

use crate::{
    tr,
    ui::{
        MainView,
        components::music::fluid_cover_slot,
        fluid_glass::tokens::{size, space},
        music::{detail_style, heading, status},
    },
};

impl MainView {
    pub(in crate::ui) fn smart_playlist_detail(
        &self,
        count_label: String,
        selection: Option<Div>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let playlist = self.smart_playlist();
        let name = playlist.map_or(tr!("smart-playlist.title"), |playlist| {
            playlist.name.as_str()
        });
        let content = self.adaptive_content(window);
        let compact = content.compact() || window.viewport_size().height < px(560.);
        let metrics = detail_style::HeroSize::catalog(content.width, compact);
        let high_contrast = self.fluid_high_contrast(cx);
        let ink = detail_style::Ink::new(true, high_contrast);
        let radius = (metrics.cover * 0.035).clamp(6., 12.);
        let actions = playlist.map(|playlist| {
            div()
                .min_w_0()
                .min_h(px(size::SM))
                .child(selection.unwrap_or_else(|| self.smart_detail_actions(playlist, cx)))
        });
        let (compact_actions, wide_actions) = if compact {
            (actions, None)
        } else {
            (None, actions)
        };
        let details = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(if compact { space::XS } else { space::SM }))
            .child(detail_style::eyebrow(
                tr!("library.smart-playlist"),
                ink,
                compact,
            ))
            .child(detail_style::title(
                heading("smart-playlist-title", name.to_owned())
                    .tooltip(guise::tooltip(name.to_owned())),
                detail_style::title_size(metrics.title, name),
                2,
            ))
            .when_some(playlist, |body, playlist| {
                body.child(
                    detail_style::catalog_metadata_row()
                        .children(playlist.rules.source.provider().map(|provider| {
                            detail_style::source_mark("smart-playlist-source", provider)
                        }))
                        .child(detail_style::catalog_fact(
                            "smart-playlist-count",
                            count_label,
                            ink,
                            compact,
                        )),
                )
            })
            .children(wide_actions);
        div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(metrics.gap))
                    .child(
                        div()
                            .id("smart-playlist-artwork")
                            .accessibility_id("smart-playlist-artwork")
                            .role(Role::Image)
                            .aria_label(tr!("playlist.artwork"))
                            .flex_none()
                            .size(px(metrics.cover))
                            .child(detail_style::catalog_artwork_frame(
                                fluid_cover_slot(metrics.cover, radius),
                                metrics.cover,
                                radius,
                                0.72,
                                high_contrast,
                            )),
                    )
                    .child(details),
            )
            .children(compact_actions)
            .when(self.smart_playlists.read.is_some(), |header| {
                header.child(status("smart-playlist-loading", tr!("playlist.loading")))
            })
            .children(self.smart_editor(window, cx))
            .children(self.smart_definition_issue(cx))
    }
}
