mod header;
pub(super) mod native_page;
mod shelves;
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
        identity::IdentityScheme,
        independent::{
            self, CatalogDetail, CatalogError, CatalogHit, CatalogResult, CatalogSource, Shelf,
        },
    },
    ui::{
        MainView,
        components::{Activate, music::fluid_cover, track_row},
        design_system::controls::ControlVariant,
        fluid_glass::{PageAtmosphere, artwork::Seed, tokens},
        settings::OriginalRequest,
        workspace::{MusicTarget, PublicRelation, Route, SearchResultKey},
    },
};

use super::{
    FIRST_RESULT_TAB_INDEX, SearchArtwork, SearchRowStyle, heading, row, run_scheduled_job, status,
};

const DISPLAY_TTL: Duration = Duration::from_secs(5 * 60 * 60);
const DISCOGS_DATA_CREDIT: &str = "Data provided by Discogs.";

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

fn public_origin_label(hit: &CatalogHit, link: &PublicLink) -> Option<&'static str> {
    let source = CatalogSource::from_link(link)?;
    Some(match source {
        CatalogSource::Discogs if hit.link.same_address(link) => DISCOGS_DATA_CREDIT,
        CatalogSource::Discogs => crate::tr!("independent.discogs-link"),
        CatalogSource::ITunes => crate::tr!("independent.apple-link"),
        CatalogSource::MusicBrainz if hit.lidarr_managed => {
            crate::tr!("independent.lidarr-managed-link")
        }
        CatalogSource::MusicBrainz if hit.via_lidarr => "Lidarr · MusicBrainz",
        _ => source.name(),
    })
}

fn public_origin_links(
    hit: &CatalogHit,
    related: bool,
) -> impl Iterator<Item = (&PublicLink, &'static str)> {
    let mut seen = Vec::new();
    std::iter::once(&hit.link)
        .chain(hit.sources.iter())
        .filter_map(move |link| {
            let label = public_origin_label(hit, link)?;
            if (related && label != DISCOGS_DATA_CREDIT) || seen.contains(&link.url.as_str()) {
                return None;
            }
            seen.push(link.url.as_str());
            Some((link, label))
        })
}

fn usable_hint(hit: &CatalogHit) -> bool {
    CatalogSource::from_link(&hit.link).is_some() && !limited_hit(hit)
}

fn has_lookup_artist(hit: &CatalogHit) -> bool {
    hit.artists
        .first()
        .is_some_and(|artist| !artist.trim().is_empty())
}

fn find_and_play(
    id: impl Into<gpui::ElementId>,
    hit: &CatalogHit,
    request: OriginalRequest,
    cx: &Context<MainView>,
) -> Button {
    Button::new(id, crate::tr!("acq.find-listen"))
        .accessible_name(crate::trf!("acq.listen-named", name = hit.title.clone()))
        .accessible_description(crate::tr!("independent.auto-download"))
        .variant(Variant::Default)
        .size(Size::Xs)
        .on_click(
            cx.listener(move |view, _, window, cx| {
                view.listen_original(request.clone(), window, cx)
            }),
        )
}

fn original(hit: &CatalogHit) -> Option<OriginalRequest> {
    let mut request = OriginalRequest::new(hit.link.kind, &hit.title)?.with_metadata(
        hit.artists.first().map(String::as_str),
        hit.album.as_deref(),
        hit.edition.as_deref(),
        hit.year,
    );
    if let Some(position) = hit.disc_track {
        request.bind_position(position);
    }
    bind_public_identity(&mut request, hit, None)?;
    Some(request)
}

fn bind_public_identity(
    request: &mut OriginalRequest,
    hit: &CatalogHit,
    slot: Option<(u32, u32)>,
) -> Option<()> {
    if let Some(position) = slot {
        request.bind_album_slot(position)?;
    }
    for link in std::iter::once(&hit.link).chain(&hit.sources) {
        if link.kind != hit.link.kind || link.platform != "musicbrainz" {
            continue;
        }
        if CatalogSource::from_link(link) != Some(CatalogSource::MusicBrainz) {
            return None;
        }
        let url = crate::model::parse_https(&link.url, None)?;
        let scheme = match url.path_segments()?.next()? {
            "recording" => IdentityScheme::RecordingMbid,
            "release" => IdentityScheme::ReleaseMbid,
            "release-group" => IdentityScheme::ReleaseGroupMbid,
            _ => continue,
        };
        request.bind_identity(slot, scheme, &link.id)?;
    }
    for (scheme, value) in &hit.identities {
        request.bind_identity(slot, *scheme, value)?;
    }
    Some(())
}

