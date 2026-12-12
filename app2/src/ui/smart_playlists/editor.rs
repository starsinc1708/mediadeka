use crate::{localization, tr, trf};

use gpui::{Context, Div, Entity, FocusHandle, Role, SharedString, Window, div, prelude::*, px};
use guise::{Button, Size, TextInput};

use crate::{
    providers::ProviderId,
    storage::{
        SmartHistory, SmartHistoryPeriod, SmartLike, SmartPlaylist, SmartPlaylistRules,
        SmartSource, valid_smart_release_year,
    },
    ui::{
        Escape, MainView,
        components::overlay::{Select, SelectChoice, SelectLabel},
        design_system::controls::ControlVariant,
        music::heading,
        theme::{secondary, surface_border},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edit {
    Create,
    Update(i64),
    Delete(i64),
    Freeze,
}

pub(super) struct Editor {
    pub(super) edit: Option<Edit>,
    pub(super) original: Option<SmartPlaylist>,
    name: Entity<TextInput>,
    artist: Entity<TextInput>,
    year: Entity<TextInput>,
    rules: SmartPlaylistRules,
    source: Select,
    history: Select,
    liked: Select,
    availability: Select,
    pub(super) create_focus: FocusHandle,
    edit_focus: FocusHandle,
    delete_focus: FocusHandle,
    freeze_focus: FocusHandle,
    cancel_focus: FocusHandle,
}

impl Editor {
    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        Self {
            edit: None,
            original: None,
            name: cx.new(|cx| {
                TextInput::new(cx)
                    .id("smart-playlist-name")
                    .accessible_name(tr!("smart-playlist.name"))
                    .placeholder(tr!("playlist.name"))
                    .tab_order(33)
            }),
            artist: cx.new(|cx| {
                TextInput::new(cx)
                    .id("smart-playlist-artist")
                    .accessible_name(tr!("smart-playlist.artist-name"))
                    .placeholder(tr!("smart-playlist.artist-placeholder"))
                    .tab_order(35)
            }),
            year: cx.new(|cx| {
                TextInput::new(cx)
                    .id("smart-playlist-year")
                    .accessible_name(tr!("smart-playlist.year"))
                    .placeholder(tr!("smart-playlist.year-placeholder"))
                    .tab_order(39)
            }),
            rules: SmartPlaylistRules::default(),
            source: Select::new(34, cx)
                .with_trigger_width(220.)
                .with_menu_width(320.),
            history: Select::new(36, cx)
                .with_trigger_width(220.)
                .with_menu_width(272.),
            liked: Select::new(37, cx).with_trigger_width(220.),
            availability: Select::new(38, cx).with_trigger_width(220.),
            create_focus: cx.focus_handle(),
            edit_focus: cx.focus_handle(),
            delete_focus: cx.focus_handle(),
            freeze_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
        }
    }

    pub(super) fn reset(&mut self) {
        self.edit = None;
        self.original = None;
        self.source.reset();
        self.history.reset();
        self.liked.reset();
        self.availability.reset();
    }

    pub(super) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.name.update(cx, |field, cx| {
            let placeholder = tr!("playlist.name");
            field.set_labels(placeholder, tr!("smart-playlist.name"), placeholder, cx);
        });
        self.artist.update(cx, |field, cx| {
            let placeholder = tr!("smart-playlist.artist-placeholder");
            field.set_labels(
                placeholder,
                tr!("smart-playlist.artist-name"),
                placeholder,
                cx,
            );
        });
        self.year.update(cx, |field, cx| {
            let placeholder = tr!("smart-playlist.year-placeholder");
            field.set_labels(placeholder, tr!("smart-playlist.year"), placeholder, cx);
        });
    }

    fn return_focus(&self, edit: Edit) -> &FocusHandle {
        match edit {
            Edit::Create => &self.create_focus,
            Edit::Update(_) => &self.edit_focus,
            Edit::Delete(_) => &self.delete_focus,
            Edit::Freeze => &self.freeze_focus,
        }
    }
}

