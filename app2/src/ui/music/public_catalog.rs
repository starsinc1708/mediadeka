use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant, SystemTime},
};

use gpui::{Context, Div, FocusHandle, Role, div, prelude::*, px};
use guise::{Button, Size, Variant};

use crate::{
    model::PublicLink,
    music::{
        ObjectKind,
        independent::{self, CatalogError, CatalogHit, CatalogSource},
    },
    ui::{
        MainView,
        components::{Activate, music::fluid_cover, track_row},
        design_system::controls::ControlVariant,
        fluid_glass::tokens,
        settings::OriginalRequest,
        workspace::{Page, Route, SearchResultKey},
    },
};

use super::{SearchArtwork, SearchRowStyle, heading, row, run_job, status};

const DISPLAY_TTL: Duration = Duration::from_secs(5 * 60 * 60);

#[derive(Clone, Copy)]
pub(super) struct DisplayWindow(Instant, SystemTime);

impl DisplayWindow {
    fn new() -> Self {
        Self(Instant::now(), SystemTime::now())
    }
    fn current(self) -> bool {
        self.0.elapsed() < DISPLAY_TTL && self.1.elapsed().is_ok_and(|age| age < DISPLAY_TTL)
    }
}

pub(super) fn limited_hit(hit: &CatalogHit) -> bool {
    std::iter::once(&hit.link)
        .chain(hit.sources.iter())
        .any(|link| CatalogSource::from_link(link) == Some(CatalogSource::Discogs))
}

pub(super) fn error_label(error: &CatalogError) -> &'static str {
    match error {
        CatalogError::CredentialRequired => crate::tr!("independent.credential"),
        CatalogError::Missing => crate::tr!("independent.missing"),
        CatalogError::Temporary(_) => crate::tr!("independent.limited"),
        CatalogError::Cancelled => crate::tr!("independent.cancelled"),
        CatalogError::Unavailable => crate::tr!("independent.unavailable"),
    }
}

fn caption(hit: &CatalogHit) -> String {
    let mut fields = Vec::new();
    if !hit.artists.is_empty() {
        fields.push(hit.artists.join(", "));
    }
    if let Some(album) = &hit.album
        && album != &hit.title
    {
        fields.push(album.clone());
    }
    if let Some(year) = hit.year {
        fields.push(year.to_string());
    }
    if let Some(edition) = &hit.edition {
        fields.push(edition.clone());
    }
    fields.join(" · ")
}

fn original(hit: &CatalogHit) -> Option<OriginalRequest> {
    OriginalRequest::new(hit.link.kind, &hit.title).map(|request| {
        request.with_metadata(
            hit.artists.first().map(String::as_str),
            hit.album.as_deref(),
            hit.edition.as_deref(),
            hit.year,
        )
    })
}

impl MainView {
    pub(super) fn arm_public_expiry(&mut self, limited: bool, cx: &mut Context<Self>) {
        self.music.public_display_window = limited.then(DisplayWindow::new);
        self.music.public_display_timer = limited.then(|| {
            cx.spawn(async move |view, cx| {
                cx.background_executor().timer(DISPLAY_TTL).await;
                let _ = view.update(cx, |view, cx| {
                    view.music.search.expire_public_hits();
                    if let Some(Ok(detail)) = &view.music.public_detail
                        && (limited_hit(&detail.item) || detail.related.iter().any(limited_hit))
                    {
                        view.music.public_detail =
                            Some(Err(CatalogError::Temporary(Duration::ZERO)));
                    }
                    cx.notify();
                });
            })
        });
    }

    pub(super) fn fresh_public_display(&self) -> bool {
        self.music
            .public_display_window
            .is_none_or(DisplayWindow::current)
    }

    pub(super) fn load_public_detail(&mut self, link: PublicLink, cx: &mut Context<Self>) {
        if CatalogSource::from_link(&link).is_none() {
            self.music.public_detail = Some(Err(CatalogError::Missing));
            return;
        }
        self.music.request = Some(run_job(
            cx,
            move |stop, tx| {
                let detail = independent::detail(&link, &crate::model::region(), stop);
                if !stop.load(Ordering::Relaxed) {
                    let _ = tx.try_send(detail);
                }
                Ok(())
            },
            |view, result, cx| {
                let limited = result.as_ref().is_ok_and(|page| {
                    limited_hit(&page.item) || page.related.iter().any(limited_hit)
                });
                view.arm_public_expiry(limited, cx);
                view.music.public_detail = Some(result);
                cx.notify();
            },
            |view, result, _| {
                if result.is_err() {
                    view.music.public_detail = Some(Err(CatalogError::Unavailable));
                }
            },
        ));
    }