struct PublicDisplay<'a> {
    detail: Option<&'a CatalogResult<CatalogDetail>>,
    hit: Option<&'a CatalogHit>,
}

impl<'a> PublicDisplay<'a> {
    fn discogs_tracklist_origin(&self) -> Option<(&'static str, &'a str)> {
        let detail = self.detail?.as_ref().ok()?;
        let hit = &detail.item;
        let link = &hit.link;
        (link.kind == ObjectKind::Album
            && CatalogSource::from_link(link) == Some(CatalogSource::Discogs)
            && show_raw_tracklist(detail))
        .then_some((DISCOGS_DATA_CREDIT, link.url.as_str()))
    }
}

fn show_raw_tracklist(detail: &CatalogDetail) -> bool {
    !detail.item.tracklist.is_empty()
        && !detail
            .related
            .iter()
            .any(|row| row.link.kind == ObjectKind::Track)
}

fn select_public_display<'a>(
    link: &PublicLink,
    detail: Option<&'a CatalogResult<CatalogDetail>>,
    hint: Option<&'a CatalogHit>,
    fresh: bool,
) -> PublicDisplay<'a> {
    static EXPIRED: CatalogResult<CatalogDetail> = Err(CatalogError::Temporary(Duration::ZERO));
    static WRONG_ADDRESS: CatalogResult<CatalogDetail> = Err(CatalogError::Missing);
    let detail = match detail {
        Some(Err(CatalogError::Missing | CatalogError::CredentialRequired)) => detail,
        Some(Ok(page)) if !page.item.link.same_address(link) => Some(&WRONG_ADDRESS),
        _ if !fresh => Some(&EXPIRED),
        detail => detail,
    };
    let hit = match detail {
        Some(Ok(page)) => Some(&page.item),
        Some(Err(CatalogError::Missing | CatalogError::CredentialRequired)) => None,
        _ => hint.filter(|hit| hit.link.same_address(link)),
    };
    PublicDisplay { detail, hit }
}

pub(in crate::ui::music) enum PublicRowKind<'a> {
    Search(&'a FocusHandle),
    Related,
}

pub(super) struct RelationFocus {
    origin: PublicRelation,
    guard: Option<FocusHandle>,
    applied: Option<(usize, FocusHandle)>,
}

impl PublicRelation {
    fn from_hit(hit: &CatalogHit) -> Self {
        Self {
            link: hit.link.clone(),
            disc_track: hit.disc_track,
        }
    }

    fn matches_hit(&self, hit: &CatalogHit) -> bool {
        self.link.same_address(&hit.link) && self.disc_track == hit.disc_track
    }

    fn find(&self, detail: &CatalogDetail) -> Option<usize> {
        let mut rows = detail
            .related
            .iter()
            .enumerate()
            .filter(|(_, hit)| self.matches_hit(hit))
            .filter(|(_, hit)| CatalogSource::from_link(&hit.link).is_some());
        let (index, _) = rows.next()?;
        rows.next().is_none().then_some(index)
    }
}

impl MainView {
    pub(in crate::ui) fn restore_public_relation_focus(
        &mut self,
        origin: PublicRelation,
        guard: Option<FocusHandle>,
    ) {
        self.music.public_relation_focus = Some(RelationFocus {
            origin,
            guard,
            applied: None,
        });
    }

    pub(in crate::ui) fn public_relation_focus_guard(&self) -> Option<Option<FocusHandle>> {
        self.music
            .public_relation_focus
            .as_ref()
            .filter(|focus| focus.applied.is_none())
            .map(|focus| focus.guard.clone())
    }

    pub(in crate::ui) fn follow_public_relation_focus(&mut self, guard: FocusHandle) {
        if let Some(focus) = &mut self.music.public_relation_focus {
            focus.guard = Some(guard);
        }
    }

