use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant, SystemTime},
};

use gpui::{Context, Div, FocusHandle, Role, Window, div, prelude::*, px};
use guise::{Button, Size, Variant};

use crate::{
    model::PublicLink,
    music::{
        ObjectKind,
        independent::{self, CatalogError, CatalogHit, CatalogSource},
    },
    ui::{
        MainView,
        components::{Activate, track_row},
        design_system::controls::ControlVariant,
        fluid_glass::{PageAtmosphere, artwork::Seed, tokens},
        settings::OriginalRequest,
        workspace::{MusicTarget, Page, Route, SearchResultKey},
    },
};

use super::{
    SearchArtwork, SearchRowStyle,
    detail::hero::{Hero, HeroArtwork},
    detail_style, heading, row, run_job, status,
};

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
    pub(in crate::ui) fn public_atmosphere<'a>(&'a self, link: &PublicLink) -> PageAtmosphere<'a> {
        let artwork = self
            .music
            .public_detail
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .filter(|_| self.fresh_public_display())
            .and_then(|page| page.item.artwork.as_deref());
        PageAtmosphere::local(link.kind, &[&link.platform, &link.url], artwork)
    }

    fn open_public_result(
        &mut self,
        link: PublicLink,
        canonical: Option<crate::music::CatalogId>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let fallback = Route::PublicMusic { link: link.clone() };
        let Some(id) = canonical.filter(|_| super::catalog_route::is_catalogue_kind(link.kind))
        else {
            self.navigate(fallback, window, cx);
            return;
        };
        let selection = self.workspace.routes.selection().0;
        self.music.catalog_address = Some(cx.spawn_in(window, async move |view, cx| {
            let entity = crate::runtime::database()
                .spawn(move || {
                    let entity = crate::storage::Store::open_default()
                        .ok()?
                        .catalog_entity(&id)
                        .ok()??;
                    (entity.kind == link.kind).then_some(entity)
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                if view.workspace.routes.selection().0 != selection {
                    return;
                }
                view.music.catalog_address = None;
                let route =
                    entity.and_then(|entity| {
                        let home = view.state.home_view()?.0;
                        let binding = entity.preferred.iter().chain(&entity.bindings).find_map(
                            |binding| {
                                let mut accounts = home.accounts.iter().filter(|a| {
                                    a.provider == binding.object.provider
                                        && binding
                                            .profile
                                            .as_deref()
                                            .is_none_or(|id| id == a.profile.id.as_str())
                                });
                                let account = accounts.next()?;
                                if accounts.next().is_some() {
                                    return None;
                                }
                                Some(MusicTarget {
                                    object: binding.object.clone(),
                                    profile: Some(account.profile.id.clone()),
                                    title: String::new(),
                                    artwork: None,
                                })
                            },
                        )?;
                        Some(Route::Catalog {
                            id: entity.id,
                            hint: binding,
                        })
                    });
                view.navigate(route.unwrap_or(fallback), window, cx);
            });
        }));
    }

    pub(super) fn arm_public_expiry(&mut self, limited: bool, cx: &mut Context<Self>) {
        if limited && self.music.public_display_window.is_some() {
            return;
        }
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
        if self
            .music
            .public_display_window
            .is_some_and(|window| !window.current())
        {
            self.arm_public_expiry(false, cx);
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

    pub(super) fn public_origins(&self, hit: &CatalogHit, index: usize, cx: &Context<Self>) -> Div {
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
        let canonical = hit.canonical.clone();
        let expires = limited_hit(hit);
        let link = hit.link.clone();
        let title = hit.title.clone();
        let valid = CatalogSource::from_link(&link).is_some();
        let row = row(
            format!("public-music-result-{}-{}", link.platform, link.url),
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
            if !valid || (expires && !view.fresh_public_display()) {
                return;
            }
            if view.music_page() == Page::Search {
                view.remember_catalog_result_focus(SearchResultKey::Public(link.clone()));
            }
            view.open_public_result(link.clone(), canonical.clone(), window, cx);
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
        width: f32,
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
        let hero = Hero::new(hit.link.kind, width, compact);
        let ink = detail_style::Ink::new(true, self.fluid_high_contrast(cx));
        let metadata = caption(hit);
        let body = hero
            .body()
            .child(detail_style::eyebrow(hit.link.kind.label(), ink, compact))
            .child(hero.title(heading("public-music-title", hit.title.clone()), &hit.title))
            .when(!metadata.is_empty(), |body| {
                body.child(detail_style::catalog_fact(
                    "public-music-credits",
                    metadata,
                    ink,
                    compact,
                ))
            })
            .child(self.public_origins(hit, usize::MAX, cx));
        let mut actions = div().flex().flex_wrap().items_center().gap(px(6.));
        if let Some(request) = original(hit) {
            actions = actions.child(self.acquisition_entrypoint(request, cx));
        }
        let frame = hero.frame(
            HeroArtwork {
                image: hit.artwork.as_deref(),
                banner: None,
                fallback: Seed::scene(hit.link.kind.path(), &[&hit.link.platform, &hit.link.url]),
                scale: 1.,
            },
            body.child(actions),
            None,
            self.fluid_high_contrast(cx),
            self.music_hero_motion(),
        );
        page = page.child(frame).child(status(
            "public-music-rights",
            crate::tr!("independent.metadata-only"),
        ));
        let mut track_rows = false;
        for kind in [ObjectKind::Artist, ObjectKind::Album, ObjectKind::Track] {
            let related: Vec<_> = detail
                .related
                .iter()
                .enumerate()
                .filter(|(_, r)| r.link.kind == kind)
                .collect();
            if related.is_empty() {
                continue;
            }
            track_rows |= kind == ObjectKind::Track;
            let (id, label) = match kind {
                ObjectKind::Artist => ("public-music-artists", crate::tr!("library.artists")),
                ObjectKind::Album if hit.link.kind == ObjectKind::Artist => (
                    "public-music-discography",
                    crate::tr!("catalog.discography"),
                ),
                ObjectKind::Album => ("public-music-releases", crate::tr!("catalog.releases")),
                _ => ("public-music-related", crate::tr!("independent.tracklist")),
            };
            page = page
                .child(heading(id, label).text_size(px(tokens::text::SECTION_TITLE)))
                .children(
                    related
                        .into_iter()
                        .map(|(i, hit)| self.public_catalog_row(hit, None, i, cx)),
                );
        }
        page.when(!track_rows && !hit.tracklist.is_empty(), |page| {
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
