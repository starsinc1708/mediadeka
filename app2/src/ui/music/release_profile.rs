use std::collections::BTreeMap;

use gpui::{AnyElement, Context, Div, FocusHandle, Pixels, Role, div, prelude::*, px};

use crate::{
    music::{
        MusicPage, ObjectKind, ObjectRef, ReleaseProfile, ScopedPage,
        sound::{matching_album_track, validated_album_peer},
    },
    playlist::PlaylistKey,
    providers::ProviderId,
    ui::{
        MainView,
        components::entity_link,
        playlist::navigation::Destination,
        theme::{primary, secondary},
    },
};

use super::{detail::Detail, heading};

pub(super) fn disc_heading(id: String, disc: usize) -> gpui::Stateful<Div> {
    use crate::ui::fluid_glass::tokens::{space, text};
    let label = crate::trf!("catalog.release-disc", disc);
    div()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::Heading)
        .aria_label(label.clone())
        .px(px(space::SM))
        .py(px(space::XS))
        .text_color(secondary())
        .text_size(px(text::CAPTION))
        .child(label)
}

#[derive(Clone, PartialEq, Eq)]
struct Source {
    object: ObjectRef,
    profile: Option<String>,
}

impl Source {
    fn of(page: &ScopedPage) -> Self {
        Self {
            object: page.page.reference.clone(),
            profile: page.profile.clone(),
        }
    }

    fn matches(&self, page: &ScopedPage) -> bool {
        self.object == page.page.reference && self.profile == page.profile
    }
}

#[derive(Clone)]
struct ReturnLink {
    id: String,
    order: isize,
    source: Source,
    destination: ObjectRef,
}

struct RestoreLink {
    link: ReturnLink,
    handle: FocusHandle,
    applied: bool,
}

struct PeerCounts {
    source: Source,
    counts: BTreeMap<usize, (String, u64, ProviderId)>,
}

impl PeerCounts {
    fn from_release(primary: &ScopedPage, sources: &[ScopedPage]) -> Option<Self> {
        let page = &primary.page;
        if page
            .tracks
            .iter()
            .all(|track| page.track_play_counts.contains_key(&track.id))
        {
            return None;
        }
        let mut counts = BTreeMap::new();
        for peer in sources
            .iter()
            .map(|scope| &scope.page)
            .filter(|peer| !peer.track_play_counts.is_empty() && validated_album_peer(page, peer))
        {
            for (index, (base, candidate)) in page.tracks.iter().zip(&peer.tracks).enumerate() {
                if !page.track_play_counts.contains_key(&base.id)
                    && let Some(count) = peer.track_play_counts.get(&candidate.id)
                    && matching_album_track(base, candidate)
                {
                    counts
                        .entry(index)
                        .or_insert_with(|| (base.id.clone(), *count, peer.reference.provider));
                }
            }
        }
        (!counts.is_empty()).then(|| Self {
            source: Source::of(primary),
            counts,
        })
    }
}

#[derive(Clone)]
pub(in crate::ui) struct ReleaseLocation {
    pub(in crate::ui) scroll: Pixels,
    selection: Option<Source>,
    link: Option<ReturnLink>,
}

#[derive(Default)]
pub(super) struct ReleaseView {
    profile: Option<ReleaseProfile>,
    selection: Option<Source>,
    return_link: Option<ReturnLink>,
    restore_link: Option<RestoreLink>,
    peer_counts: Option<PeerCounts>,
}

impl ReleaseView {
    pub(super) fn confirmed_sources(&self) -> impl Iterator<Item = &ScopedPage> {
        self.profile.iter().flat_map(|profile| &profile.sources)
    }

    pub(super) fn discard_focus_restore(&mut self) {
        self.restore_link = None;
    }

    pub(super) fn restore_location(
        &mut self,
        location: Option<&ReleaseLocation>,
        cx: &Context<MainView>,
    ) -> Option<ScopedPage> {
        self.selection = location.and_then(|place| place.selection.clone());
        self.return_link = location.and_then(|place| place.link.clone());
        self.restore_link = self.return_link.clone().map(|link| RestoreLink {
            handle: cx.focus_handle().tab_index(link.order).tab_stop(true),
            link,
            applied: false,
        });
        self.select_active()
    }

