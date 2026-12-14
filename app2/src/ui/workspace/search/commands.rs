use std::hash::{DefaultHasher, Hash, Hasher};

use gpui::{App, Context, Window};
use guise::IconName;

use crate::{
    model::{SearchQuery, index_text},
    music::library::{EntryKey, Scope, SearchSources},
    storage::PinId,
    ui::{
        MainView,
        playlist::navigation::{self, Destination},
        workspace::{
            Page, Route,
            pins::{self, PinRequest},
        },
    },
};

#[derive(Clone, Eq, Hash, PartialEq)]
pub(super) enum Choice {
    Entry(crate::music::ObjectKind, EntryKey),
    Recent(String),
    FullSearch(String),
    Queue,
    ClearUpcoming(u64),
    Link(usize, usize, String, IconName),
    Pin(PinId, bool),
    OpenPin(PinId),
    Space,
    Output,
    Settings,
    Equalizer,
    MiniPlayer,
}

impl Choice {
    pub(super) fn element_key(&self) -> usize {
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish() as usize
    }

    pub(super) fn icon(&self) -> IconName {
        match self {
            Self::Entry(crate::music::ObjectKind::Track, _) => IconName::AudioLines,
            Self::Entry(crate::music::ObjectKind::Album, _) => IconName::Disc3,
            Self::Entry(crate::music::ObjectKind::Artist, _) => IconName::UserRound,
            Self::Entry(_, _) | Self::Queue => IconName::ListMusic,
            Self::Recent(_) => IconName::History,
            Self::FullSearch(_) => IconName::Search,
            Self::ClearUpcoming(_) => IconName::ListX,
            Self::Link(_, _, _, glyph) => *glyph,
            Self::Pin(_, true) => IconName::PinOff,
            Self::Pin(_, false) | Self::OpenPin(_) => IconName::Pin,
            Self::Space => IconName::Layers,
            Self::Output => IconName::MonitorSpeaker,
            Self::Settings => IconName::Settings,
            Self::Equalizer => IconName::SlidersHorizontal,
            Self::MiniPlayer => IconName::AppWindow,
        }
    }

    pub(super) fn shortcut(&self) -> Option<&'static str> {
        match self {
            Self::Space => Some("Ctrl+Shift+S"),
            Self::FullSearch(_) => Some("Ctrl+Enter"),
            _ => None,
        }
    }
}

pub(super) enum Run {
    Entry(std::sync::Arc<crate::music::library::Entry>),
    Recent(String),
    FullSearch(String),
    Queue,
    ClearUpcoming(u64),
    Link(Destination),
    Pin(PinRequest),
    OpenPin(PinId),
    Space,
    Output,
    Settings,
    Equalizer,
    MiniPlayer,
}

pub(super) struct Row {
    pub key: Choice,
    pub group: &'static str,
    pub title: String,
    pub detail: String,
    pub run: Run,
}

impl MainView {
    fn palette_pin(&self) -> Option<PinRequest> {
        match self.workspace.routes.current() {
            Route::Playlist(target) => Some(pins::pin_of_target(target)),
            Route::Station(target) => pins::pin_of_object(target),
            route => route.music_target().and_then(pins::pin_of_object),
        }
    }

