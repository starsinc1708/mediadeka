mod discography;
mod observations;

use std::collections::BTreeSet;

use gpui::{
    Context, Div, FocusHandle, Pixels, Role, SharedString, Stateful, Window, div, prelude::*, px,
};
use guise::IconName;

use crate::{
    music::{
        ArtistProfile, ArtistRelease, ArtistReleaseSource, ObjectRef, ReleaseKind, ScopedPage,
        normalized,
    },
    providers::ProviderId,
    ui::{
        MainView,
        assets::provider_mark,
        theme::{primary, secondary},
    },
};

use super::{
    detail::{
        Detail,
        artist_sections::{ArtistTab, split_overview},
    },
    detail_style, heading,
};
use discography::{open_id, play_id, source_id};

#[derive(Clone, Default, PartialEq, Eq)]
pub(in crate::ui) struct ReleaseFilters {
    sources: BTreeSet<ProviderId>,
    kind: ReleaseType,
    oldest_first: bool,
}

impl ReleaseFilters {
    fn accepts_source(&self, source: &ArtistReleaseSource) -> bool {
        self.sources.is_empty() || self.sources.contains(&source.object.provider)
    }

    fn accepts(&self, release: &ArtistRelease) -> bool {
        self.kind.accepts(release.kind)
            && release
                .variants
                .iter()
                .any(|source| self.accepts_source(source))
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ReleaseType {
    #[default]
    All,
    Album,
    Ep,
    Single,
    Other,
}

impl ReleaseType {
    const GROUPS: [Self; 4] = [Self::Album, Self::Ep, Self::Single, Self::Other];

    fn group_title(self) -> &'static str {
        match self {
            Self::All => crate::tr!("catalog.discography"),
            Self::Album => crate::tr!("library.albums"),
            Self::Ep => "EP",
            Self::Single => crate::tr!("catalog.singles"),
            Self::Other => crate::tr!("catalog.other-release-types"),
        }
    }

    fn grid_id(self) -> &'static str {
        match self {
            Self::All => "artist-release-rows",
            Self::Album => "artist-overview-album-rows",
            Self::Ep => "artist-overview-ep-rows",
            Self::Single => "artist-overview-single-rows",
            Self::Other => "artist-overview-other-rows",
        }
    }

    fn of(kind: Option<ReleaseKind>) -> Self {
        match kind {
            Some(ReleaseKind::Album) => Self::Album,
            Some(ReleaseKind::Ep) => Self::Ep,
            Some(ReleaseKind::Single) => Self::Single,
            None => Self::Other,
        }
    }

    fn heading_id(self) -> &'static str {
        match self {
            Self::All => "artist-discography-heading",
            Self::Album => "artist-overview-albums",
            Self::Ep => "artist-overview-eps",
            Self::Single => "artist-overview-singles",
            Self::Other => "artist-overview-other",
        }
    }

    fn accepts(self, kind: Option<ReleaseKind>) -> bool {
        self == Self::All || self == Self::of(kind)
    }
}

#[derive(Clone)]
pub(in crate::ui) struct ArtistLocation {
    pub(in crate::ui) scroll: Pixels,
    pub(super) filters: ReleaseFilters,
    pub(super) tab: ArtistTab,
    pub(super) singles_filter: Option<bool>,
    pub(super) focus: Option<ReleaseFocus>,
}

#[derive(Clone)]
pub(super) struct ReleaseFocus {
    control: SharedString,
    object: ObjectRef,
    profile: Option<String>,
    order: isize,
}

impl ReleaseFocus {
    fn targets(&self, source: &ArtistReleaseSource) -> bool {
        self.object == source.object && self.profile == source.profile
    }
}

pub(super) struct FocusRestore {
    source: ReleaseFocus,
    handle: FocusHandle,
    pub(super) applied: bool,
}

impl FocusRestore {
    pub(super) fn new(source: ReleaseFocus, cx: &Context<MainView>) -> Self {
        let handle = cx.focus_handle().tab_index(source.order).tab_stop(true);
        Self {
            source,
            handle,
            applied: false,
        }
    }

    fn available<'a>(
        &self,
        releases: impl Iterator<Item = &'a ArtistRelease>,
        filters: &ReleaseFilters,
    ) -> bool {
        releases
            .filter(|release| filters.accepts(release))
            .any(|release| {
                let mut choices = release
                    .variants
                    .iter()
                    .filter(|source| filters.accepts_source(source));
                choices.next().is_some_and(|chosen| {
                    (self.source.targets(chosen)
                        && (open_id(chosen) == self.source.control
                            || play_id(chosen) == self.source.control))
                        || choices.any(|source| {
                            self.source.targets(source) && source_id(source) == self.source.control
                        })
                })
            })
    }
}

#[derive(Default)]
pub(super) struct Discography {
    indices: std::rc::Rc<[usize]>,
    groups: [std::rc::Rc<[usize]>; 5],
    overview_max_actions: usize,
    sources: BTreeSet<ProviderId>,
    kinds: [bool; 5],
    max_actions: usize,
    has_caption: bool,
}

