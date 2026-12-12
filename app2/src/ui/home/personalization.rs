use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

use gpui::{Context, Div, Role, Stateful, Toggled, div, prelude::*, px};
use guise::{Size, Switch};
use serde::{Deserialize, Serialize};

use crate::{
    tr,
    ui::{
        MainView,
        components::{
            Activate, button,
            content_state::{NoticeTone, inline_notice},
        },
        design_system::controls::{ControlState, ControlVariant, switch_color},
        fluid_glass::tokens::{size, space, text},
        theme::secondary,
        workspace::Page,
    },
};

use super::{HomeMode, Layout};

pub(super) const TOGGLE_ORDER: isize = 23;
const FILE: &str = "home-personalization.json";
const VERSION: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Load,
    Save(bool),
}

#[derive(Default)]
pub(super) struct Personalization {
    stored: Option<bool>,
    requested_off: bool,
    pending: Option<Pending>,
    failed: Option<Pending>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    version: u8,
    enabled: bool,
}

impl Personalization {
    pub(super) fn is_saving(&self) -> bool {
        matches!(self.pending, Some(Pending::Save(_)))
    }

    fn enabled(&self) -> bool {
        self.stored == Some(true) && !self.requested_off
    }
}

impl MainView {
    #[cfg(feature = "capture")]
    pub fn enable_home_personalization_for_capture(&mut self) {
        self.home.personalization = Personalization {
            stored: Some(true),
            ..Default::default()
        };
    }

    pub(in crate::ui) fn home_personalization_enabled(&self) -> bool {
        self.home.personalization.enabled()
    }

    pub(in crate::ui) fn home_personalization_known_off(&self) -> bool {
        self.home.personalization.stored == Some(false)
    }

    pub(super) fn load_home_personalization(&mut self, cx: &mut Context<Self>) {
        let state = &self.home.personalization;
        if state.stored.is_none() && state.pending.is_none() && state.failed.is_none() {
            self.run_home_personalization(Pending::Load, cx);
        }
    }

