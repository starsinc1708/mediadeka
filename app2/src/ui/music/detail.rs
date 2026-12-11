pub(super) mod artist_sections;
mod collapse;
pub(super) mod hero;
pub(in crate::ui) mod hero_motion;
mod identity_facts;
mod local_track;
mod presentation;
#[cfg(all(test, windows, feature = "capture"))]
mod related_acceptance;
mod release_facts;
pub(in crate::ui) mod sticky_hero;
pub(super) mod track_release;

use std::{
    borrow::Cow,
    cell::Cell,
    rc::Rc,
    sync::{Arc, atomic::Ordering},
};

use gpui::{Context, FontWeight, IntoElement, Role, accesskit::Toggled, div, prelude::*, px, rgb};
use guise::{Button, Icon, IconName, Size, Variant};

use crate::{
    music::{
        ArtistProfile, ConfirmedLink, ObjectKind, PageSpace, PageUpdate, ScopedPage,
        load_catalog_page, load_spaced_page,
    },
    playback::{CollectionPlan, QueueEntry, can_resolve},
    playlist::{PlaylistKey, PlaylistTrack},
    storage::Store,
    telemetry::diagnostics,
    ui::{
        MainView,
        components::{
            Activate, button,
            content_state::{ContentPresentation, error_state, loading_state, refresh_indicator},
            entity_link,
            glass_control::Tone,
            music::{control, time_label},
        },
        connections::SourceFailure,
        design_system::icons,
        fluid_glass::{PageAtmosphere, tokens},
        playlist::{navigation, popup::MenuKind},
        settings::OriginalRequest,
        theme::{ELEVATED, primary, secondary, surface_border},
        workspace::{MusicTarget, PageState, Route, pins::pin_of_object},
    },
};

use super::{
    MusicUi, PlaybackAction,
    artist_profile::{Discography, FocusRestore, ReleaseFilters, ReleaseFocus},
    catalog_route, detail_style, heading,
    release_profile::ReleaseView,
    run_job, status,
};
use hero::{Hero, HeroArtwork};
use presentation::uses_shared_presentation;
use release_facts::ReleaseFacts;
use sticky_hero::CollapsingMediaHero;

pub(super) struct Detail {
    pub(super) target: MusicTarget,
    pub(super) data: Option<ScopedPage>,
    pub(super) links: Vec<ConfirmedLink>,
    pub(super) error: Option<SourceFailure>,
    hidden: bool,
    pub(super) copied_platform: Option<String>,
    pub(super) search_open: bool,
    discover_sources: bool,
    pub(super) show_all_tracks: bool,
    pub(super) singles_filter: Option<bool>,
    pub(super) artist: Option<ArtistProfile>,
    pub(super) discography: Discography,
    pub(super) release_filters: ReleaseFilters,
    pub(super) artist_return: Option<ReleaseFocus>,
    pub(super) artist_restore: Option<FocusRestore>,
    pub(super) release: ReleaseView,
    pub(super) restoring_alias_focus: bool,
}

impl Detail {
    pub(super) fn restore_page_state(&mut self, state: &PageState, cx: &Context<MainView>) {
        match self.target.object.kind {
            ObjectKind::Artist => {
                let location = match state {
                    PageState::Artist(location) => Some(location),
                    _ => None,
                };
                self.restore_artist_location(location, cx);
            }
            ObjectKind::Album => {
                let location = match state {
                    PageState::Release(location) => Some(location),
                    _ => None,
                };
                if let Some(active) = self.release.restore_location(location, cx) {
                    self.data = Some(active);
                }
            }
            _ => {}
        }
    }

    pub(super) fn new(target: MusicTarget) -> Self {
        Self {
            target,
            data: None,
            links: Vec::new(),
            error: None,
            hidden: false,
            copied_platform: None,
            search_open: false,
            discover_sources: false,
            show_all_tracks: false,
            singles_filter: None,
            artist: None,
            discography: Default::default(),
            release_filters: ReleaseFilters::default(),
            artist_return: None,
            artist_restore: None,
            release: ReleaseView::default(),
            restoring_alias_focus: false,
        }
    }

    fn has_cross_provider_data(&self) -> bool {
        self.data
            .as_ref()
            .is_some_and(|data| data.page.reference.provider != self.target.object.provider)
    }

    fn source_hints_visible(&self) -> bool {
        !self.hidden
            && !self.has_cross_provider_data()
            && (self.data.is_some()
                || (self.target.profile.is_none()
                    && self.target.object.provider != crate::providers::ProviderId::Jellyfin))
    }

    pub(super) fn display_target(&self) -> Cow<'_, MusicTarget> {
        if let Some(data) = self
            .data
            .as_ref()
            .filter(|_| self.target.object.kind == ObjectKind::Album)
        {
            Cow::Owned(MusicTarget {
                object: data.page.reference.clone(),
                profile: data.profile.clone(),
                title: data.page.title.clone(),
                artwork: data.page.artwork.clone(),
            })
        } else {
            Cow::Borrowed(&self.target)
        }
    }

    pub(super) fn confirmed_release_presentation(
        &self,
    ) -> Option<detail_style::ReleasePresentation> {
        self.release
            .release_kind(self.data.as_ref())
            .map(detail_style::ReleasePresentation::from_kind)
    }

    fn release_kind_label(&self) -> &'static str {
        self.confirmed_release_presentation().map_or(
            crate::tr!("catalog.release"),
            detail_style::ReleasePresentation::label,
        )
    }

    fn release_artwork(&self) -> Option<&str> {
        (self.target.object.kind == ObjectKind::Album)
            .then(|| self.release.alternate_artwork(self.data.as_ref()))
            .flatten()
    }

    fn release_year(&self) -> Option<u32> {
        (self.target.object.kind == ObjectKind::Album)
            .then(|| self.release.alternate_year(self.data.as_ref()))
            .flatten()
    }
}