    pub(in crate::ui) fn cancel_public_relation_focus(&mut self) {
        if self
            .music
            .public_relation_focus
            .as_ref()
            .is_some_and(|focus| focus.applied.is_none())
        {
            self.music.public_relation_focus = None;
        }
    }

    pub(in crate::ui) fn take_public_relation_focus(
        &mut self,
        cx: &Context<Self>,
    ) -> Option<FocusHandle> {
        let focus = self.music.public_relation_focus.as_ref()?;
        if focus.applied.is_some() {
            return None;
        }
        let Route::PublicMusic { link } = self.workspace.routes.current() else {
            return None;
        };
        let detail = self.public_display(link).detail?;
        let index = detail
            .as_ref()
            .ok()
            .and_then(|page| focus.origin.find(page));
        let Some(index) = index else {
            self.music.public_relation_focus = None;
            return None;
        };
        let handle = cx
            .focus_handle()
            .tab_index(FIRST_RESULT_TAB_INDEX + index as isize)
            .tab_stop(true);
        self.music.public_relation_focus.as_mut()?.applied = Some((index, handle.clone()));
        Some(handle)
    }

    fn public_display(&self, link: &PublicLink) -> PublicDisplay<'_> {
        select_public_display(
            link,
            self.music.public_detail.as_ref(),
            self.music.public_hint.as_ref(),
            self.fresh_public_display(),
        )
    }

    pub(in crate::ui) fn public_atmosphere<'a>(&'a self, link: &PublicLink) -> PageAtmosphere<'a> {
        let artwork = self
            .public_display(link)
            .hit
            .and_then(|hit| hit.artwork.as_deref());
        PageAtmosphere::local(link.kind, &[&link.platform, &link.url], artwork)
    }

    fn open_public_result(
        &mut self,
        hit: CatalogHit,
        origin: Option<PublicRelation>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let link = hit.link.clone();
        let fallback = Route::PublicMusic { link: link.clone() };
        let exact_edition = crate::music::library::native_watch::WatchKind::from_link(&link)
            == Some(crate::music::library::native_watch::WatchKind::Edition)
            && origin.is_some();
        let canonical = hit.canonical.clone().filter(|_| !exact_edition);
        let hint = usable_hint(&hit).then_some(hit);
        let Some(id) = canonical.filter(|_| super::catalog_route::is_catalogue_kind(link.kind))
        else {
            self.navigate_public_result(fallback, hint, origin, window, cx);
            return;
        };
        let kind = link.kind;
        let selection = self.workspace.routes.selection().0;
        self.music.catalog_address = Some(cx.spawn_in(window, async move |view, cx| {
            let entity = crate::runtime::database()
                .spawn(move || {
                    let entity = crate::storage::Store::open_default()
                        .ok()?
                        .catalog_entity(&id)
                        .ok()??;
                    (entity.kind == kind).then_some(entity)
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
                if let Some(route) = route {
                    view.navigate_public_result(route, None, origin, window, cx);
                } else {
                    view.navigate_public_result(fallback, hint, origin, window, cx);
                }
            });
        }));
    }

    fn navigate_public_result(
        &mut self,
        route: Route,
        hint: Option<CatalogHit>,
        origin: Option<PublicRelation>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_with_public_relation(route.clone(), origin, window, cx);
        if matches!(route, Route::PublicMusic { .. })
            && self.workspace.routes.current().same_destination(&route)
        {
            self.music.public_hint = hint;
            cx.notify();
        }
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

    #[cfg(all(test, windows, feature = "capture"))]
    pub(in crate::ui) fn q1_original(&self) -> Option<OriginalRequest> {
        original(&self.music.public_detail.as_ref()?.as_ref().ok()?.item)
    }

    pub(super) fn load_public_detail(&mut self, link: PublicLink, cx: &mut Context<Self>) {
        #[cfg(test)]
        if tests::defer_public_detail(cx) {
            self.music.public_detail = None;
            return;
        }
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
        self.music.public_detail = None;
        self.music.native_page = Default::default();
        let epoch = crate::runtime::services::epoch();
        let selection = self.workspace.routes.selection().0;
        let deadline = Instant::now() + shelves::BUDGET;
        let timer = cx.background_executor().timer(shelves::BUDGET);
        self.music.request = Some(run_scheduled_job(
            cx,
            move |stop, tx| async move {
                let fetch = async {
                    if crate::music::library::native_watch::WatchKind::from_link(&link).is_some() {
                        let current = link.clone();
                        if let Some(snapshot) = crate::runtime::database()
                            .spawn(move || native_page::NativePage::cached(&current))
                            .await
                        {
                            let info = native_page::NativePage::info(&snapshot);
                            let _ = tx.try_send((Ok(snapshot.detail), Some(info)));
                        }
                    }
                    crate::runtime::network()
                        .spawn(move || {
                            let detail = independent::detail(&link, &crate::model::region(), &stop);
                            let info = if stop.load(Ordering::Acquire) {
                                None
                            } else {
                                native_page::NativePage::cached(&link)
                                    .as_ref()
                                    .map(native_page::NativePage::info)
                            };
                            (detail, info)
                        })
                        .await
                };
                let result = shelves::until(deadline, timer, fetch)
                    .await
                    .unwrap_or((Err(CatalogError::Temporary(Duration::from_secs(1))), None));
                let _ = tx.try_send(result);
                Ok(())
            },
            move |view, (mut result, info), cx| {
                if view.workspace.routes.selection().0 != selection {
                    return;
                }
                if epoch != crate::runtime::services::epoch() {
                    view.music.public_detail = Some(Err(CatalogError::Cancelled));
                    view.music.native_page = Default::default();
                    cx.notify();
                    return;
                }
                if matches!(
                    &result,
                    Err(CatalogError::Temporary(_) | CatalogError::Unavailable)
                ) && let Some(Ok(previous)) = &mut view.music.public_detail
                {
                    previous.partial = true;
                    cx.notify();
                    return;
                }
                if let Ok(page) = &mut result
                    && page.item.link.kind == ObjectKind::Artist
                    && page.item.artwork.is_none()
                    && let Some(hint) = &view.music.public_hint
                    && hint.link.same_address(&page.item.link)
                {
                    page.item.artwork.clone_from(&hint.artwork);
                }
                let limited = result.as_ref().is_ok_and(|page| {
                    limited_hit(&page.item) || page.related.iter().any(limited_hit)
                });
                view.arm_public_expiry(limited, cx);
                let unchanged = matches!(
                    (&view.music.public_detail, &result),
                    (Some(Ok(previous)), Ok(page))
                        if previous.item.link == page.item.link
                            && previous.item.sources == page.item.sources
                            && view.music.native_page.same_snapshot(info)
                );
                if !unchanged {
                    let details_open = view.music.native_page.details_open;
                    view.music.native_page = info
                        .map(native_page::NativePage::from_info)
                        .unwrap_or_default();
                    view.music.native_page.details_open = details_open;
                    view.music.public_detail = Some(result);
                    view.start_public_shelves(deadline, cx);
                    view.reload_native_library(cx);
                }
                cx.notify();
            },
            move |view, result, _| {
                if view.workspace.routes.selection().0 == selection && result.is_err() {
                    view.music.public_detail = Some(Err(CatalogError::Unavailable));
                    view.music.native_page = Default::default();
                }
            },
        ));
    }

    pub(super) fn public_origins(&self, hit: &CatalogHit, index: usize, cx: &Context<Self>) -> Div {
        self.public_origin_actions(hit, index, false, cx)
    }

    fn public_origin_actions(
        &self,
        hit: &CatalogHit,
        index: usize,
        related: bool,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .children(
                public_origin_links(hit, related)
                    .enumerate()
                    .map(|(i, (link, label))| {
                        let url = link.url.clone();
                        ControlVariant::TextAction
                            .text_button(
                                Button::new(format!("public-origin-{index}-{}", i + 1), label)
                                    .variant(Variant::Light)
                                    .size(Size::Xs),
                                self.glass_controls(cx),
                            )
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    }),
            )
    }

    pub(in crate::ui::music) fn public_catalog_row(
        &self,
        hit: &CatalogHit,
        kind: PublicRowKind<'_>,
        index: usize,
        cx: &Context<Self>,
    ) -> Div {
        let target = hit.clone();
        let expires = limited_hit(hit);
        let link = hit.link.clone();
        let related = matches!(kind, PublicRowKind::Related);
        let focus = match kind {
            PublicRowKind::Search(focus) => Some(focus),
            PublicRowKind::Related => self
                .music
                .public_relation_focus
                .as_ref()
                .filter(|focus| focus.origin.matches_hit(hit))
                .and_then(|focus| focus.applied.as_ref())
                .filter(|(row, _)| *row == index)
                .map(|(_, focus)| focus),
        };
        let title = hit.disc_track.map_or_else(
            || hit.title.clone(),
            |(disc, track)| format!("{disc}.{track:02}  {}", hit.title),
        );
        let id = if related {
            format!("public-music-related-{index}-{}", link.url)
        } else {
            format!("public-music-result-{}", link.url)
        };
        let valid = CatalogSource::from_link(&link).is_some();
        let request = (related && hit.link.kind == ObjectKind::Track && !expires)
            .then(|| original(hit))
            .flatten()
            .and_then(|mut request| {
                if hit.disc_track.is_some()
                    && let Some(page) = self
                        .music
                        .public_detail
                        .as_ref()
                        .and_then(|r| r.as_ref().ok())
                    && page.item.link.kind == ObjectKind::Album
                {
                    bind_public_identity(&mut request, &page.item, None)?;
                }
                Some(request)
            });
        let row = row(
            id,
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
            if !related {
                view.remember_catalog_result_focus(SearchResultKey::Public(link.clone()));
            }
            let origin = related.then(|| PublicRelation::from_hit(&target));
            view.open_public_result(target.clone(), origin, window, cx);
        }));

        div().flex().flex_col().min_w_0().child(
            div()
                .flex()
                .min_w_0()
                .items_center()
                .child(row.min_w_0().flex_1())
                .children(
                    request
                        .clone()
                        .filter(|_| has_lookup_artist(hit))
                        .map(|request| {
                            find_and_play(format!("public-track-listen-{index}"), hit, request, cx)
                                .tab_order(4_000 + 2 * index as isize)
                        }),
                )
                .children(
                    request
                        .filter(|_| self.music.native_page.details_open || !has_lookup_artist(hit))
                        .map(|request| {
                            self.acquisition_entrypoint_at(
                                request,
                                format!("public-track-original-{index}"),
                                4_001 + 2 * index as isize,
                                cx,
                            )
                            .accessible_name(crate::trf!(
                                "acq.download-named",
                                name = hit.title.clone()
                            ))
                        }),
                ),
        )
    }

    fn public_shelf_control(
        &self,
        shelf: Shelf,
        problem: Option<&CatalogError>,
        cx: &Context<Self>,
    ) -> Div {
        let (id, err_id, label) = match shelf {
            Shelf::Artwork => (
                "public-retry-artwork",
                "public-artwork-error",
                crate::tr!("catalog.cover-art"),
            ),
            Shelf::Albums => (
                "public-retry-albums",
                "public-albums-error",
                crate::tr!("catalog.albums"),
            ),
            Shelf::Top => (
                "public-retry-top",
                "public-top-error",
                crate::tr!("catalog.retry-top"),
            ),
            Shelf::Similar => (
                "public-retry-similar",
                "public-similar-error",
                crate::tr!("catalog.retry-similar"),
            ),
        };
        let label = if matches!(shelf, Shelf::Artwork | Shelf::Albums) {
            format!("{label} · {}", crate::tr!("action.retry"))
        } else if shelf == Shelf::Similar
            && self.music.public_detail.as_ref().is_some_and(|result| {
                result
                    .as_ref()
                    .is_ok_and(|page| page.item.link.kind == ObjectKind::Track)
            })
        {
            format!(
                "{} · {}",
                crate::tr!("catalog.similar-tracks"),
                crate::tr!("action.retry")
            )
        } else {
            label.to_owned()
        };
        div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .items_center()
            .children(problem.map(|e| status(err_id, error_label(e))))
            .child(
                Button::new(id, label)
                    .variant(Variant::Light)
                    .size(Size::Xs)
                    .disabled(self.music.native_page.shelves[shelf as usize].is_some())
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.retry_public_shelf(shelf, cx)),
                    ),
            )
    }

    pub(super) fn public_music_card(
        &self,
        link: &PublicLink,
        compact: bool,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let display = self.public_display(link);
        let discogs_tracklist_credit = display.discogs_tracklist_origin();
        let PublicDisplay { detail, hit } = display;
        let mut page = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(tokens::space::MD));
        if let Some(hit) = hit {
            let loaded = detail.and_then(|result| result.as_ref().ok());
            page = page.child(self.public_music_header(hit, loaded, compact, width, cx));
            if self.music.native_page.details_open {
                page = page.child(self.public_origins(hit, usize::MAX, cx));
                if let Some(source) = hit.artwork_source() {
                    page = page.child(status(
                        "public-music-artwork-source",
                        crate::trf!("catalog.cover-source", source),
                    ));
                }
            }
        } else {
            page = page.child(heading(
                "public-music-title",
                header::public_kind_label(link, None),
            ));
        }
        if self.music.native_page.details_open
            && self.playlist.local.iter().any(|list| list.has_files)
        {
            page = page.child(
                Button::new("public-local-mix", crate::tr!("catalog.local-mix"))
                    .variant(Variant::Light)
                    .size(Size::Xs)
                    .on_click(cx.listener(|view, _, window, cx| view.open_local_mixes(window, cx))),
            );
        }
        if let Some(message) = self.open_download_notice() {
            page = page.child(status("public-music-download-status", message.to_owned()));
        }
        let Some(Ok(detail)) = detail else {
            if let Some(Err(error)) = detail {
                let target = link.clone();
                return page
                    .child(status("public-music-error", error_label(error)))
                    .when(CatalogSource::from_link(link).is_some(), |page| {
                        page.child(
                            Button::new("public-music-retry", crate::tr!("action.retry"))
                                .variant(Variant::Light)
                                .disabled(self.music_request_pending())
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
        page = page.children(self.native_page_actions(link, cx));
        if detail.partial && !self.music.native_page.incomplete {
            page = page.child(status(
                "public-music-partial",
                crate::tr!("independent.detail-partial"),
            ));
        }
        let hit = &detail.item;
        let empty = Default::default();
        let discovery = hit.discovery.as_deref().unwrap_or(&empty);
        for (shelf, error) in [
            (Shelf::Artwork, &discovery.artwork_error),
            (Shelf::Albums, &discovery.albums_error),
        ] {
            if error.is_some() {
                page = page.child(self.public_shelf_control(shelf, error.as_ref(), cx));
            }
        }
        if hit.link.kind == ObjectKind::Artist {
            let mut singles = Vec::new();
            let mut eps = Vec::new();
            let mut albums = Vec::new();
            let mut compilations = Vec::new();
            let mut unknown = Vec::new();
            let mut tracks = Vec::new();
            let mut artists = Vec::new();
            for (index, row) in detail.related.iter().enumerate() {
                match row.link.kind {
                    ObjectKind::Album
                        if row
                            .edition
                            .as_deref()
                            .is_some_and(|e| e.eq_ignore_ascii_case("compilation")) =>
                    {
                        compilations.push((index, row))
                    }
                    ObjectKind::Album => match row.release_kind {
                        Some(crate::model::ReleaseKind::Single) => singles.push((index, row)),
                        Some(crate::model::ReleaseKind::Ep) => eps.push((index, row)),
                        Some(crate::model::ReleaseKind::Album) => albums.push((index, row)),
                        None => unknown.push((index, row)),
                    },
                    ObjectKind::Track => tracks.push((index, row)),
                    ObjectKind::Artist => artists.push((index, row)),
                    _ => {}
                }
            }
            for (id, label, mut rows) in [
                (
                    "public-music-singles",
                    crate::tr!("catalog.singles"),
                    singles,
                ),
                ("public-music-eps", crate::tr!("catalog.eps"), eps),
                ("public-music-albums", crate::tr!("catalog.albums"), albums),
                (
                    "public-music-compilations",
                    crate::tr!("catalog.compilations"),
                    compilations,
                ),
                (
                    "public-music-other-releases",
                    crate::tr!("catalog.releases"),
                    unknown,
                ),
            ] {
                if rows.is_empty() {
                    continue;
                }
                rows.sort_by_key(|(_, row)| std::cmp::Reverse(row.year.unwrap_or(0)));
                page = page.child(heading(id, label).text_size(px(tokens::text::SECTION_TITLE)));
                page = page.child(
                    div().flex().flex_wrap().gap(px(12.)).children(
                        rows.into_iter()
                            .map(|(index, row)| self.public_release_card(row, index, cx)),
                    ),
                );
            }
            if !tracks.is_empty() {
                page = page.child(
                    heading(
                        "public-music-popular-tracks",
                        if let Some((market, time)) = &discovery.top {
                            let stamp = chrono::DateTime::from_timestamp_millis(*time)
                                .map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string())
                                .unwrap_or_default();
                            format!(
                                "{} · Deezer · {market} · {stamp}",
                                crate::tr!("catalog.popular-tracks")
                            )
                        } else {
                            crate::tr!("catalog.artist-tracks").to_owned()
                        },
                    )
                    .text_size(px(tokens::text::SECTION_TITLE)),
                );
                for (index, row) in tracks {
                    page =
                        page.child(self.public_catalog_row(row, PublicRowKind::Related, index, cx));
                }
            }
            if discovery.top.is_some()
                || discovery.top_error.is_some()
                || hit.link.platform == "deezer"
                || hit.sources.iter().any(|link| link.platform == "deezer")
            {
                page = page.child(self.public_shelf_control(
                    Shelf::Top,
                    discovery.top_error.as_ref(),
                    cx,
                ));
            }
            if !artists.is_empty() {
                page = page.child(
                    heading(
                        "public-music-similar-artists",
                        discovery.similar.map_or_else(
                            || crate::tr!("catalog.related-artists").to_owned(),
                            |source| {
                                format!("{} · {source}", crate::tr!("catalog.similar-artists"))
                            },
                        ),
                    )
                    .text_size(px(tokens::text::SECTION_TITLE)),
                );
                for (index, row) in artists {
                    page =
                        page.child(self.public_catalog_row(row, PublicRowKind::Related, index, cx));
                }
            }
            if matches!(hit.link.platform.as_str(), "musicbrainz" | "deezer") {
                page = page.child(self.public_shelf_control(
                    Shelf::Similar,
                    discovery.similar_error.as_ref(),
                    cx,
                ));
            }
            return page;
        }
        if hit.link.kind == ObjectKind::Track && hit.link.platform == "musicbrainz" {
            page = page.child(self.public_shelf_control(
                Shelf::Similar,
                discovery.similar_error.as_ref(),
                cx,
            ));
        }
        let group = crate::music::library::native_watch::WatchKind::from_link(link)
            == Some(crate::music::library::native_watch::WatchKind::ReleaseGroup);
        let kinds = match hit.link.kind {
            ObjectKind::Album if group => {
                [ObjectKind::Album, ObjectKind::Track, ObjectKind::Artist]
            }
            ObjectKind::Album => [ObjectKind::Track, ObjectKind::Artist, ObjectKind::Album],
            _ => [ObjectKind::Artist, ObjectKind::Album, ObjectKind::Track],
        };
        for kind in kinds {
            let mut related: Vec<_> = detail
                .related
                .iter()
                .enumerate()
                .filter(|(_, r)| r.link.kind == kind)
                .collect();
            if related.is_empty() {
                if kind == ObjectKind::Track {
                    if show_raw_tracklist(detail) {
                        page = self.raw_release_tracks(page, hit, discogs_tracklist_credit, cx);
                    } else if hit.link.kind == ObjectKind::Album
                        && !group
                        && !detail.partial
                        && !detail
                            .related
                            .iter()
                            .any(|r| r.link.kind == ObjectKind::Album)
                    {
                        page = page.child(status(
                            "public-release-no-tracks",
                            crate::tr!("catalog.release-no-tracks"),
                        ));
                    }
                }
                continue;
            }
            if kind == ObjectKind::Track {
                related.sort_by_key(|(_, row)| {
                    row.disc_track.map_or((u32::MAX, u32::MAX), |(d, t)| (d, t))
                });
            }
            let (id, label) = match kind {
                ObjectKind::Artist if hit.link.kind == ObjectKind::Artist => (
                    "public-music-artists",
                    crate::tr!("catalog.related-artists"),
                ),
                ObjectKind::Artist => ("public-music-artists", crate::tr!("library.artists")),
                ObjectKind::Album if hit.link.kind == ObjectKind::Artist => (
                    "public-music-discography",
                    crate::tr!("catalog.discography"),
                ),
                ObjectKind::Album if group => {
                    ("public-music-releases", crate::tr!("watch.choose-edition"))
                }
                ObjectKind::Album => ("public-music-releases", crate::tr!("catalog.releases")),
                ObjectKind::Track if discovery.similar.is_some() => {
                    ("public-music-related", crate::tr!("catalog.similar-tracks"))
                }
                _ => ("public-music-related", crate::tr!("independent.tracklist")),
            };
            page = page.child(heading(id, label).text_size(px(tokens::text::SECTION_TITLE)));
            if kind == ObjectKind::Album {
                let mut albums: Vec<_> = related;
                albums.sort_by_key(|(_, row)| std::cmp::Reverse(row.year.unwrap_or(0)));
                page = page.child(
                    div().flex().flex_wrap().gap(px(12.)).children(
                        albums
                            .into_iter()
                            .map(|(i, row)| self.public_release_card(row, i, cx)),
                    ),
                );
                continue;
            }
            let mut disc_starts =
                if hit.link.kind == ObjectKind::Album && kind == ObjectKind::Track {
                    super::release_layout::disc_starts(
                        related.iter().map(|(_, row)| row.disc_track),
                    )
                } else {
                    Vec::new()
                }
                .into_iter()
                .peekable();
            let mut rows = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(tokens::space::XS));
            for (position, (i, row)) in related.into_iter().enumerate() {
                if let Some((_, disc)) = disc_starts.next_if(|(at, _)| *at == position) {
                    rows = rows.child(super::release_profile::disc_heading(
                        format!("public-release-disc-{disc}"),
                        disc as usize,
                    ));
                }
                rows = rows.child(self.public_catalog_row(row, PublicRowKind::Related, i, cx));
            }
            page = page.child(rows);
        }
        page
    }

    fn public_release_card(
        &self,
        hit: &CatalogHit,
        index: usize,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let target = hit.clone();
        let expires = limited_hit(hit);
        let edge = 156.;
        let cover = fluid_cover(
            hit.artwork.as_deref(),
            Some(Seed::scene(
                hit.link.kind.path(),
                &[&hit.link.platform, &hit.link.url],
            )),
            edge,
            8.,
        );
        let meta = caption(hit);
        div()
            .id(("public-release-card", index))
            .accessibility_id(format!("public-release-card-{index}"))
            .role(Role::Button)
            .aria_label(format!("{} · {}", hit.title, meta))
            .tab_index(4_100 + index as isize)
            .tab_stop(true)
            .w(px(edge + 12.))
            .flex_none()
            .p(px(6.))
            .rounded(px(10.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(cover)
            .child(
                div()
                    .min_w_0()
                    .line_clamp(2)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(hit.title.clone()),
            )
            .when(!meta.is_empty(), |card| {
                card.child(
                    div()
                        .text_size(px(11.))
                        .opacity(0.65)
                        .line_clamp(2)
                        .child(meta),
                )
            })
            .on_click(cx.listener(move |view, _, window, cx| {
                if expires && !view.fresh_public_display() {
                    return;
                }
                let origin = PublicRelation::from_hit(&target);
                view.open_public_result(target.clone(), Some(origin), window, cx);
            }))
            .into_any_element()
    }

    fn raw_release_tracks(
        &self,
        page: Div,
        hit: &CatalogHit,
        discogs_tracklist_credit: Option<(&'static str, &str)>,
        cx: &Context<Self>,
    ) -> Div {
        page.child(
            heading(
                "public-music-tracklist",
                crate::tr!("independent.tracklist"),
            )
            .text_size(px(tokens::text::SECTION_TITLE)),
        )
        .children(discogs_tracklist_credit.map(|(label, url)| {
            let url = url.to_owned();
            ControlVariant::TextAction
                .text_button(
                    Button::new("public-music-tracklist-discogs-credit", label)
                        .variant(Variant::Light)
                        .size(Size::Xs),
                    self.glass_controls(cx),
                )
                .on_click(move |_, _, cx| cx.open_url(&url))
        }))
        .children(hit.tracklist.iter().enumerate().map(|(i, title)| {
            div()
                .id(("public-music-track-name", i))
                .role(Role::ListItem)
                .px(px(8.))
                .py(px(4.))
                .child(format!("{}. {}", i + 1, title))
        }))
    }
}

#[cfg(test)]
mod tests;