    fn public_origins(&self, hit: &CatalogHit, index: usize, cx: &Context<Self>) -> Div {
        let mut seen = Vec::new();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .children(
                std::iter::once(&hit.link)
                    .chain(hit.sources.iter())
                    .filter_map(|link| {
                        let source = CatalogSource::from_link(link)?;
                        if seen.contains(&link.url) {
                            return None;
                        }
                        seen.push(link.url.clone());
                        let url = link.url.clone();
                        let label = match source {
                            CatalogSource::Discogs => "Data provided by Discogs.",
                            CatalogSource::ITunes => crate::tr!("independent.apple-link"),
                            _ => source.name(),
                        };
                        Some(
                            ControlVariant::TextAction
                                .text_button(
                                    Button::new(
                                        format!("public-origin-{index}-{}", seen.len()),
                                        label,
                                    )
                                    .variant(Variant::Light)
                                    .size(Size::Xs),
                                    self.glass_controls(cx),
                                )
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    }),
            )
    }

    pub(super) fn public_catalog_row(
        &self,
        hit: &CatalogHit,
        focus: Option<&FocusHandle>,
        index: usize,
        cx: &Context<Self>,
    ) -> Div {
        let link = hit.link.clone();
        let title = hit.title.clone();
        let valid = CatalogSource::from_link(&link).is_some();
        let row = row(
            ("public-music-result", index),
            index,
            title,
            caption(hit),
            SearchArtwork {
                url: hit.artwork.as_deref(),
                seed: None,
                play: None,
            },
            None,
            SearchRowStyle::Fluid {
                current: None,
                row_style: track_row::Style::new(cx, self.fluid_high_contrast(cx)),
            },
        )
        .when_some(focus, |row, focus| row.track_focus(focus))
        .on_activate(cx.listener(move |view, _, window, cx| {
            if !valid {
                return;
            }
            if view.music_page() == Page::Search {
                view.remember_catalog_result_focus(SearchResultKey::Public(link.clone()));
            }
            view.navigate(Route::PublicMusic { link: link.clone() }, window, cx);
        }));
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(row)
            .child(self.public_origins(hit, index, cx))
    }

    pub(super) fn public_music_card(
        &self,
        link: &PublicLink,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let expired = Err(CatalogError::Temporary(Duration::ZERO));
        let detail = if self.fresh_public_display() {
            self.music.public_detail.as_ref()
        } else {
            Some(&expired)
        };
        let mut page = div().flex().flex_col().gap(px(12.)).max_w(px(1040.));
        let Some(Ok(detail)) = detail else {
            page = page.child(heading("public-music-title", link.kind.label()));
            if let Some(Err(error)) = detail {
                let target = link.clone();
                return page
                    .child(status("public-music-error", error_label(error)))
                    .when(CatalogSource::from_link(link).is_some(), |page| {
                        page.child(
                            Button::new("public-music-retry", crate::tr!("action.retry"))
                                .variant(Variant::Light)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.load_public_detail(target.clone(), cx);
                                })),
                        )
                    });
            }
            return page.child(status(
                "public-music-loading",
                crate::tr!("independent.loading"),
            ));
        };
        let hit = &detail.item;
        let edge = if compact { 72. } else { 128. };
        page = page
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(fluid_cover(hit.artwork.as_deref(), None, edge, 8.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(status("public-music-kind", hit.link.kind.label()))
                            .child(
                                heading("public-music-title", hit.title.clone()).text_size(px(
                                    if compact {
                                        tokens::text::PAGE_TITLE_COMPACT
                                    } else {
                                        tokens::text::PAGE_TITLE
                                    },
                                )),
                            )
                            .child(status("public-music-credits", caption(hit)))
                            .child(self.public_origins(hit, usize::MAX, cx)),
                    ),
            )
            .child(status(
                "public-music-rights",
                crate::tr!("independent.metadata-only"),
            ));
        let mut actions = div().flex().flex_wrap().items_center().gap(px(6.));
        if let Some(request) = original(hit) {
            actions = actions.child(self.acquisition_entrypoint(request, cx));
        }
        if let Some(id) = &hit.canonical
            && matches!(hit.link.kind, ObjectKind::Artist | ObjectKind::Album)
        {
            let kind = hit.link.kind;
            let address = format!("mediadeka://{}/{id}", kind.path());
            actions = actions.child(
                ControlVariant::TextAction
                    .text_button(
                        Button::new("public-open-canonical", crate::tr!("independent.canonical"))
                            .variant(Variant::Light),
                        self.glass_controls(cx),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_catalogue_address(kind, &address, window, cx);
                    })),
            );
        }
        let track_rows = detail
            .related
            .iter()
            .any(|entry| entry.link.kind == ObjectKind::Track);
        page.child(actions)
            .when(!detail.related.is_empty(), |page| {
                page.child(
                    heading(
                        "public-music-related",
                        if track_rows {
                            crate::tr!("independent.tracklist")
                        } else {
                            crate::tr!("independent.related")
                        },
                    )
                    .text_size(px(tokens::text::SECTION_TITLE)),
                )
                .children(
                    detail
                        .related
                        .iter()
                        .enumerate()
                        .map(|(i, hit)| self.public_catalog_row(hit, None, i, cx)),
                )
            })
            .when(!track_rows && !hit.tracklist.is_empty(), |page| {
                page.child(
                    heading(
                        "public-music-tracklist",
                        crate::tr!("independent.tracklist"),
                    )
                    .text_size(px(tokens::text::SECTION_TITLE)),
                )
                .children(hit.tracklist.iter().enumerate().map(|(i, title)| {
                    div()
                        .id(("public-music-track-name", i))
                        .role(Role::ListItem)
                        .px(px(8.))
                        .py(px(4.))
                        .child(format!("{}. {}", i + 1, title))
                }))
            })
    }
}