impl Discography {
    fn shelf(&self, kind: ReleaseType, limit: usize) -> &[usize] {
        let group = &self.groups[kind as usize];
        &group[..group.len().min(limit)]
    }
}

impl Detail {
    pub(super) fn restore_artist_location(
        &mut self,
        location: Option<&ArtistLocation>,
        cx: &Context<MainView>,
    ) {
        self.release_filters =
            location.map_or_else(ReleaseFilters::default, |place| place.filters.clone());
        self.artist_tab = location.map_or(ArtistTab::default(), |place| place.tab);
        self.singles_filter = location.and_then(|place| place.singles_filter);
        self.artist_return = location.and_then(|place| place.focus.clone());
        self.artist_restore = self
            .artist_return
            .clone()
            .map(|focus| FocusRestore::new(focus, cx));
        self.update_discography();
    }

    pub(super) fn set_artist(&mut self, profile: Option<ArtistProfile>) {
        self.artist = profile;
        self.update_discography();
    }

    fn update_discography(&mut self) {
        let Some(profile) = &self.artist else {
            self.discography = Discography::default();
            return;
        };
        let filters = &self.release_filters;
        let mut releases: Vec<_> = profile
            .releases
            .iter()
            .enumerate()
            .filter(|(_, release)| filters.accepts(release))
            .map(|(index, _)| index)
            .collect();
        releases.sort_by(|&left, &right| {
            let (left, right) = (&profile.releases[left], &profile.releases[right]);
            let order = match (&left.date, &right.date) {
                (Some(left), Some(right)) if filters.oldest_first => left.cmp(right),
                _ => right.date.cmp(&left.date),
            };
            order.then_with(|| {
                left.variants[0]
                    .item
                    .title
                    .cmp(&right.variants[0].item.title)
            })
        });
        let max_actions = releases
            .iter()
            .map(|&i| {
                profile.releases[i]
                    .variants
                    .iter()
                    .filter(|v| filters.accepts_source(v))
                    .count()
                    + 1
            })
            .max()
            .unwrap_or(1);
        let has_caption = releases
            .iter()
            .any(|&i| profile.releases[i].date.is_some() || profile.releases[i].kind.is_some());
        let mut sources = BTreeSet::new();
        let mut kinds = [false; 5];
        let mut groups: [Vec<usize>; 5] = Default::default();
        for (index, release) in profile.releases.iter().enumerate() {
            sources.extend(
                release
                    .variants
                    .iter()
                    .map(|variant| variant.object.provider),
            );
            let kind = ReleaseType::of(release.kind) as usize;
            kinds[kind] = true;
            groups[kind].push(index);
        }
        self.discography = Discography {
            groups: groups.map(Into::into),
            overview_max_actions: profile
                .releases
                .iter()
                .map(|release| release.variants.len() + 1)
                .max()
                .unwrap_or(1),
            sources,
            kinds,
            has_caption,
            indices: releases.into(),
            max_actions,
        };
    }
}

impl MainView {
    #[cfg(all(test, windows, feature = "capture"))]
    pub(in crate::ui::music) fn artist_release_focus_bounds_for_capture(
        &self,
    ) -> Option<crate::ui::components::focus_reveal::FocusBounds> {
        self.music.artist_release_focus_bounds.get()
    }

    pub(in crate::ui) fn artist_location(&self, scroll: Pixels) -> Option<ArtistLocation> {
        let detail = self.music.object.as_ref()?;
        (detail.target.object.kind == crate::music::ObjectKind::Artist).then(|| ArtistLocation {
            scroll,
            filters: detail.release_filters.clone(),
            tab: detail.artist_tab,
            singles_filter: detail.singles_filter,
            focus: detail.artist_return.clone(),
        })
    }

    pub(in crate::ui) fn artist_releases_restorable(&self, window: &Window) -> bool {
        let Some(detail) = self.music.object.as_ref() else {
            return true;
        };
        detail.artist_restore.as_ref().is_none_or(|restore| {
            detail.artist.as_ref().is_some_and(|profile| {
                self.artist_focus_available(window, detail, profile, restore)
            })
        }) || !self.music_request_pending()
    }

    pub(in crate::ui) fn take_artist_release_focus(
        &mut self,
        window: &Window,
    ) -> Option<FocusHandle> {
        let detail = self.music.object.as_ref()?;
        let restore = detail.artist_restore.as_ref()?;
        if restore.applied {
            return None;
        }
        let visible = detail
            .artist
            .as_ref()
            .is_some_and(|profile| self.artist_focus_available(window, detail, profile, restore));
        if !visible {
            if !self.music_request_pending() && detail.data.is_some() {
                let detail = self.music.object.as_mut()?;
                detail.artist_restore = None;
                detail.restoring_alias_focus = false;
            }
            return None;
        }
        let detail = self.music.object.as_mut()?;
        let restore = detail.artist_restore.as_mut()?;
        restore.applied = true;
        detail.restoring_alias_focus = false;
        Some(restore.handle.clone())
    }

