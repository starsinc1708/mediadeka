use std::time::Duration;

use guise::IconName;

use crate::ui::{
    fluid_glass::tokens as fluid,
    theme::playlist::metrics::{CONTROL, CONTROL_SMALL, GAP_SMALL},
};

use super::super::{LibraryTab, Page};

#[derive(Clone, Copy)]
pub(super) struct Destination {
    pub(super) page: Page,
    pub(super) id: &'static str,
    pub(super) label_key: &'static str,
    pub(super) glyph: IconName,
}

impl Destination {
    const fn new(page: Page, id: &'static str, label_key: &'static str, glyph: IconName) -> Self {
        Self {
            page,
            id,
            label_key,
            glyph,
        }
    }

    const fn library(tab: LibraryTab, id: &'static str, glyph: IconName) -> Self {
        Self::new(tab.page(), id, tab.label_key(), glyph)
    }
}

pub(super) const PRIMARY: [Destination; 3] = [
    Destination::new(Page::Home, "home-page", "navigation.home", IconName::House),
    Destination::new(
        Page::Search,
        "home-search-page",
        "navigation.search",
        IconName::Search,
    ),
    Destination::new(
        Page::History,
        "home-history",
        "navigation.history",
        IconName::History,
    ),
];
const PLAYLISTS: Destination =
    Destination::library(LibraryTab::Playlists, "home-playlists", IconName::ListMusic);
pub(super) const SETTINGS: Destination = Destination::new(
    Page::Settings,
    "home-settings",
    "navigation.settings",
    IconName::Settings,
);
pub(super) const VIDEO: Destination = Destination::new(
    Page::Video,
    "video-library",
    "navigation.video",
    IconName::Video,
);
const TRACKS_COMPACT: Destination = Destination::new(
    Page::Tracks,
    "studio-library",
    "navigation.library",
    IconName::Library,
);
const COMPACT_LIBRARY: [Destination; 2] = [TRACKS_COMPACT, PLAYLISTS];
const FULL_LIBRARY: [Destination; 4] = [
    Destination::library(LibraryTab::Tracks, "studio-library", IconName::Music2),
    Destination::library(LibraryTab::Albums, "studio-library-albums", IconName::Disc3),
    Destination::library(
        LibraryTab::Artists,
        "studio-library-artists",
        IconName::Users,
    ),
    PLAYLISTS,
];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::ui::workspace) enum SidebarLayout {
    Dense,
    Short,
    Full,
}

impl SidebarLayout {
    pub(super) fn library(self) -> &'static [Destination] {
        match self {
            Self::Dense | Self::Short => &COMPACT_LIBRARY,
            Self::Full => &FULL_LIBRARY,
        }
    }

    pub(super) fn current(self, page: Page) -> Page {
        match page {
            Page::Albums | Page::Artists if self != Self::Full => Page::Tracks,
            Page::Playlist | Page::SmartPlaylist => Page::Playlists,
            page => page,
        }
    }

    pub(super) fn titlebar_height(self) -> f32 {
        fluid::TITLEBAR
    }

    pub(super) fn row(self) -> f32 {
        match self {
            Self::Full => fluid::NAV_ROW,
            Self::Dense => fluid::NAV_DENSE_ROW,
            Self::Short => CONTROL,
        }
    }

    pub(super) fn gap(self) -> f32 {
        match self {
            Self::Full => fluid::NAV_GAP,
            Self::Dense => fluid::NAV_DENSE_GAP,
            Self::Short => GAP_SMALL,
        }
    }

    pub(super) fn separator_height(self) -> f32 {
        match self {
            Self::Dense | Self::Short => fluid::NAV_SHORT_SEPARATOR,
            Self::Full => CONTROL_SMALL,
        }
    }

    pub(super) fn selection_offset(self, page: Page) -> Option<f32> {
        let page = self.current(page);
        let stride = self.row() + self.gap();
        if page == Page::Video {
            let after = (PRIMARY.len() + self.library().len()) as f32 * stride;
            return Some(match self {
                Self::Full => after + 2. * self.separator_height() + 2. * self.gap(),
                Self::Dense | Self::Short => after + self.separator_height() + self.gap(),
            });
        }
        if let Some(index) = PRIMARY.iter().position(|link| link.page == page) {
            return Some(index as f32 * stride);
        }
        let index = self.library().iter().position(|link| link.page == page)?;
        Some((PRIMARY.len() + index) as f32 * stride + self.separator_height() + self.gap())
    }

    pub(super) fn duration(self) -> Duration {
        fluid::NAV_DURATION
    }
}