    fn run_home_personalization(&mut self, work: Pending, cx: &mut Context<Self>) {
        let state = &mut self.home.personalization;
        if state.pending.is_some() {
            return;
        }
        state.pending = Some(work);
        state.failed = None;
        if work == Pending::Save(false) {
            state.requested_off = true;
            self.stop_home_recommendation_work(cx);
            self.suspend_home_personal_sources();
            self.sync_home_daily_mix(cx);
        }
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::disk()
                .spawn(move || {
                    let profile = crate::profile::directory()
                        .ok_or_else(|| io::Error::other("no profile directory"))?;
                    match work {
                        Pending::Load => load(&profile),
                        Pending::Save(enabled) => save(&profile, enabled).map(|()| enabled),
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let state = &mut view.home.personalization;
                state.pending = None;
                match result {
                    Ok(value) => {
                        state.stored = Some(value);
                        state.requested_off = false;
                    }
                    Err(_) => state.failed = Some(work),
                }
                if view.home_personalization_enabled() {
                    view.sync_home_sources(cx);
                } else {
                    view.sync_home_daily_mix(cx);
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn change_home_personalization(&mut self, cx: &mut Context<Self>) {
        if self.music_page() != Page::Home
            || !self
                .state
                .home_view()
                .is_some_and(|(home, _)| self.home_mode(home) == HomeMode::ForYou)
        {
            return;
        }
        let state = &self.home.personalization;
        let work = state.failed.unwrap_or(Pending::Save(!state.enabled()));
        self.run_home_personalization(work, cx);
    }

    pub(super) fn compact_personalization(&self) -> bool {
        let state = &self.home.personalization;
        state.enabled() && state.pending.is_none() && state.failed.is_none()
    }

    pub(super) fn home_personalization_panel(
        &self,
        layout: Layout,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let state = &self.home.personalization;
        let ready = state.pending.is_none();
        let enabled = state.enabled();
        let label = tr!("home.personalization");
        let focus = self
            .home
            .personalization_focus
            .clone()
            .tab_stop(ready && state.failed.is_none());
        let control = button("home-personalization-toggle", label, TOGGLE_ORDER)
            .track_focus(&focus)
            .role(Role::Switch)
            .aria_description(tr!("home.personalization-description"))
            .aria_toggled(Toggled::from(enabled))
            .min_h(px(size::SM))
            .gap(px(space::SM))
            .text_size(px(text::METADATA))
            .tooltip(guise::tooltip(tr!("home.personalization-description")))
            .child(div().min_w_0().child(label))
            .child(
                Switch::new("home-personalization-indicator")
                    .size(Size::Sm)
                    .color(switch_color(layout.glass))
                    .checked(enabled)
                    .disabled(!ready || state.failed.is_some()),
            )
            .when(ready && state.failed.is_none(), |control| {
                control
                    .on_activate(cx.listener(|view, _, _, cx| view.change_home_personalization(cx)))
            })
            .when(!ready || state.failed.is_some(), |control| {
                control
                    .cursor_default()
                    .a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
            });
        let message = if matches!(state.pending, Some(Pending::Load))
            || state.stored.is_none() && state.failed.is_none()
        {
            Some((tr!("home.personalization-loading"), NoticeTone::Neutral))
        } else if state.pending.is_some() {
            Some((tr!("home.personalization-saving"), NoticeTone::Neutral))
        } else if let Some(failed) = state.failed {
            Some((
                match failed {
                    Pending::Load => tr!("home.personalization-load-error"),
                    Pending::Save(false) => tr!("home.personalization-disable-error"),
                    Pending::Save(true) => tr!("home.personalization-enable-error"),
                },
                NoticeTone::Warning,
            ))
        } else if !enabled {
            Some((tr!("home.personalization-off"), NoticeTone::Neutral))
        } else {
            None
        };
        let retry = state.failed.is_some().then(|| {
            ControlVariant::TextAction
                .paint(
                    button(
                        "home-personalization-retry",
                        tr!("home.personalization-retry"),
                        24,
                    )
                    .h(px(size::SM))
                    .child(tr!("action.retry")),
                    layout.glass,
                    ControlState::default(),
                )
                .on_activate(cx.listener(|view, _, _, cx| view.change_home_personalization(cx)))
        });
        div()
            .id("home-personalization")
            .accessibility_id("home-personalization")
            .role(Role::Group)
            .aria_label(label)
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::XS))
            .child(ControlVariant::TextAction.paint(
                control,
                layout.glass,
                ControlState {
                    disabled: !ready || state.failed.is_some(),
                    ..Default::default()
                },
            ))
            .when(!self.compact_personalization(), |panel| {
                panel.child(
                    div()
                        .text_size(px(text::CAPTION))
                        .text_color(secondary())
                        .child(tr!("home.personalization-description")),
                )
            })
            .children(message.map(|(message, tone)| {
                inline_notice("home-personalization-status", message, tone, cx)
            }))
            .children(retry)
    }
}

fn load(profile: &Path) -> io::Result<bool> {
    let file = match File::open(profile.join(FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(1025).read_to_end(&mut bytes)?;
    if bytes.len() > 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "home preference too large",
        ));
    }
    let record: Record = serde_json::from_slice(&bytes)?;
    if record.version != VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported home preference version",
        ));
    }
    Ok(record.enabled)
}

fn save(profile: &Path, enabled: bool) -> io::Result<()> {
    fs::create_dir_all(profile)?;
    let mut file = tempfile::NamedTempFile::new_in(profile)?;
    serde_json::to_writer(
        &mut file,
        &Record {
            version: VERSION,
            enabled,
        },
    )?;
    file.flush()?;
    file.as_file().sync_all()?;
    file.persist(profile.join(FILE))
        .map_err(|error| error.error)?;
    Ok(())
}