    pub(super) fn palette_commands(
        &self,
        input: &str,
        sources: &SearchSources,
        cx: &App,
    ) -> Vec<Row> {
        let input = input.trim();
        let query = SearchQuery::parse(input);
        if (!input.is_empty() && query.is_none())
            || self.disconnecting()
            || self.is_settings_login()
            || self.soloist.is_open()
            || self.state.home_view().is_none()
        {
            return Vec::new();
        }
        let mut rows = Vec::new();
        let mut push = |key: Choice, run: Run, title: &str, detail: &str, aliases: &str| {
            if query.as_ref().is_none_or(|query| {
                query.matches_index(&index_text(&format!("{title} {detail} {aliases}")))
            }) {
                rows.push(Row {
                    key,
                    run,
                    title: title.into(),
                    detail: detail.into(),
                    group: crate::tr!("search.palette-actions"),
                });
            }
        };
        let player = self.player.read(cx);
        if !self.workspace.routes.video_section() {
            push(
                Choice::Queue,
                Run::Queue,
                crate::tr!("player.playback-queue"),
                "",
                "queue очередь",
            );
            if !player.in_shared_room() && player.has_queued_next() {
                let revision = player.queue_revision();
                push(
                    Choice::ClearUpcoming(revision),
                    Run::ClearUpcoming(revision),
                    crate::tr!("queue.clear-upcoming"),
                    crate::tr!("player.playback-queue"),
                    "queue очередь",
                );
            }
            if let Some((id, entry)) = player
                .current_index()
                .and_then(|index| player.queued(index))
            {
                for (index, link) in
                    navigation::track_links(&entry.playlist, &entry.track).enumerate()
                {
                    let key = Choice::Link(id, index, link.label.clone(), link.glyph);
                    push(
                        key,
                        Run::Link(link.destination),
                        &link.label,
                        &entry.track.title,
                        "current track текущий трек",
                    );
                }
            }
            push(
                Choice::Space,
                Run::Space,
                crate::tr!("search.palette-space"),
                "",
                "MusicScope scope пространство",
            );
            if let Some(pin) = self.palette_pin()
                && self.pin_status(&pin.id).is_none()
                && sources.contains(&pin_scope(&pin.id))
            {
                let pinned = self.is_pinned(&pin.id);
                push(
                    Choice::Pin(pin.id.clone(), pinned),
                    Run::Pin(pin),
                    if pinned {
                        crate::tr!("action.unpin")
                    } else {
                        crate::tr!("action.pin")
                    },
                    crate::tr!("navigation.pinned"),
                    "pins закрепления",
                );
            }
            if !player.in_shared_room() {
                push(
                    Choice::Output,
                    Run::Output,
                    crate::tr!("player.output-device"),
                    "",
                    "output device audio вывод звук",
                );
            }
        }
        push(
            Choice::Settings,
            Run::Settings,
            crate::tr!("settings.title"),
            "",
            "settings настройки",
        );
        if self.equalizer_palette_focus().is_some() {
            push(
                Choice::Equalizer,
                Run::Equalizer,
                crate::tr!("settings.eq-title"),
                "",
                "EQ equalizer эквалайзер",
            );
        }
        if self.shutdown_window.is_none() && !self.waiting_for_workspace_frame() {
            push(
                Choice::MiniPlayer,
                Run::MiniPlayer,
                crate::tr!("window.open-mini"),
                "",
                "mini player мини плеер",
            );
        }
        let mut added = 0;
        if !self.workspace.routes.video_section() {
            for pin in self.pins.items() {
                if !sources.contains(&pin_scope(&pin.id)) {
                    continue;
                }
                let detail = format!(
                    "{} · {}",
                    crate::tr!("navigation.pinned"),
                    pins::kind_label(pin.id.kind)
                );
                if query.as_ref().is_some_and(|q| {
                    !q.matches_index(&index_text(&format!("{} {detail} pins", pin.title)))
                }) {
                    continue;
                }
                rows.push(Row {
                    key: Choice::OpenPin(pin.id.clone()),
                    run: Run::OpenPin(pin.id.clone()),
                    group: crate::tr!("navigation.pinned"),
                    title: pin.title.clone(),
                    detail,
                });
                added += 1;
                if added == 8 {
                    break;
                }
            }
        }
        rows
    }

    pub(super) fn run_palette_command(
        &mut self,
        run: Run,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match run {
            Run::Entry(entry) => self.open_saved_search_entry(&entry, window, cx),
            Run::Recent(query) | Run::FullSearch(query) => {
                self.choose_search_suggestion(&query, window, cx)
            }
            Run::Queue => self.toggle_queue_panel_from_home(window, cx),
            Run::ClearUpcoming(revision) => {
                self.player
                    .update(cx, |bar, cx| bar.clear_upcoming(revision, cx));
            }
            Run::Link(target) => self.follow_playlist_link(target, window, cx),
            Run::Pin(pin) => self.toggle_pin(pin, cx),
            Run::OpenPin(id) => self.open_pinned(id, window, cx),
            Run::Space => self.open_space_switcher(window, cx),
            Run::Output => self
                .player
                .update(cx, |bar, cx| bar.open_palette_devices(window, cx)),
            Run::Settings => self.show_music_page(Page::Settings, window, cx),
            Run::Equalizer => {
                if let Some(focus) = self.equalizer_palette_focus() {
                    self.open_settings_section(crate::ui::settings::Section::Playback, window, cx);
                    if self.workspace.on_settings() {
                        self.request_workspace_focus(focus);
                    }
                }
            }
            Run::MiniPlayer => self.show_mini_player(window, cx),
        }
    }
}

fn pin_scope(pin: &PinId) -> Scope {
    pin.provider
        .map_or(Scope::Local, |provider| Scope::Provider {
            provider,
            profile: pin.profile.clone(),
        })
}