    fn pages<'a>(&'a self, active: Option<&'a ScopedPage>) -> &'a [ScopedPage] {
        self.profile.as_ref().map_or_else(
            || active.map_or(&[][..], std::slice::from_ref),
            |profile| profile.sources.as_slice(),
        )
    }

    pub(super) fn update(&mut self, profile: ReleaseProfile) -> Option<ScopedPage> {
        self.profile = Some(profile);
        self.select_active()
    }

    fn select_active(&mut self) -> Option<ScopedPage> {
        let profile = self.profile.as_ref()?;
        let most_tracks = profile
            .sources
            .iter()
            .map(|source| source.page.tracks.len())
            .max();
        let complete = |source: &&ScopedPage| Some(source.page.tracks.len()) == most_tracks;
        let active = self
            .selection
            .as_ref()
            .and_then(|selected| {
                profile
                    .sources
                    .iter()
                    .filter(complete)
                    .find(|source| selected.matches(source))
            })
            .or_else(|| profile.sources.iter().find(complete))
            .cloned();
        self.peer_counts = active
            .as_ref()
            .and_then(|primary| PeerCounts::from_release(primary, &profile.sources));
        active
    }

    pub(super) fn keep_active_on_origin_update(
        &self,
        active: Option<&ScopedPage>,
        incoming: &ScopedPage,
    ) -> bool {
        self.selection.as_ref().is_some_and(|source| {
            !source.matches(incoming) && active.is_some_and(|page| source.matches(page))
        })
    }

    pub(super) fn alternate_artwork<'a>(
        &'a self,
        active: Option<&'a ScopedPage>,
    ) -> Option<&'a str> {
        self.pages(active)
            .iter()
            .find_map(|source| source.page.artwork.as_deref())
    }

    pub(super) fn play_count(
        &self,
        active: &ScopedPage,
        id: &str,
        index: usize,
    ) -> Option<(u64, Option<ProviderId>)> {
        active
            .page
            .track_play_counts
            .get(id)
            .map(|count| (*count, None))
            .or_else(|| {
                let peers = self
                    .peer_counts
                    .as_ref()
                    .filter(|peers| peers.source.matches(active))?;
                let (track, count, provider) = peers.counts.get(&index)?;
                (track == id).then_some((*count, Some(*provider)))
            })
    }

    pub(super) fn release_kind(
        &self,
        active: Option<&ScopedPage>,
    ) -> Option<crate::music::ReleaseKind> {
        let kind = |source: &ScopedPage| {
            source
                .page
                .release_details
                .as_ref()
                .and_then(|details| details.kind)
                .or_else(|| {
                    source
                        .page
                        .single
                        .then_some(crate::music::ReleaseKind::Single)
                })
        };
        active
            .and_then(kind)
            .or_else(|| self.pages(active).iter().find_map(kind))
    }

    pub(super) fn alternate_year(&self, active: Option<&ScopedPage>) -> Option<u32> {
        self.pages(active)
            .iter()
            .find_map(|source| source.page.year)
    }
}

impl MainView {
    pub(super) fn object_header_credits(
        &self,
        node: Div,
        page: &MusicPage,
        key: &PlaylistKey,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if page.reference.kind == ObjectKind::Album && !self.has_selected_release() {
            entity_link::page_artists_with(node, page, key, |node, id, name, destination, order| {
                self.object_release_link(node, id, name, Some(destination), order, cx)
            })
        } else {
            entity_link::page_artists(node, page, key, cx)
        }
    }

    pub(super) fn object_release_link(
        &self,
        node: Div,
        id: &str,
        name: &str,
        destination: Option<Destination>,
        order: isize,
        cx: &Context<Self>,
    ) -> AnyElement {
        if self
            .music
            .object
            .as_ref()
            .is_some_and(|detail| detail.target.object.kind == ObjectKind::Album)
        {
            let focus = destination
                .as_ref()
                .and_then(|destination| self.release_link_focus(id, destination));
            entity_link::release_text(node, id, name, destination, order, focus, cx)
        } else {
            entity_link::text(node, id, name, destination, order, cx)
        }
    }