fn artist_artwork(profile: &ArtistProfile) -> Option<&str> {
    profile
        .sources
        .iter()
        .find_map(|source| source.page.artwork.as_deref())
}

fn artist_banner(profile: &ArtistProfile) -> Option<&str> {
    profile
        .sources
        .iter()
        .find_map(|source| source.page.artist_details.as_ref()?.banner.as_deref())
}

pub(super) fn playlist_key(data: &ScopedPage) -> PlaylistKey {
    let reference = &data.page.reference;
    PlaylistKey::Source {
        provider: reference.provider,
        profile: data.profile.clone(),
        id: crate::model::scoped_key(reference.kind, &reference.id),
    }
}

pub(super) fn object_entry(key: &PlaylistKey, index: usize, track: &PlaylistTrack) -> QueueEntry {
    QueueEntry {
        playlist: key.clone(),
        playlist_revision: None,
        index,
        track: track.clone(),
        recommendations: Vec::new(),
    }
}

impl MusicUi {
    pub(in crate::ui) fn discard_alias_focus_restore(
        &mut self,
        discard: impl FnOnce() -> bool,
    ) -> bool {
        if let Some(detail) = self
            .object
            .as_mut()
            .filter(|detail| detail.restoring_alias_focus)
            && discard()
        {
            detail.restoring_alias_focus = false;
            detail.artist_restore = None;
            detail.release.discard_focus_restore();
            return true;
        }
        false
    }
}

impl MainView {
    pub(in crate::ui) fn catalog_header_original_request(&self) -> Option<OriginalRequest> {
        let detail = self.displayed_music_object()?;
        let target = detail.display_target();
        let kind = target.object.kind;
        if !matches!(kind, ObjectKind::Artist | ObjectKind::Album) {
            return None;
        }
        let page = detail.data.as_ref().map(|data| data.page.as_ref());
        let title = page
            .map(|page| page.title.as_str())
            .filter(|title| !title.trim().is_empty())
            .or_else(|| {
                detail
                    .source_hints_visible()
                    .then_some(target.title.as_str())
            })?;
        let request = OriginalRequest::new(kind, title)?;
        Some(match page {
            Some(page) if kind == ObjectKind::Album => request.with_metadata(
                page.artists.first().map(String::as_str),
                None,
                page.version.as_deref(),
                page.year,
            ),
            _ => request,
        })
    }