#[derive(Clone, Copy)]
enum Rule {
    Source,
    History,
    Like,
    Availability,
}

impl Rule {
    fn title(self) -> &'static str {
        match self {
            Self::Source => tr!("smart-playlist.rule.source"),
            Self::History => tr!("smart-playlist.rule.history"),
            Self::Like => tr!("smart-playlist.rule.like"),
            Self::Availability => tr!("smart-playlist.rule.availability"),
        }
    }

    const fn ids(self) -> (&'static str, &'static str) {
        match self {
            Self::Source => ("smart-playlist-source", "smart-playlist-source-menu"),
            Self::History => ("smart-playlist-history", "smart-playlist-history-menu"),
            Self::Like => ("smart-playlist-like", "smart-playlist-like-menu"),
            Self::Availability => (
                "smart-playlist-availability",
                "smart-playlist-availability-menu",
            ),
        }
    }

    fn choice<T: Copy + PartialEq>(
        self,
        current: T,
        options: &[(T, &'static str)],
    ) -> (&'static str, Vec<SelectChoice>) {
        let (trigger, _) = self.ids();
        let mut selected = "";
        let choices = options
            .iter()
            .enumerate()
            .map(|(index, &(value, key))| {
                let label = localization::text(key);
                if current == value {
                    selected = label;
                }
                SelectChoice::new(format!("{trigger}-{index}"), label, current == value)
            })
            .collect();
        (selected, choices)
    }
}

const SOURCE: [(SmartSource, &str); 7] = [
    (SmartSource::Any, "smart-playlist.source.any"),
    (SmartSource::Local, "smart-playlist.source.local"),
    (
        SmartSource::Provider(ProviderId::Spotify),
        "smart-playlist.source.spotify",
    ),
    (
        SmartSource::Provider(ProviderId::YouTubeMusic),
        "smart-playlist.source.youtube",
    ),
    (
        SmartSource::Provider(ProviderId::YandexMusic),
        "smart-playlist.source.yandex",
    ),
    (
        SmartSource::Provider(ProviderId::SoundCloud),
        "smart-playlist.source.soundcloud",
    ),
    (
        SmartSource::Provider(ProviderId::Jellyfin),
        "smart-playlist.source.jellyfin",
    ),
];

const HISTORY: [(SmartHistory, &str); 7] = [
    (SmartHistory::Any, "smart-playlist.history.any"),
    (
        SmartHistory::PlayedWithin(SmartHistoryPeriod::Days7),
        "smart-playlist.history.played-7",
    ),
    (
        SmartHistory::PlayedWithin(SmartHistoryPeriod::Days30),
        "smart-playlist.history.played-30",
    ),
    (
        SmartHistory::PlayedWithin(SmartHistoryPeriod::Days90),
        "smart-playlist.history.played-90",
    ),
    (
        SmartHistory::NoRecordWithin(SmartHistoryPeriod::Days7),
        "smart-playlist.history.unplayed-7",
    ),
    (
        SmartHistory::NoRecordWithin(SmartHistoryPeriod::Days30),
        "smart-playlist.history.unplayed-30",
    ),
    (
        SmartHistory::NoRecordWithin(SmartHistoryPeriod::Days90),
        "smart-playlist.history.unplayed-90",
    ),
];

const LIKED: [(SmartLike, &str); 3] = [
    (SmartLike::Any, "smart-playlist.like.any"),
    (SmartLike::Liked, "smart-playlist.like.liked"),
    (SmartLike::NotLiked, "smart-playlist.like.unliked"),
];

const AVAILABILITY: [(bool, &str); 2] = [
    (false, "smart-playlist.availability.any"),
    (true, "smart-playlist.availability.offline"),
];

fn choice_label<T: PartialEq>(
    value: T,
    default: T,
    choices: &[(T, &'static str)],
) -> Option<&'static str> {
    choices
        .iter()
        .find(|(candidate, _)| *candidate == value && value != default)
        .map(|(_, key)| localization::text(key))
}

impl MainView {
    pub(super) fn start_smart_editor(
        &mut self,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.smart_playlist_saving() {
            return;
        }
        if edit == Edit::Freeze && self.smart_freeze_snapshot().is_none() {
            return;
        }
        let ui = &mut self.smart_playlists;
        ui.freeze_read = None;
        ui.freeze_draft = None;
        let editor = &mut ui.editor;
        editor.reset();
        editor.edit = Some(edit);
        editor.original = match edit {
            Edit::Update(id) | Edit::Delete(id) => ui
                .current
                .as_ref()
                .filter(|playlist| playlist.id == id)
                .cloned(),
            _ => None,
        };
        ui.issue = None;
        if matches!(edit, Edit::Delete(_)) {
            window.focus(&editor.cancel_focus, cx);
        } else {
            editor.rules = editor
                .original
                .as_ref()
                .map_or_else(SmartPlaylistRules::default, |playlist| {
                    playlist.rules.clone()
                });
            let name = if edit == Edit::Freeze {
                ui.current.as_ref()
            } else {
                editor.original.as_ref()
            }
            .map_or("", |playlist| playlist.name.as_str());
            editor.name.update(cx, |field, cx| {
                field.set_text(name, cx);
                field.focus(window, cx);
            });
            editor.artist.update(cx, |field, cx| {
                field.set_text(editor.rules.artist.as_deref().unwrap_or_default(), cx);
            });
            let year = editor
                .rules
                .release_year
                .map(|year| year.to_string())
                .unwrap_or_default();
            editor
                .year
                .update(cx, |field, cx| field.set_text(&year, cx));
        }
        if edit == Edit::Freeze {
            self.prepare_smart_freeze(cx);
        }
        cx.notify();
    }

    pub(super) fn close_smart_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = &mut self.smart_playlists.editor;
        if let Some(edit) = editor.edit {
            window.focus(editor.return_focus(edit), cx);
        }
        editor.reset();
        self.smart_playlists.freeze_read = None;
        self.smart_playlists.freeze_draft = None;
        self.smart_playlists.issue = None;
        cx.notify();
    }

    fn submit_smart_editor(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.smart_playlist_saving() {
            return;
        }
        let editor = &self.smart_playlists.editor;
        let Some(edit) = editor.edit else {
            return;
        };
        let name = editor.name.read(cx).text();
        if edit == Edit::Freeze {
            self.write_smart_freeze(name, window, cx);
            return;
        }
        let mut rules = editor.rules.clone();
        let artist = editor.artist.read(cx).text();
        rules.artist = (!artist.trim().is_empty()).then_some(artist);
        if matches!(edit, Edit::Create | Edit::Update(_)) {
            let year = editor.year.read(cx).text();
            let year = year.trim();
            rules.release_year = if year.is_empty() {
                None
            } else if let Some(year) = year
                .parse()
                .ok()
                .filter(|&year| valid_smart_release_year(year))
            {
                Some(year)
            } else {
                self.smart_playlists.issue = Some(tr!("smart-playlist.year-invalid").into());
                cx.notify();
                return;
            };
            if rules.release_year.is_some() && rules.source == SmartSource::Local {
                self.smart_playlists.issue =
                    Some(tr!("smart-playlist.year-local-unsupported").into());
                cx.notify();
                return;
            }
        }
        self.mutate_smart_playlist(edit, name, rules, window, cx);
    }

    pub(super) fn smart_detail_actions(&self, playlist: &SmartPlaylist, cx: &Context<Self>) -> Div {
        let id = playlist.id;
        let controls = self.glass_controls(cx);
        let editor = &self.smart_playlists.editor;
        let disabled = self.smart_playlist_saving();
        let year = playlist
            .rules
            .release_year
            .map(|year| trf!("smart-playlist.year-summary", year));
        let source = (playlist.rules.source != SmartSource::Any)
            .then(|| self.smart_source_label(&playlist.rules.source));
        let summary = source
            .as_deref()
            .into_iter()
            .chain(playlist.rules.artist.as_deref())
            .chain(choice_label(
                playlist.rules.history,
                SmartHistory::Any,
                &HISTORY,
            ))
            .chain(choice_label(playlist.rules.liked, SmartLike::Any, &LIKED))
            .chain(choice_label(
                playlist.rules.offline_only,
                false,
                &AVAILABILITY,
            ))
            .chain(year.as_deref())
            .collect::<Vec<_>>()
            .join(" · ");
        div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .when(!summary.is_empty(), |row| {
                row.child(
                    div()
                        .id("smart-playlist-rule-summary")
                        .min_w_0()
                        .truncate()
                        .tooltip(guise::tooltip(summary.clone()))
                        .text_size(px(13.))
                        .text_color(secondary())
                        .child(summary),
                )
            })
            .child(
                ControlVariant::TextAction
                    .text_button(
                        Button::new("smart-playlist-edit", tr!("smart-playlist.edit"))
                            .size(Size::Xs)
                            .tab_order(30)
                            .track_focus(&editor.edit_focus)
                            .disabled(disabled),
                        controls,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.start_smart_editor(Edit::Update(id), window, cx);
                    })),
            )
            .child(
                ControlVariant::TextAction
                    .text_button(
                        Button::new("smart-playlist-delete", tr!("smart-playlist.delete"))
                            .accessible_name(tr!("smart-playlist.delete-label"))
                            .size(Size::Xs)
                            .tab_order(31)
                            .track_focus(&editor.delete_focus)
                            .disabled(disabled),
                        controls,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.start_smart_editor(Edit::Delete(id), window, cx);
                    })),
            )
            .child(
                ControlVariant::TextAction
                    .text_button(
                        Button::new("smart-playlist-freeze", tr!("smart-playlist.freeze"))
                            .size(Size::Xs)
                            .tab_order(32)
                            .track_focus(&editor.freeze_focus)
                            .disabled(disabled || self.smart_freeze_snapshot().is_none()),
                        controls,
                    )
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.start_smart_editor(Edit::Freeze, window, cx);
                    })),
            )
    }

    pub(super) fn smart_editor(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let editor = &self.smart_playlists.editor;
        let edit = editor.edit?;
        let busy = self.smart_playlist_saving();
        let freezing = edit == Edit::Freeze;
        let can_freeze = self
            .smart_playlists
            .freeze_draft
            .as_ref()
            .is_some_and(|draft| !draft.files.is_empty())
            && !self.playlist.is_saving();
        let (title, action) = match edit {
            Edit::Create => (tr!("smart-playlist.new"), tr!("playlist.create-button")),
            Edit::Update(_) => (tr!("smart-playlist.rules"), tr!("smart-playlist.save")),
            Edit::Freeze => (
                tr!("smart-playlist.freeze-title"),
                tr!("smart-playlist.freeze-save"),
            ),
            Edit::Delete(_) => (
                tr!("smart-playlist.delete-question"),
                tr!("smart-playlist.delete"),
            ),
        };
        Some(
            div()
                .id("smart-playlist-editor")
                .role(Role::Group)
                .aria_label(title)
                .flex()
                .flex_col()
                .gap(px(9.))
                .py(px(8.))
                .border_t_1()
                .border_color(surface_border())
                .on_action(cx.listener(|view, _: &Escape, window, cx| {
                    if !view.smart_playlist_saving() {
                        view.close_smart_editor(window, cx);
                    }
                    cx.stop_propagation();
                }))
                .child(heading("smart-playlist-form-title", title).text_size(px(16.)))
                .when(freezing, |form| {
                    let draft = self.smart_playlists.freeze_draft.as_ref();
                    let number = |count: usize| localization::active().integer(count as u64);
                    form.child(field(
                        "smart-playlist-freeze-name-field",
                        tr!("playlist.column.title"),
                        editor.name.clone(),
                    ))
                    .child(super::status(
                        "smart-playlist-freeze-help",
                        tr!("smart-playlist.freeze-help"),
                    ))
                    .when(self.smart_playlists.freeze_read.is_some(), |form| {
                        form.child(super::status(
                            "smart-playlist-freeze-loading",
                            tr!("smart-playlist.freeze-loading"),
                        ))
                    })
                    .when_some(draft, |form, draft| {
                        form.child(super::status(
                            "smart-playlist-freeze-count",
                            if draft.files.is_empty() {
                                tr!("smart-playlist.freeze-empty").to_owned()
                            } else {
                                trf!(
                                    "smart-playlist.freeze-count",
                                    included = number(draft.files.len()),
                                    omitted = number(draft.omitted),
                                )
                            },
                        ))
                    })
                })
                .when(matches!(edit, Edit::Create | Edit::Update(_)), |form| {
                    form.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(10.))
                            .child(field(
                                "smart-playlist-name-field",
                                tr!("playlist.column.title"),
                                editor.name.clone(),
                            ))
                            .child(self.smart_rule_selector(Rule::Source, busy, window, cx))
                            .child(field(
                                "smart-playlist-artist-field",
                                tr!("playlist.column.artist"),
                                editor.artist.clone(),
                            ))
                            .child(self.smart_rule_selector(Rule::History, busy, window, cx))
                            .child(self.smart_rule_selector(Rule::Like, busy, window, cx))
                            .child(self.smart_rule_selector(Rule::Availability, busy, window, cx))
                            .child(field(
                                "smart-playlist-year-field",
                                tr!("smart-playlist.year"),
                                editor.year.clone(),
                            )),
                    )
                    .child(super::status(
                        "smart-playlist-year-help",
                        tr!("smart-playlist.year-help"),
                    ))
                    .when(editor.rules.source.provider().is_some(), |form| {
                        form.child(super::status(
                            "smart-playlist-source-help",
                            if matches!(editor.rules.source, SmartSource::Account { .. }) {
                                tr!("smart-playlist.source-binding-help")
                            } else {
                                tr!("smart-playlist.source-account-help")
                            },
                        ))
                    })
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            ControlVariant::DialogAction
                                .dialog_button(
                                    Button::new(
                                        "smart-playlist-submit",
                                        if busy {
                                            tr!("playlist.saving-short")
                                        } else {
                                            action
                                        },
                                    )
                                    .size(Size::Sm)
                                    .tab_order(40)
                                    .disabled(busy || freezing && !can_freeze),
                                    self.glass_controls(cx),
                                )
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.submit_smart_editor(window, cx)
                                })),
                        )
                        .child(
                            ControlVariant::TextAction
                                .text_button(
                                    Button::new("smart-playlist-cancel", tr!("playlist.cancel"))
                                        .size(Size::Sm)
                                        .tab_order(41)
                                        .track_focus(&editor.cancel_focus)
                                        .disabled(busy),
                                    self.glass_controls(cx),
                                )
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.close_smart_editor(window, cx)
                                })),
                        ),
                ),
        )
    }

    fn smart_source_label(&self, source: &SmartSource) -> String {
        let accounts = self
            .state
            .home_view()
            .map_or(&[][..], |(home, _)| home.accounts.as_slice());
        match source {
            SmartSource::Account {
                provider,
                profile_id,
            } => {
                let profile = accounts
                    .iter()
                    .find(|account| {
                        account.provider == *provider && account.profile.id == *profile_id
                    })
                    .map(|account| account.profile.name.as_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or(profile_id);
                trf!(
                    "smart-playlist.source-binding-choice",
                    service = provider.display_name(),
                    profile = profile
                )
            }
            _ => {
                let service = SOURCE
                    .iter()
                    .find(|(value, _)| value == source)
                    .map_or("", |(_, key)| localization::text(key));
                if let Some(profile) = source.provider().and_then(|provider| {
                    accounts
                        .iter()
                        .find(|account| account.provider == provider)
                        .map(|account| account.profile.name.as_str())
                        .filter(|name| !name.is_empty())
                }) {
                    trf!(
                        "smart-playlist.source-selected-profile",
                        service = service,
                        profile = profile
                    )
                } else {
                    service.to_owned()
                }
            }
        }
    }

    fn smart_source_options(&self) -> Vec<SmartSource> {
        let editor = &self.smart_playlists.editor;
        let mut options =
            if editor.original.as_ref().is_some_and(|playlist| {
                matches!(playlist.rules.source, SmartSource::Account { .. })
            }) {
                Vec::new()
            } else {
                SOURCE.iter().map(|(source, _)| source.clone()).collect()
            };
        if let Some((home, _)) = self.state.home_view() {
            options.extend(home.accounts.iter().map(|account| SmartSource::Account {
                provider: account.provider,
                profile_id: account.profile.id.clone(),
            }));
        }
        if !options.contains(&editor.rules.source) {
            options.push(editor.rules.source.clone());
        }
        options
    }

    fn smart_rule_selector(
        &self,
        rule: Rule,
        busy: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let editor = &self.smart_playlists.editor;
        let options = if matches!(rule, Rule::Source) {
            self.smart_source_options()
        } else {
            Vec::new()
        };
        let (value, choices, select, state): (SharedString, _, _, fn(&mut Self) -> &mut Select) =
            match rule {
                Rule::Source => {
                    let choices = options
                        .iter()
                        .enumerate()
                        .map(|(index, source)| {
                            SelectChoice::new(
                                format!("smart-playlist-source-{index}"),
                                self.smart_source_label(source),
                                *source == editor.rules.source,
                            )
                        })
                        .collect();
                    (
                        self.smart_source_label(&editor.rules.source).into(),
                        choices,
                        &editor.source,
                        |view| &mut view.smart_playlists.editor.source,
                    )
                }
                Rule::History => {
                    let (value, choices) = rule.choice(editor.rules.history, &HISTORY);
                    (value.into(), choices, &editor.history, |view| {
                        &mut view.smart_playlists.editor.history
                    })
                }
                Rule::Like => {
                    let (value, choices) = rule.choice(editor.rules.liked, &LIKED);
                    (value.into(), choices, &editor.liked, |view| {
                        &mut view.smart_playlists.editor.liked
                    })
                }
                Rule::Availability => {
                    let (value, choices) = rule.choice(editor.rules.offline_only, &AVAILABILITY);
                    (value.into(), choices, &editor.availability, |view| {
                        &mut view.smart_playlists.editor.availability
                    })
                }
            };
        let (trigger, menu) = rule.ids();
        field(
            format!("{trigger}-field"),
            rule.title(),
            select.view(
                SelectLabel {
                    trigger,
                    menu,
                    label: rule.title(),
                    value,
                    display: None,
                    enabled: !busy,
                },
                choices,
                state,
                move |view, index, _, cx| {
                    let rules = &mut view.smart_playlists.editor.rules;
                    match rule {
                        Rule::Source => {
                            if let Some(source) = options.get(index) {
                                rules.source = source.clone();
                            }
                        }
                        Rule::History => rules.history = HISTORY[index].0,
                        Rule::Like => rules.liked = LIKED[index].0,
                        Rule::Availability => rules.offline_only = AVAILABILITY[index].0,
                    }
                    cx.notify();
                },
                self.glass_controls(cx),
                !self.reduced_motion,
                window,
                cx,
            ),
        )
    }
}

fn field(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    control: impl gpui::IntoElement,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(4.))
        .w(px(220.))
        .max_w_full()
        .child(
            div()
                .text_size(px(12.))
                .text_color(secondary())
                .child(label),
        )
        .child(control)
}