    fn artist_focus_available(
        &self,
        window: &Window,
        detail: &Detail,
        profile: &ArtistProfile,
        restore: &FocusRestore,
    ) -> bool {
        match detail.artist_tab {
            ArtistTab::Overview => {
                let content = self.adaptive_content(window);
                let compact = content.compact() || window.viewport_size().height < px(560.);
                let wide = split_overview(compact, content.width).is_some()
                    && detail
                        .data
                        .as_ref()
                        .is_some_and(|data| !data.page.tracks.is_empty());
                if restore.source.control == discography::FEATURED_RELEASE_ID {
                    return wide
                        && discography::featured_release(profile)
                            .is_some_and(|(_, source)| restore.source.targets(source));
                }
                let all = ReleaseFilters::default();
                if wide {
                    restore.available(profile.releases.iter(), &all)
                } else {
                    let limit = discography::preview_layout(compact, content.width).1;
                    let visible = ReleaseType::GROUPS.into_iter().flat_map(|kind| {
                        detail
                            .discography
                            .shelf(kind, limit)
                            .iter()
                            .map(|&index| &profile.releases[index])
                    });
                    restore.available(visible, &all)
                }
            }
            ArtistTab::Releases => {
                restore.available(profile.releases.iter(), &detail.release_filters)
            }
            _ => false,
        }
    }

    pub(super) fn artist_sources(
        &self,
        profile: &ArtistProfile,
        detail: &Detail,
        active: Option<&ScopedPage>,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let mut sources = profile
            .sources
            .iter()
            .filter(|source| {
                active.is_none_or(|active| {
                    source.page.reference != active.page.reference
                        || source.profile != active.profile
                })
            })
            .map(|source| {
                let provider = source.page.reference.provider;
                let name = provider.display_name();
                let audience = source
                    .page
                    .artist_details
                    .as_ref()
                    .and_then(detail_style::artist_audience);
                let (exact, caption) = audience.map_or_else(
                    || (name.to_owned(), name.to_owned()),
                    |(exact, visible)| (format!("{name} · {exact}"), format!("{name} · {visible}")),
                );
                let id = format!("artist-profile-source-{}", provider.as_str());
                div()
                    .id(id.clone())
                    .accessibility_id(id)
                    .role(Role::Label)
                    .aria_label(exact.clone())
                    .tooltip(guise::tooltip(exact))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(secondary())
                    .child(provider_mark(provider, 14.))
                    .child(caption)
            })
            .peekable();
        if sources.peek().is_none() && detail.links.is_empty() {
            return None;
        }
        Some(
            div()
                .id("artist-profile-sources")
                .accessibility_id("artist-profile-sources")
                .role(Role::Group)
                .aria_label(crate::tr!("catalog.confirmed-audience"))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .children(sources)
                .when(!detail.links.is_empty(), |row| {
                    row.child(self.playlist_menu_trigger(
                        "music-platform-menu",
                        crate::tr!("catalog.link-actions"),
                        IconName::Ellipsis,
                        73,
                        crate::ui::playlist::popup::MenuKind::ObjectLinks { can_search: false },
                        cx,
                    ))
                }),
        )
    }

    pub(super) fn artist_information(&self, profile: &ArtistProfile) -> Option<Div> {
        let fields = profile.sources.iter().filter_map(|source| {
            Some((
                source.page.reference.provider,
                source.page.artist_details.as_ref()?,
            ))
        });
        let biographies = observations::values(
            fields
                .clone()
                .filter_map(|(provider, details)| Some((provider, details.biography.as_deref()?))),
            |text| text,
        );
        let genres = observations::by_sources(observations::values(
            fields.flat_map(|(provider, details)| {
                details
                    .genres
                    .iter()
                    .map(move |value| (provider, value.as_str()))
            }),
            normalized,
        ));
        if biographies.is_empty() && genres.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    heading("music-artist-biography", crate::tr!("catalog.about-artist"))
                        .text_size(px(22.)),
                )
                .children(
                    biographies
                        .into_iter()
                        .enumerate()
                        .map(|(index, (text, sources))| {
                            let label = observations::source_label(&sources);
                            let id = if index == 0 {
                                "music-artist-biography-text".to_owned()
                            } else {
                                format!("music-artist-biography-{index}")
                            };
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(secondary())
                                        .child(label.clone()),
                                )
                                .child(
                                    div()
                                        .id(id.clone())
                                        .accessibility_id(id)
                                        .role(Role::Label)
                                        .aria_label(format!("{label} · {text}"))
                                        .text_color(primary())
                                        .child(text.to_owned()),
                                )
                        }),
                )
                .children(genres.into_iter().map(|(sources, values)| {
                    let key = sources
                        .iter()
                        .map(|p| p.as_str())
                        .collect::<Vec<_>>()
                        .join("-");
                    let id = format!("artist-profile-genres-{key}");
                    let provider = observations::source_label(&sources);
                    let genres = values.join(", ");
                    let caption = crate::trf!("catalog.genres", provider, genres);
                    div()
                        .id(id.clone())
                        .accessibility_id(id)
                        .role(Role::Label)
                        .aria_label(caption.clone())
                        .text_size(px(13.))
                        .text_color(secondary())
                        .child(caption)
                })),
        )
    }
}