    pub(in crate::ui) fn object_atmosphere(&self) -> Option<PageAtmosphere<'_>> {
        let detail = self.displayed_music_object();
        let target = match self.workspace.routes.current() {
            _ if self.has_selected_release() => &detail?.target,
            route => route.music_target()?,
        };
        let detail = detail.filter(|detail| &detail.target == target);
        let page = detail.and_then(|detail| detail.data.as_ref());
        let artwork = detail
            .and_then(|detail| detail.artist.as_ref())
            .and_then(artist_artwork)
            .or_else(|| {
                page.and_then(|data| {
                    data.page
                        .artwork
                        .as_deref()
                        .or_else(|| data.page.artist_details.as_ref()?.banner.as_deref())
                })
            })
            .or_else(|| detail.and_then(Detail::release_artwork))
            .or_else(|| {
                (detail.is_none_or(Detail::source_hints_visible))
                    .then_some(target.artwork.as_deref())
                    .flatten()
            });
        Some(PageAtmosphere::object(&target.object, artwork))
    }

    pub(in crate::ui) fn album_offline_info(
        &self,
    ) -> Option<(&str, &[crate::playlist::PlaylistTrack])> {
        let detail = self.displayed_music_object()?;
        if detail.target.object.kind != ObjectKind::Album {
            return None;
        }
        let page = &detail.data.as_ref()?.page;
        (1..=256)
            .contains(&page.tracks.len())
            .then_some((&page.title, &page.tracks))
    }

    pub(in crate::ui) fn object_radio_entry(&self, index: usize) -> Option<QueueEntry> {
        let data = self.displayed_music_object()?.data.as_ref()?;
        let track = data.page.tracks.get(index)?;
        Some(object_entry(&playlist_key(data), index, track))
    }

    pub(in crate::ui) fn forget_artist_discography(&mut self) {
        self.music.artist_discography = None;
    }

    pub(in crate::ui) fn request_music_sources(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = self.music.object.as_mut() else {
            return;
        };
        if detail.discover_sources
            || self.workspace.routes.service_space() != Some(detail.target.object.provider)
        {
            return;
        }
        detail.discover_sources = true;
        let target = detail.target.clone();
        self.music.request = None;
        self.load_music_object(target, cx);
    }

    pub(super) fn load_music_object(&mut self, target: MusicTarget, cx: &mut Context<Self>) {
        if self.music.request.is_some() {
            return;
        }
        let catalog = self.workspace.routes.current().catalog_id().cloned();
        match self.music.object.as_mut() {
            Some(detail) if detail.target == target => detail.error = None,
            _ => {
                let mut detail = Detail::new(target.clone());
                detail.restore_page_state(self.workspace.routes.state(), cx);
                self.music.object = Some(detail);
            }
        }
        let space = if self.workspace.routes.service_space() == Some(target.object.provider)
            && !self
                .music
                .object
                .as_ref()
                .is_some_and(|detail| detail.discover_sources)
        {
            PageSpace::Service
        } else {
            PageSpace::Unified
        };
        let expected_target = target.clone();
        let action = diagnostics::Action::page(target.object.provider, target.object.kind.path());
        let first_content = Cell::new(action);
        let route_selection = self.workspace.routes.selection().0;
        self.music.request = Some(run_job(
            cx,
            move |cancelled, tx| {
                diagnostics::with_action(action, || {
                    let emit = |update| {
                        let _ = tx.try_send(update);
                    };
                    let id = catalog.or_else(|| {
                        let binding = catalog_route::binding(&target)?;
                        Store::open_default()
                            .ok()?
                            .resolve_catalog_binding(&binding)
                            .ok()
                    });
                    if let Some(id) = id {
                        if space == PageSpace::Service {
                            emit(PageUpdate::Catalog(id));
                            load_spaced_page(
                                space,
                                &target.object,
                                target.profile.as_deref(),
                                cancelled,
                                emit,
                            );
                        } else {
                            load_catalog_page(&id, cancelled, emit);
                        }
                    } else if catalog_route::is_catalogue_kind(target.object.kind)
                        && target.object.provider.is_profile_scoped()
                    {
                        emit(PageUpdate::Error {
                            message: crate::trf!(
                                "catalog.profile-required",
                                service = target.object.provider.display_name()
                            ),
                            hide: true,
                            needs_sign_in: true,
                        });
                    } else {
                        load_spaced_page(
                            space,
                            &target.object,
                            target.profile.as_deref(),
                            cancelled,
                            emit,
                        );
                    }
                    if cancelled.load(Ordering::Relaxed) {
                        diagnostics::catalog("catalog_cancelled");
                    }
                    Ok(())
                })
            },
            move |view, update, cx| {
                let route = view.workspace.routes.current();
                if view.workspace.routes.selection().0 != route_selection
                    || route.music_target() != Some(&expected_target)
                {
                    return;
                }
                let catalog_route = route.catalog_id().is_some();
                let Some(detail) = view
                    .music
                    .object
                    .as_mut()
                    .filter(|detail| detail.target == expected_target)
                else {
                    return;
                };
                match update {
                    PageUpdate::Catalog(id) => view.promote_catalog_route(id, cx),
                    PageUpdate::Data(page) => {
                        if let Some(action) = first_content.take() {
                            action.content();
                        }
                        if page.page.reference.kind == ObjectKind::Artist {
                            if !page.page.releases.is_empty() {
                                view.music.artist_discography = Some(page.clone());
                            }
                            if detail.artist.is_none() {
                                detail.set_artist(Some(ArtistProfile::from_source(page.clone())));
                            }
                        }
                        detail.hidden = false;
                        detail.error = None;
                        if !detail
                            .release
                            .keep_active_on_origin_update(detail.data.as_ref(), &page)
                        {
                            detail.data = Some(page.clone());
                        }
                        view.refresh_genius_credits(cx);
                        view.observe_prefetched_page(&page);
                        view.prefetch_music_relations(&page, cx);
                        view.refresh_track_release(cx);
                    }
                    PageUpdate::Artist(profile) => {
                        detail.data = profile.sources.first().cloned();
                        if detail.data.is_some() {
                            detail.hidden = false;
                            detail.set_artist(Some(profile));
                        } else {
                            detail.set_artist(None);
                        }
                    }
                    PageUpdate::Release(profile) => {
                        let armed = view.music.artist_play.as_ref() == Some(&expected_target);
                        detail.data = detail.release.update(profile);
                        let mut playable = false;
                        if let Some(active) = detail.data.clone() {
                            playable = active
                                .page
                                .tracks
                                .iter()
                                .any(|track| can_resolve(&playlist_key(&active), track));
                            detail.hidden = false;
                            view.refresh_genius_credits(cx);
                            view.prefetch_music_relations(&active, cx);
                        }
                        if armed && playable {
                            view.music.artist_play.take();
                            view.play_object(None, PlaybackAction::Play, cx);
                        }
                    }
                    PageUpdate::Links(links) => detail.links = links,
                    PageUpdate::Error {
                        message,
                        hide,
                        needs_sign_in,
                    } => {
                        detail.error = Some(SourceFailure {
                            message,
                            needs_sign_in,
                        });
                        if hide && catalog_route && detail.data.is_none() {
                            detail.hidden = true;
                        }
                        if hide && !catalog_route {
                            let provider = detail.target.object.provider;
                            if detail.has_cross_provider_data() {
                                detail
                                    .links
                                    .retain(|link| link.platform != provider.as_str());
                                if detail.copied_platform.as_deref() == Some(provider.as_str()) {
                                    detail.copied_platform = None;
                                }
                            } else {
                                detail.hidden = true;
                                detail.data = None;
                                detail.set_artist(None);
                                detail.links.clear();
                            }
                            view.forget_account_playlists(provider, None, cx);
                            view.forget_artist_discography();
                            view.refresh_genius_credits(cx);
                            view.refresh_track_release(cx);
                        }
                    }
                }
                cx.notify();
            },
            |view, _, _| {
                view.music.artist_play.take();
            },
        ));
        cx.notify();
    }

    pub(in crate::ui) fn object_view(
        &self,
        compact: bool,
        content_width: f32,
        short: bool,
        collapsing: Option<CollapsingMediaHero>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let mut content = div()
            .id("music-object-page")
            .accessibility_id("music-object-page")
            .role(Role::Group)
            .aria_label(crate::tr!("catalog.music-page"))
            .flex()
            .flex_col()
            .gap(px(15.));
        if let Route::PublicMusic { link } = self.workspace.routes.current() {
            return content.child(self.public_music_card(
                link,
                compact || short,
                content_width,
                cx,
            ));
        }
        let in_release = self.has_selected_release();
        if let Route::LocalTrack(target) = self.workspace.routes.current()
            && !in_release
        {
            return content
                .child(self.local_track_detail(target, compact, content_width, short, cx))
                .children(self.track_credits_block(&target.track, cx));
        }
        let Some(detail) = self.displayed_music_object() else {
            return content;
        };
        let target = &detail.target;
        let kind = target.object.kind;
        let controls = self.glass_controls(cx);
        let high_contrast = self.fluid_high_contrast(cx);
        let ink = detail_style::Ink::new(true, high_contrast);
        let compact = compact || short;
        let glass_compact = compact;
        content = content.when(glass_compact, |content| {
            content.gap(px(if kind == ObjectKind::Artist {
                tokens::space::XS
            } else {
                tokens::space::SM
            }))
        });
        let page = detail.data.as_ref().map(|data| data.page.as_ref());
        let recording = (kind == ObjectKind::Track).then_some(page).flatten();
        let playing_recording = recording.is_some()
            && self
                .player
                .read(cx)
                .current_entry()
                .and_then(|entry| navigation::track_target(&entry.playlist, &entry.track))
                .is_some_and(|playing| {
                    playing.object == target.object
                        && playing.profile.as_deref()
                            == detail
                                .data
                                .as_ref()
                                .and_then(|data| data.profile.as_deref())
                });
        let key = detail.data.as_ref().map(playlist_key);
        let title = page
            .map(|page| page.title.as_str())
            .filter(|title| !title.is_empty())
            .or_else(|| {
                (detail.source_hints_visible() && !target.title.is_empty())
                    .then_some(target.title.as_str())
            })
            .unwrap_or(kind.label());
        let artist = detail.artist.as_ref();
        let artwork = artist
            .and_then(artist_artwork)
            .or_else(|| page.and_then(|page| page.artwork.as_deref()))
            .or_else(|| detail.release_artwork())
            .or_else(|| {
                detail
                    .source_hints_visible()
                    .then_some(target.artwork.as_deref())
                    .flatten()
            });
        let banner = artist.and_then(artist_banner).or_else(|| {
            page.and_then(|page| page.artist_details.as_ref())
                .and_then(|details| details.banner.as_deref())
        });
        let hero = Hero::new(kind, content_width, compact);
        let feature = hero.is_feature();
        content = content.when(feature, |content| content.gap(px(22.)));
        let kind_label = match kind {
            ObjectKind::Artist => crate::tr!("library.artist-column"),
            ObjectKind::Album => detail.release_kind_label(),
            _ => self.displayed_kind_label(kind, page),
        };
        if let Some(collapsing) = collapsing {
            let columns = self.object_hero_columns_height();
            content = content.child(div().h(collapsing.expanded_height() + columns).flex_none());
            if let Some(profile) = artist {
                content = content.child(self.artist_sources(profile, detail, cx));
            } else if !in_release {
                content = content.children(self.music_link_actions(detail, title, cx));
            }
            if kind == ObjectKind::Album && !collapsing.has_room_for_metadata() {
                content = content.children(ReleaseFacts::from_detail(detail).metadata(ink, true));
            }
            if let Some(station) = detail.data.as_ref().and_then(|data| {
                crate::ui::station::yandex_radio_target(
                    &data.page.reference,
                    data.profile.as_deref(),
                    title,
                    artwork,
                )
            }) {
                content = content.child(
                    div().flex().child(
                        detail_style::radio_action(
                            "music-object-station",
                            crate::tr!("catalog.yandex-station"),
                            44,
                            compact,
                            controls,
                            Some(crate::providers::ProviderId::YandexMusic),
                        )
                        .on_activate(cx.listener(
                            move |view, _, window, cx| {
                                view.open_and_start_station(station.clone(), window, cx);
                            },
                        )),
                    ),
                );
            }
        } else {
            let mut station = detail
                .data
                .as_ref()
                .and_then(|data| {
                    crate::ui::station::yandex_radio_target(
                        &data.page.reference,
                        data.profile.as_deref(),
                        title,
                        artwork,
                    )
                })
                .map(|target| {
                    detail_style::radio_action(
                        "music-object-station",
                        crate::tr!("catalog.yandex-station"),
                        44,
                        compact,
                        controls,
                        Some(crate::providers::ProviderId::YandexMusic),
                    )
                    .on_activate(cx.listener(move |view, _, window, cx| {
                        view.open_and_start_station(target.clone(), window, cx);
                    }))
                    .into_any_element()
                });
            let mut artist_radio = detail
                .data
                .as_ref()
                .filter(|data| kind == ObjectKind::Artist && self.can_start_artist_radio(data))
                .map(|data| {
                    let data = data.clone();
                    {
                        detail_style::radio_action(
                            "music-object-artist-radio",
                            crate::tr!("catalog.artist-radio"),
                            43,
                            compact,
                            controls,
                            None,
                        )
                        .on_activate(cx.listener(move |view, _, window, cx| {
                            view.start_artist_radio(data.clone(), window, cx);
                        }))
                        .into_any_element()
                    }
                });
            let track_radio = kind == ObjectKind::Track
                && self
                    .object_radio_entry(0)
                    .is_some_and(|entry| entry.is_playable() && self.can_start_track_radio(&entry));
            let release_facts =
                (kind == ObjectKind::Album).then(|| ReleaseFacts::from_detail(detail));
            let mut subtitle = page
                .map(|page| {
                    let mut values = Vec::new();
                    values.extend(page.year.map(|year| year.to_string()));
                    values.extend(recording.and_then(|track| track.version.clone()));
                    values.extend(page.duration.map(|ms| time_label(f64::from(ms) / 1000.)));
                    if let Some(audience) = page
                        .artist_details
                        .as_ref()
                        .and_then(detail_style::monthly_audience)
                    {
                        values.push(audience);
                    }
                    values.join(" · ")
                })
                .unwrap_or_default();
            if glass_compact {
                subtitle = if subtitle.is_empty() {
                    kind_label.to_owned()
                } else {
                    format!("{kind_label} · {subtitle}")
                };
            }
            let kind_glyph = match kind {
                ObjectKind::Artist => IconName::UserRound,
                ObjectKind::Album | ObjectKind::Collection | ObjectKind::Playlist => {
                    IconName::ListMusic
                }
                ObjectKind::Station | ObjectKind::Track => IconName::AudioLines,
            };
            let pin_control = pin_of_object(&detail.display_target()).map(|pin| {
                let pin =
                    pin.with_title(page.map_or(target.title.as_str(), |page| page.title.as_str()));
                let pinned = self.is_pinned(&pin.id);
                let pin_button = button(
                    "pin-toggle",
                    if pinned {
                        crate::tr!("action.unpin")
                    } else {
                        crate::tr!("action.pin")
                    },
                    42,
                )
                .when_some(self.pin_status(&pin.id), |pin, status| {
                    pin.aria_description(status)
                })
                .aria_toggled(if pinned {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .h(px(32.))
                .px(px(11.))
                .gap(px(7.))
                .rounded(px(9.))
                .border_color(surface_border())
                .bg(rgb(ELEVATED))
                .when(feature, |pin| {
                    pin.bg(gpui::transparent_black()).text_color(secondary())
                });
                controls
                    .paint(
                        pin_button,
                        if pinned { Tone::Selected } else { Tone::Quiet },
                    )
                    .when(glass_compact, |pin| {
                        pin.size(px(tokens::size::SM))
                            .px_0()
                            .justify_center()
                            .tooltip(guise::tooltip(if pinned {
                                crate::tr!("action.unpin")
                            } else {
                                crate::tr!("action.pin")
                            }))
                    })
                    .child(
                        icons::animated_glyph(
                            "music-object-pin-icon",
                            icons::Glyph::Pin,
                            pinned,
                            18.,
                            None,
                            cx,
                        )
                        .into_any_element(),
                    )
                    .when(!glass_compact, |pin| {
                        pin.child(div().text_size(px(12.)).child(if pinned {
                            crate::tr!("action.unpin")
                        } else {
                            crate::tr!("action.pin")
                        }))
                    })
                    .on_activate(cx.listener(move |view, _, _, cx| {
                        view.toggle_pin(pin.clone(), cx);
                    }))
            });
            let playable = page
                .zip(key.as_ref())
                .is_some_and(|(page, key)| page.tracks.iter().any(|track| can_resolve(key, track)));
            let optical = matches!(kind, ObjectKind::Artist | ObjectKind::Album);
            let (inline_pin, pin_control) = if optical && playable {
                (pin_control, None)
            } else {
                (None, pin_control)
            };
            let stage = hero.stage();
            let total_seconds = page.and_then(|page| {
                page.tracks
                    .iter()
                    .map(|track| track.duration.map(u64::from))
                    .sum::<Option<u64>>()
                    .filter(|total| *total > 0)
                    .or_else(|| page.duration.map(|millis| u64::from(millis) / 1000))
            });
            let track_total = page
                .map(|page| page.tracks.len())
                .filter(|count| *count > 0);
            let byline = page.zip(key.as_ref()).and_then(|(page, key)| {
                self.object_header_credits(
                    div()
                        .text_size(px(if stage && !compact { 16. } else { 12. }))
                        .line_height(px(if stage && !compact { 22. } else { 16. }))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if stage {
                            ink.primary.opacity(0.90)
                        } else {
                            ink.secondary
                        }),
                    page,
                    key,
                    cx,
                )
            });
            let album_link = page.zip(key.as_ref()).and_then(|(page, key)| {
                let name = page
                    .album
                    .as_deref()
                    .filter(|_| kind == ObjectKind::Track)?;
                let destination =
                    navigation::related(key, ObjectKind::Album, name, page.album_ref.as_ref());
                Some(entity_link::text(
                    div().truncate().text_color(ink.secondary),
                    "music-object-album",
                    name,
                    destination,
                    36,
                    cx,
                ))
            });
            let mut facts = Vec::new();
            if let Some(page) = page.filter(|_| stage && release_facts.is_none()) {
                if let Some(year) = page.year {
                    facts.push(year.to_string());
                }
                if let Some(count) = track_total {
                    facts.push(crate::ui::labels::track_count(count));
                }
                if let Some(seconds) = total_seconds {
                    facts.push(detail_style::duration_label(seconds));
                }
            }
            let ledger = stage
                && !compact
                && !matches!(kind, ObjectKind::Artist | ObjectKind::Album)
                && content_width >= 1260.
                && page.is_some();
            let aside = ledger.then(|| {
                let value = |text: Option<String>| text.unwrap_or_else(|| "—".to_owned());
                let rows = vec![
                    (
                        crate::tr!("playlist.caption-tracks"),
                        value(
                            track_total
                                .map(|count| crate::localization::active().integer(count as u64)),
                        ),
                    ),
                    (
                        crate::tr!("playlist.caption-duration"),
                        value(total_seconds.map(detail_style::duration_label)),
                    ),
                ];
                detail_style::catalogue(rows, ink)
            });
            let artist_details = page.and_then(|page| page.artist_details.as_ref());
            let listeners = artist_details
                .filter(|_| artist.is_none())
                .and_then(|details| details.monthly_listeners);
            let audience = artist_details
                .and_then(|details| details.monthly_listeners_caption.as_ref())
                .filter(|_| {
                    artist.is_none() && listeners.is_none() && stage && kind == ObjectKind::Artist
                });
            let hero_body = hero
                .body()
                .when(stage, |body| {
                    body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(tokens::space::SM))
                            .child(detail_style::eyebrow(kind_label, ink, compact))
                            .children(release_facts.as_ref().map(|facts| facts.source())),
                    )
                })
                .when(!stage && !glass_compact, |body| {
                    body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(tokens::text::CAPTION))
                            .text_color(ink.secondary)
                            .when(
                                matches!(kind, ObjectKind::Artist | ObjectKind::Album),
                                |label| label.letter_spacing(0.12).child(kind_label.to_uppercase()),
                            )
                            .when(
                                !matches!(kind, ObjectKind::Artist | ObjectKind::Album),
                                |label| {
                                    label
                                        .child(
                                            Icon::new(kind_glyph)
                                                .pixel_size(px(15.))
                                                .color(ink.secondary),
                                        )
                                        .child(kind_label)
                                },
                            ),
                    )
                })
                .child({
                    let title_control =
                        hero.title(heading("music-object-title", title.to_owned()), title);
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            title_control
                                .min_w_0()
                                .text_color(ink.primary)
                                .tooltip(guise::tooltip(title.to_owned())),
                        )
                        .when(page.is_some(), |title| {
                            title.child(div().w(px(24.)).flex_none().children(
                                if uses_shared_presentation(kind) {
                                    let state =
                                        detail.content_presentation(self.music_request_pending());
                                    (state == ContentPresentation::Refreshing)
                                        .then(|| {
                                            state.render_status(
                                                "music-object-loading",
                                                crate::tr!("catalog.refreshing"),
                                                None,
                                                cx,
                                            )
                                        })
                                        .flatten()
                                } else {
                                    self.music_request_pending().then(|| {
                                        refresh_indicator(
                                            "music-object-loading",
                                            crate::tr!("catalog.refreshing"),
                                            cx,
                                        )
                                    })
                                },
                            ))
                        })
                        .into_any_element()
                })
                .children(byline)
                .children(release_facts.and_then(|facts| facts.metadata(ink, compact)))
                .children(album_link)
                .when(playing_recording, |body| {
                    body.children(self.player.read(cx).sound_details(false))
                })
                .children(recording.and_then(|track| track.isrc.as_ref()).map(|isrc| {
                    div()
                        .text_color(ink.secondary)
                        .text_size(px(tokens::text::CAPTION))
                        .child(format!("ISRC · {isrc}"))
                }))
                .children(
                    recording
                        .and_then(|_| self.object_radio_entry(0))
                        .map(|entry| div().flex().child(self.track_lyrics_action(entry, cx))),
                )
                .children(
                    recording
                        .and_then(|recording| {
                            Some(OriginalRequest::new(kind, title)?.with_metadata(
                                recording.artists.first().map(String::as_str),
                                recording.album.as_deref(),
                                recording.version.as_deref(),
                                recording.year,
                            ))
                        })
                        .or_else(|| {
                            (kind == ObjectKind::Artist && !detail.hidden)
                                .then(|| self.catalog_header_original_request())
                                .flatten()
                        })
                        .map(|request| self.acquisition_entrypoint(request, cx)),
                )
                .when_some(
                    listeners.filter(|_| stage && kind == ObjectKind::Artist),
                    |body, listeners| {
                        body.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(if compact { 7. } else { 11. }))
                                .child(
                                    div()
                                        .text_size(px(if compact { 18. } else { 30. }))
                                        .line_height(px(if compact { 20. } else { 34. }))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(ink.primary)
                                        .child(detail_style::group_number(listeners)),
                                )
                                .child(
                                    div()
                                        .text_size(px(if compact { 10. } else { 12. }))
                                        .text_color(ink.secondary)
                                        .child(crate::localization::format_count(
                                            crate::localization::active(),
                                            listeners,
                                            "count.monthly-unit",
                                        )),
                                ),
                        )
                    },
                )
                .when_some(audience, |body, caption| {
                    body.child(
                        div()
                            .text_size(px(if compact { 12. } else { 16. }))
                            .text_color(ink.secondary)
                            .child(caption.clone()),
                    )
                })
                .when(stage && !facts.is_empty() && !ledger, |body| {
                    body.child(
                        div()
                            .text_size(px(if compact { 11. } else { 13. }))
                            .line_height(px(if compact { 14. } else { 17. }))
                            .text_color(ink.secondary)
                            .line_clamp(1)
                            .text_ellipsis()
                            .child(facts.join(" · ")),
                    )
                })
                .when(!stage && !subtitle.is_empty(), |body| {
                    body.child(
                        div()
                            .text_color(ink.secondary)
                            .when(feature, |subtitle| subtitle.text_size(px(15.)))
                            .child(subtitle),
                    )
                })
                .when(playable, |body| {
                    body.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(tokens::space::SM))
                            .pt(px(if stage {
                                if compact {
                                    tokens::space::XS
                                } else {
                                    tokens::space::SM
                                }
                            } else if feature {
                                6.
                            } else {
                                3.
                            }))
                            .child({
                                let current = key == self.player_snapshot.key && key.is_some();
                                let status = current.then_some(&self.player_snapshot.status);
                                let playing =
                                    matches!(status, Some(crate::playback::Status::Playing));
                                let paused =
                                    matches!(status, Some(crate::playback::Status::Paused));
                                let loading =
                                    matches!(status, Some(crate::playback::Status::Loading));
                                let (label, state) = if loading {
                                    (crate::tr!("status.loading"), icons::GlyphState::Loading)
                                } else if playing {
                                    (crate::tr!("action.pause"), icons::GlyphState::Rest)
                                } else {
                                    (crate::tr!("action.listen"), icons::GlyphState::Rest)
                                };
                                icons::hero_play(
                                    "music-object-play",
                                    label,
                                    playing,
                                    if compact { 40. } else { 56. },
                                    37,
                                    state,
                                    cx,
                                )
                                .when(!loading, |button| {
                                    button.on_activate(cx.listener(move |view, _, _, cx| {
                                        if playing || paused {
                                            view.player.update(cx, |bar, cx| {
                                                bar.command(
                                                    cx,
                                                    crate::playback::Playback::toggle_pause,
                                                )
                                            });
                                        } else {
                                            view.play_object(None, PlaybackAction::Play, cx);
                                        }
                                    }))
                                })
                                .into_any_element()
                            })
                            .when(kind != ObjectKind::Track, |bar| {
                                let shuffle = if !compact && kind != ObjectKind::Artist {
                                    icons::secondary_action(
                                        "music-object-shuffle",
                                        crate::tr!("catalog.shuffle"),
                                        Some(icons::Glyph::Shuffle),
                                        false,
                                        38,
                                        true,
                                        cx,
                                    )
                                    .on_activate(cx.listener(|view, _, _, cx| {
                                        view.play_object(None, PlaybackAction::Shuffle, cx);
                                    }))
                                    .into_any_element()
                                } else {
                                    let control = feature_action(control(
                                        "music-object-shuffle",
                                        crate::tr!("playlist.shuffle-play"),
                                        IconName::Shuffle,
                                        38,
                                        true,
                                        false,
                                        false,
                                    ));
                                    detail_style::secondary_icon(control, controls)
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.play_object(None, PlaybackAction::Shuffle, cx)
                                        }))
                                        .into_any_element()
                                };
                                bar.child(shuffle)
                            })
                            .child(
                                detail_style::secondary_icon(
                                    feature_action(control(
                                        "music-object-enqueue",
                                        crate::tr!("player.add-to-queue"),
                                        IconName::ListEnd,
                                        39,
                                        true,
                                        false,
                                        false,
                                    )),
                                    controls,
                                )
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.play_object(None, PlaybackAction::Append, cx)
                                    },
                                )),
                            )
                            .children(
                                recording
                                    .and_then(|track| track.tracks.first())
                                    .zip(key.as_ref())
                                    .map(|(track, key)| {
                                        self.like_control(
                                            "music-object-track-like",
                                            40,
                                            key,
                                            track,
                                            cx,
                                        )
                                    }),
                            )
                            .when(track_radio || recording.is_some(), |bar| {
                                bar.child(self.playlist_menu_trigger(
                                    "music-object-track-menu",
                                    crate::tr!("track.actions"),
                                    IconName::Ellipsis,
                                    40,
                                    MenuKind::ObjectTrack(0),
                                    cx,
                                ))
                            })
                            .children(artist_radio.take())
                            .children(station.take())
                            .children(inline_pin),
                    )
                })
                .when(
                    pin_control.is_some() || artist_radio.is_some() || station.is_some(),
                    |body| {
                        body.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(7.))
                                .pt(px(if stage {
                                    if compact { 1. } else { 6. }
                                } else if feature {
                                    6.
                                } else {
                                    3.
                                }))
                                .children(pin_control)
                                .children(artist_radio)
                                .children(station),
                        )
                    },
                )
                .when(!detail.hidden && !in_release, |body| {
                    if let Some(profile) = artist {
                        body.child(self.artist_sources(profile, detail, cx))
                    } else {
                        body.children(self.music_link_actions(detail, title, cx))
                    }
                });
            let hero_frame = hero.frame(
                HeroArtwork {
                    image: artwork,
                    banner,
                    fallback: crate::ui::fluid_glass::artwork::Seed::object(&target.object),
                    scale: 1.,
                },
                hero_body,
                aside,
                high_contrast,
                self.music_hero_motion(),
            );
            content = content.child(hero_frame);
        }
        let show_tracks_first = (glass_compact && kind != ObjectKind::Track
            || matches!(kind, ObjectKind::Album | ObjectKind::Artist))
            && page.is_some_and(|page| !page.tracks.is_empty());
        let mut status = if uses_shared_presentation(kind) {
            self.artist_release_status(detail, cx)
        } else {
            let loading = (self.music_request_pending()
                && page.is_none()
                && detail.error.is_none())
            .then(|| {
                loading_state(
                    "music-object-loading",
                    crate::tr!("catalog.loading-page"),
                    cx,
                )
            });
            let error = detail
                .error
                .as_ref()
                .filter(|error| detail.hidden || artist.is_some() || !error.needs_sign_in)
                .map(|error| {
                    let message = status("music-object-error", error.message.clone());
                    let action = if error.needs_sign_in {
                        self.provider_recovery_action(
                            "music-object-connect",
                            target.object.provider,
                            39,
                            cx,
                        )
                        .variant(Variant::Light)
                    } else {
                        let target = target.clone();
                        quiet_action(
                            Button::new("music-object-retry", crate::tr!("action.retry"))
                                .variant(Variant::Default),
                        )
                        .tab_order(39)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            crate::music::clear_page_failure(&target.object);
                            view.load_music_object(target.clone(), cx);
                        }))
                    };
                    if page.is_none() {
                        div().child(
                            error_state("music-object-error", error.message.clone(), None, cx)
                                .child(action.size(Size::Xs)),
                        )
                    } else if feature || glass_compact {
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(if glass_compact { 8. } else { 12. }))
                            .child(message.text_size(px(13.)))
                            .child(action.size(Size::Xs))
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(15.))
                            .child(message)
                            .child(div().flex().child(action))
                    }
                });
            (loading.is_some() || error.is_some()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .children(loading)
                    .children(error)
            })
        };
        if !show_tracks_first || detail.hidden {
            content = content.children(status.take());
        }
        if detail.hidden {
            return content;
        }
        let standalone_release = kind == ObjectKind::Album && !in_release;
        let clearance = collapsing.map_or(gpui::Pixels::ZERO, |_| {
            CollapsingMediaHero::collapsed_height()
        });
        if let Some((data, key)) = detail.data.as_ref().zip(key) {
            let related = (kind == ObjectKind::Artist)
                .then(|| self.related_artists(data, content_width, cx))
                .flatten();
            let track_width = content_width;
            let tracks = self.object_tracks(
                detail,
                &data.page,
                &key,
                (compact, track_width),
                collapsing.map(|hero| hero.height() + self.object_hero_columns_height()),
                cx,
            );
            if kind == ObjectKind::Artist {
                let pending = self.music_request_pending();
                let failed = detail.error.is_some();
                let related_supported = data.page.artist_details.is_some();
                let biography_supported = artist.map_or(related_supported, |profile| {
                    profile
                        .sources
                        .iter()
                        .any(|source| source.page.artist_details.is_some())
                });
                return content
                    .child(artist_sections::ArtistSections {
                        tracks: artist_sections::SectionContent::resolve(
                            tracks.map(IntoElement::into_any_element),
                            true,
                            pending,
                            failed,
                        ),
                        related: artist_sections::SectionContent::resolve(
                            related.map(IntoElement::into_any_element),
                            related_supported,
                            pending,
                            failed,
                        ),
                        releases: artist_sections::SectionContent::resolve(
                            self.artist_releases(detail, compact, content_width, clearance, cx)
                                .or_else(|| self.object_releases(detail, data, compact, cx))
                                .map(IntoElement::into_any_element),
                            true,
                            pending,
                            failed,
                        ),
                        biography: artist_sections::SectionContent::resolve(
                            artist.map_or_else(
                                || {
                                    self.artist_biography(&data.page, cx)
                                        .map(IntoElement::into_any_element)
                                },
                                |profile| {
                                    self.artist_information(profile)
                                        .map(IntoElement::into_any_element)
                                },
                            ),
                            biography_supported,
                            pending,
                            failed,
                        ),
                        notice: status.take(),
                        compact,
                        section_gap: px(if feature { 28. } else { 13. }),
                        scroll: self.scroll.clone(),
                        on_scroll: Rc::new(self.workspace_scroll_input(cx)),
                        clearance,
                        material: controls,
                    })
                    .children(identity_facts::section(data, &detail.links, ink));
            }
            let empty_release = kind == ObjectKind::Album
                && data.page.tracks.is_empty()
                && detail.error.is_none()
                && !self.music_request_pending();
            content = content
                .when(empty_release, |content| {
                    let label = crate::tr!("catalog.release-no-tracks");
                    content.child(div().child(
                        div()
                            .id("music-release-no-tracks")
                            .accessibility_id("music-release-no-tracks")
                            .role(Role::Status)
                            .aria_label(label)
                            .text_color(ink.secondary)
                            .text_size(px(tokens::text::BODY))
                            .py(px(tokens::space::SM))
                            .child(label),
                    ))
                })
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(if feature { 28. } else { 13. }))
                        .when(compact, |section| section.flex_col())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .when(compact, |section| section.w_full())
                                .when(feature && kind == ObjectKind::Album, |section| {
                                    section.max_w(px(super::super::design_system::adaptive_layout::AdaptiveContent::resolve(track_width, None).table_width()))
                                })
                                .children(tracks),
                        ),
                )
                .children(status.take())
                .children(self.artist_releases(detail, compact, content_width, clearance, cx).or_else(|| self.object_releases(detail, data, compact, cx)))
                .children(artist.map_or_else(
                    || self.artist_biography(&data.page, cx).map(IntoElement::into_any_element),
                    |profile| self.artist_information(profile).map(IntoElement::into_any_element),
                ));
        }
        content
            .children(
                standalone_release
                    .then(|| self.release_information(detail))
                    .flatten(),
            )
            .children(recording.and_then(|page| self.track_credits_block(page.tracks.first()?, cx)))
            .children(
                detail
                    .data
                    .as_ref()
                    .and_then(|data| identity_facts::section(data, &detail.links, ink)),
            )
    }

    pub(super) fn play_object(
        &mut self,
        selected: Option<usize>,
        action: PlaybackAction,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self
            .displayed_music_object()
            .and_then(|detail| detail.data.clone())
        else {
            return;
        };
        let page = &data.page;
        let key = playlist_key(&data);
        if page.reference.kind == ObjectKind::Album && !matches!(action, PlaybackAction::Append) {
            let plan = Arc::new(CollectionPlan::new(
                key.clone(),
                &page.title,
                page.artwork.as_deref(),
                &page.tracks,
            ));
            let first = selected.unwrap_or_default();
            let entries = plan
                .entries
                .iter()
                .filter(|entry| entry.index >= first)
                .cloned()
                .collect::<Vec<_>>();
            if entries.is_empty() {
                return;
            }
            self.ensure_playlist_favorites(&key, cx);
            self.player.update(cx, |bar, cx| {
                bar.command(cx, |playback| match action {
                    PlaybackAction::Shuffle => playback.shuffle_collection(entries, plan),
                    _ => playback.play_collection(entries, 0, plan),
                });
            });
            return;
        }
        self.play_music_tracks(
            page.tracks
                .iter()
                .skip(selected.unwrap_or_default())
                .map(|track| (key.clone(), track)),
            action,
            cx,
        );
    }
}

fn feature_action(control: guise::ActionIcon) -> guise::ActionIcon {
    control
        .pixel_size(px(36.))
        .radius(Size::Sm)
        .variant(Variant::Subtle)
        .color(primary())
}

fn quiet_action(button: Button) -> Button {
    button.variant(Variant::Subtle).color(secondary())
}