    pub(in crate::ui) fn release_location(&self, scroll: Pixels) -> Option<ReleaseLocation> {
        let detail = self.music.object.as_ref()?;
        (detail.target.object.kind == ObjectKind::Album).then(|| ReleaseLocation {
            scroll,
            selection: detail
                .release
                .selection
                .clone()
                .or_else(|| detail.data.as_ref().map(Source::of)),
            link: detail.release.return_link.clone(),
        })
    }

    pub(in crate::ui) fn release_location_ready(&self) -> bool {
        self.music.object.as_ref().is_none_or(|detail| {
            let selection = detail.release.selection.as_ref();
            selection.is_none_or(|selection| {
                detail
                    .data
                    .as_ref()
                    .is_some_and(|page| selection.matches(page))
            }) || !self.music_request_pending()
        })
    }

    pub(in crate::ui) fn take_release_link_focus(&mut self) -> Option<FocusHandle> {
        let detail = self.music.object.as_mut()?;
        let restore = detail.release.restore_link.as_mut()?;
        let page = detail.data.as_ref()?;
        if restore.applied || !restore.link.source.matches(page) {
            return None;
        }
        restore.applied = true;
        detail.restoring_alias_focus = false;
        Some(restore.handle.clone())
    }

    pub(in crate::ui) fn remember_release_link(
        &mut self,
        id: &str,
        order: isize,
        destination: &Destination,
    ) {
        let Destination::Object(target) = destination else {
            return;
        };
        let Some(detail) = self
            .music
            .object
            .as_mut()
            .filter(|detail| detail.target.object.kind == ObjectKind::Album)
        else {
            return;
        };
        if let Some(active) = detail.data.as_ref() {
            detail.release.return_link = Some(ReturnLink {
                id: id.to_owned(),
                order,
                source: Source::of(active),
                destination: target.object.clone(),
            });
        }
    }

    pub(super) fn release_link_focus(
        &self,
        id: &str,
        destination: &Destination,
    ) -> Option<FocusHandle> {
        let Destination::Object(target) = destination else {
            return None;
        };
        let detail = self.music.object.as_ref()?;
        let restore = detail.release.restore_link.as_ref()?;
        let active = detail.data.as_ref()?;
        (restore.link.id == id
            && restore.link.destination == target.object
            && restore.link.source.matches(active))
        .then(|| restore.handle.clone())
    }

    pub(super) fn release_information(&self, detail: &Detail) -> Option<Div> {
        let sources = detail.release.pages(detail.data.as_ref());
        let metadata = sources
            .iter()
            .filter_map(|scoped| {
                let page = &scoped.page;
                let details = page.release_details.as_ref();
                let date = details
                    .and_then(|details| details.date.as_deref())
                    .map(crate::ui::labels::readable_date);
                let version = page
                    .version
                    .as_deref()
                    .filter(|value| !value.trim().is_empty());
                let facts = version
                    .into_iter()
                    .chain(date.as_deref())
                    .chain(details.and_then(|details| details.label.as_deref()))
                    .chain(
                        details
                            .into_iter()
                            .flat_map(|details| details.genres.iter().map(String::as_str)),
                    )
                    .filter(|value| !value.trim().is_empty())
                    .collect::<Vec<_>>();
                let provider = page.reference.provider;
                let caption = std::iter::once(provider.display_name())
                    .chain(facts.iter().copied())
                    .collect::<Vec<_>>()
                    .join(" · ");
                let id = format!("release-source-metadata-{}", provider.as_str());
                (sources.len() > 1 || !facts.is_empty()).then(|| {
                    div()
                        .id(id.clone())
                        .accessibility_id(id)
                        .role(Role::Label)
                        .aria_label(caption.clone())
                        .text_size(px(13.))
                        .text_color(secondary())
                        .child(caption)
                })
            })
            .collect::<Vec<_>>();
        (!metadata.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    heading("release-information", crate::tr!("catalog.about-release"))
                        .text_color(primary())
                        .text_size(px(22.)),
                )
                .children(metadata)
        })
    }
}
