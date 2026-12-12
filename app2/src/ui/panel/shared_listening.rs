use crate::{localization, tr, trf};

use std::net::Ipv4Addr;

use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, Role, ScrollHandle, Stateful,
    Subscription, Toggled, Window, div, point, prelude::*, px, rgb,
};
use guise::{Icon, IconName, TextInput, TextInputEvent};

use crate::{
    providers::ProviderId,
    ui::{
        Escape, MainView,
        components::{
            Activate, button,
            content_state::empty_state,
            overlay::{Select, SelectChoice, SelectLabel},
            scroll_viewport::{Density, FluidScrollViewport},
            scrollbar::ScrollSurface,
        },
        design_system::{
            controls::{ControlState, ControlVariant},
            materials::Material,
        },
        fluid_glass::tokens::{self, size, space, text},
        shared_room::{RoomAction, RoomPanelState, RoomQueue, RoomStatus},
        theme::secondary,
    },
};

const CODE_CAPACITY: usize = 2048;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Host,
    Join,
}

pub(super) struct RoomPanel {
    pub(super) open: bool,
    mode: Mode,
    profile: Option<String>,
    address: Option<Ipv4Addr>,
    profile_menu: Select,
    address_menu: Select,
    invite: Entity<TextInput>,
    _invite_subscription: Subscription,
    entry: FocusHandle,
    back: FocusHandle,
    scroll: ScrollHandle,
    queue_scroll: ScrollHandle,
}

impl RoomPanel {
    pub(super) fn new(window: &Window, cx: &mut Context<MainView>) -> Self {
        let invite = cx.new(|cx| {
            TextInput::new(cx)
                .id("shared-listening-invite")
                .label(tr!("shared-room.invite"))
                .placeholder(tr!("shared-room.invite-placeholder"))
                .accessible_name(tr!("shared-room.invite-code"))
                .tab_order(606)
                .max_length(CODE_CAPACITY)
                .password(true)
        });
        let subscription =
            cx.subscribe_in(&invite, window, |view, _, event, window, cx| match event {
                TextInputEvent::Submit(_) => {
                    view.submit_shared_room(Mode::Join, window, cx);
                }
                TextInputEvent::Change(_) => cx.notify(),
            });
        Self {
            open: false,
            mode: Mode::Host,
            profile: None,
            address: None,
            profile_menu: Select::new(604, cx),
            address_menu: Select::new(606, cx),
            invite,
            _invite_subscription: subscription,
            entry: cx.focus_handle().tab_index(607).tab_stop(true),
            back: cx.focus_handle().tab_index(601).tab_stop(true),
            scroll: ScrollHandle::new(),
            queue_scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn dismiss(&mut self, cx: &mut Context<MainView>) {
        self.open = false;
        self.profile_menu.reset();
        self.address_menu.reset();
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.invite.update(cx, |input, cx| input.set_text("", cx));
    }
}

impl MainView {
    pub(in crate::ui) fn refresh_shared_room_language(&self, cx: &mut Context<Self>) {
        self.panel.room.invite.update(cx, |input, cx| {
            let placeholder = tr!("shared-room.invite-placeholder");
            input.set_label(tr!("shared-room.invite"), cx);
            input.set_labels(placeholder, tr!("shared-room.invite-code"), placeholder, cx);
        });
    }

    pub(super) fn shared_room_entry(
        &self,
        status: RoomStatus,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let controls = self.glass_controls(cx);
        let title = tr!("shared-room.panel");
        let description = match status {
            RoomStatus::Idle => None,
            RoomStatus::Starting => Some(tr!("shared-room.creating-label")),
            RoomStatus::Joining => Some(tr!("shared-room.joining-label")),
            RoomStatus::Host => Some(tr!("shared-room.you-own")),
            RoomStatus::Guest => Some(tr!("shared-room.you-joined")),
        };
        ControlVariant::SecondaryButton
            .paint(
                button("shared-listening-open", title, 607)
                    .track_focus(&self.panel.room.entry)
                    .h(px(size::SM))
                    .text_size(px(text::METADATA))
                    .justify_center()
                    .w_full()
                    .gap(px(space::SM))
                    .px(px(space::SM))
                    .child(Icon::new(IconName::Users).pixel_size(px(16.)))
                    .child(div().min_w_0().truncate().child(title)),
                controls,
                ControlState {
                    active: description.is_some(),
                    ..ControlState::default()
                },
            )
            .when_some(description, |button, description| {
                button.aria_description(description)
            })
            .on_activate(cx.listener(|view, _, window, cx| {
                view.panel.room.open = true;
                window.focus(&view.panel.room.back, cx);
                if view.shared_room_panel_state().status == RoomStatus::Idle
                    && view.panel.room.mode == Mode::Host
                {
                    view.dispatch_shared_room_action(RoomAction::RefreshAddresses, window, cx);
                }
                cx.notify();
            }))
    }

    fn close_shared_room_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.room.dismiss(cx);
        window.focus(&self.panel.room.entry, cx);
        cx.notify();
    }

    pub(super) fn shared_room_section(
        &self,
        state: RoomPanelState,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let controls = self.glass_controls(cx);
        let title = tr!("shared-room.panel");
        let back = ControlVariant::TextAction
            .paint(
                button(
                    "shared-listening-back",
                    tr!("shared-room.back-to-queue"),
                    601,
                )
                .track_focus(&self.panel.room.back)
                .h(px(size::SM))
                .flex_none()
                .gap(px(space::XS))
                .px(px(space::XS))
                .child(Icon::new(IconName::ArrowLeft).pixel_size(px(16.)))
                .child(tr!("shared-room.back-to-queue")),
                controls,
                ControlState::default(),
            )
            .on_activate(
                cx.listener(|view, _, window, cx| view.close_shared_room_panel(window, cx)),
            );
        let contents = match state.status {
            RoomStatus::Idle => self.shared_room_form(&state, controls, window, cx),
            RoomStatus::Starting => room_status_and_action(
                tr!("shared-room.creating"),
                "shared-listening-cancel",
                tr!("action.cancel"),
                || RoomAction::Cancel,
                controls,
                cx,
            ),
            RoomStatus::Joining => room_status_and_action(
                tr!("shared-room.joining"),
                "shared-listening-cancel",
                tr!("action.cancel"),
                || RoomAction::Cancel,
                controls,
                cx,
            ),
            RoomStatus::Host => room_host(&state, controls, cx),
            RoomStatus::Guest => room_status_and_action(
                tr!("shared-room.you-joined"),
                "shared-listening-leave",
                tr!("shared-room.leave"),
                || RoomAction::Leave,
                controls,
                cx,
            ),
        };
        let body = div()
            .id("shared-listening-panel")
            .accessibility_id("shared-listening-panel")
            .role(Role::Group)
            .aria_label(title)
            .on_action(cx.listener(|view, _: &Escape, window, cx| {
                view.close_shared_room_panel(window, cx);
                cx.stop_propagation();
            }))
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.panel.room.scroll)
            .gap(px(space::MD))
            .px(px(space::MD))
            .pb(px(space::MD))
            .child(back)
            .child(
                div()
                    .id("shared-listening-heading")
                    .accessibility_id("shared-listening-heading")
                    .role(Role::Heading)
                    .aria_label(title)
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .children(state.error.map(room_error))
            .child(contents.flex_none());
        FluidScrollViewport::new(
            body,
            ScrollSurface::Area(self.panel.room.scroll.clone()),
            true,
            Density::Panel,
        )
        .into_any_element()
    }

    pub(super) fn shared_room_queue_section(
        &self,
        queue: RoomQueue,
        entry: Stateful<Div>,
        error: Option<String>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let controls = self.glass_controls(cx);
        let scroll = &self.panel.room.queue_scroll;
        let clear = queue.owner && queue.rows.iter().any(|row| row.removable);
        let pane = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(px(space::SM))
            .px(px(space::MD))
            .pb(px(space::SM))
            .child(entry.flex_none())
            .children(error.map(room_error))
            .when(clear, |pane| {
                pane.child(
                    action(
                        "shared-listening-queue-clear",
                        tr!("shared-room.clear-upcoming"),
                        619,
                        controls,
                        ControlVariant::SecondaryButton,
                        ControlState::default(),
                    )
                    .child(tr!("shared-room.clear-upcoming"))
                    .on_activate(cx.listener(|view, _, window, cx| {
                        view.shared_room_queue_clear(cx);
                        window.focus(&view.panel.room.entry, cx);
                    })),
                )
            });
        if queue.rows.is_empty() {
            return pane
                .child(empty_state(
                    "shared-listening-queue-empty",
                    tr!("shared-room.queue-empty"),
                    queue.owner.then_some(tr!("shared-room.queue-hint")),
                    IconName::ListMusic,
                    cx,
                ))
                .into_any_element();
        }
        let rows = div()
            .id("shared-listening-queue")
            .accessibility_id("shared-listening-queue")
            .role(Role::List)
            .aria_label(tr!("shared-room.queue"))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .gap(px(space::XS))
            .children(queue.rows.into_iter().enumerate().map(|(index, row)| {
                let id = row.id;
                let title = row.title.unwrap_or_else(|| {
                    if row.unavailable {
                        tr!("shared-room.track-unavailable").into()
                    } else {
                        tr!("shared-room.loading-track").into()
                    }
                });
                let detail = match (row.current, row.unavailable) {
                    (true, true) => Some(tr!("shared-room.current-unavailable")),
                    (true, false) => Some(tr!("shared-room.current")),
                    (false, true) => Some(tr!("shared-room.row-unavailable")),
                    (false, false) => None,
                };
                let name = format!("{}. {title}", index + 1);
                let order = 620 + 3 * index as isize;
                let label = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(name.clone()))
                    .children(detail.map(|detail| {
                        div()
                            .text_size(px(text::CAPTION))
                            .text_color(secondary())
                            .child(detail)
                    }));
                let mut item = div()
                    .id(format!("shared-listening-queue-entry-{}", id.0))
                    .accessibility_id(format!("shared-listening-queue-entry-{}", id.0))
                    .role(Role::ListItem)
                    .aria_label(name)
                    .aria_position_in_set(index)
                    .when_some(detail, |item, detail| item.aria_description(detail))
                    .flex()
                    .flex_none()
                    .items_center()
                    .min_h(px(size::MD))
                    .gap(px(space::XS));
                if queue.owner {
                    let verb = if row.unavailable {
                        tr!("action.retry")
                    } else {
                        tr!("action.listen")
                    };
                    item = item.child(
                        ControlVariant::SecondaryButton
                            .paint(
                                button(
                                    format!("shared-listening-queue-play-{}", id.0),
                                    format!("{verb} · {title}"),
                                    order,
                                )
                                .min_h(px(size::MD))
                                .flex_1()
                                .min_w_0()
                                .px(px(space::SM))
                                .child(label),
                                controls,
                                ControlState {
                                    active: row.current,
                                    ..ControlState::default()
                                },
                            )
                            .on_activate(cx.listener(move |view, _, _, cx| {
                                view.shared_room_queue_select(id, cx);
                            })),
                    );
                } else {
                    item = item.child(label.px(px(space::SM)));
                }
                if row.movable {
                    let move_next = trf!("shared-room.track-play-next", title);
                    item = item.child(
                        ControlVariant::GhostIcon
                            .paint(
                                button(
                                    format!("shared-listening-queue-next-{}", id.0),
                                    move_next.clone(),
                                    order + 1,
                                )
                                .size(px(size::SM))
                                .flex_none()
                                .justify_center()
                                .child(Icon::new(IconName::ListStart).pixel_size(px(16.))),
                                controls,
                                ControlState::default(),
                            )
                            .tooltip(guise::tooltip(move_next))
                            .on_activate(cx.listener(move |view, _, window, cx| {
                                view.shared_room_queue_move_next(id, cx);
                                window.focus(&view.panel.room.entry, cx);
                            })),
                    );
                }
                if queue.owner && row.removable {
                    let remove = trf!("shared-room.track-remove", title);
                    item = item.child(
                        ControlVariant::GhostIcon
                            .paint(
                                button(
                                    format!("shared-listening-queue-remove-{}", id.0),
                                    remove.clone(),
                                    order + 2,
                                )
                                .size(px(size::SM))
                                .flex_none()
                                .justify_center()
                                .child(Icon::new(IconName::ListX).pixel_size(px(16.))),
                                controls,
                                ControlState::default(),
                            )
                            .tooltip(guise::tooltip(remove))
                            .on_activate(cx.listener(move |view, _, window, cx| {
                                view.shared_room_queue_remove(id, cx);
                                window.focus(&view.panel.room.entry, cx);
                            })),
                    );
                }
                item
            }));
        pane.child(FluidScrollViewport::new(
            rows,
            ScrollSurface::Area(scroll.clone()),
            true,
            Density::Panel,
        ))
        .into_any_element()
    }

    fn shared_room_form(
        &self,
        state: &RoomPanelState,
        controls: Material,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let room = &self.panel.room;
        let profiles = self.shared_room_profiles();
        let profile = profiles
            .iter()
            .find(|(id, _)| Some(id) == room.profile.as_ref());
        let profile_selected = profile.is_some();
        let motion = !self.reduced_motion && !cx.reduce_motion() && !controls.contrast();
        let choices = profiles
            .iter()
            .enumerate()
            .map(|(index, (id, name))| {
                SelectChoice::new(
                    format!("shared-listening-profile-{index}"),
                    name.clone(),
                    room.profile.as_ref() == Some(id),
                )
            })
            .collect();
        let can_select = !profiles.is_empty();
        let profile_picker = room.profile_menu.view(
            SelectLabel {
                trigger: "shared-listening-profile",
                menu: "shared-listening-profile-options",
                label: tr!("shared-room.profile"),
                value: profile.map_or_else(
                    || tr!("shared-room.choose-profile").into(),
                    |(_, name)| name.clone().into(),
                ),
                display: None,
                enabled: can_select,
            },
            choices,
            |view| &mut view.panel.room.profile_menu,
            move |view, index, _, cx| {
                if let Some((id, _)) = profiles.get(index) {
                    view.panel.room.profile = Some(id.clone());
                    cx.notify();
                }
            },
            controls,
            motion,
            window,
            cx,
        );
        let form = div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(self.shared_room_modes(controls, cx))
            .child(field_label(tr!("shared-room.profile")))
            .child(profile_picker)
            .when(!can_select, |form| {
                form.child(room_status(
                    "shared-listening-no-profiles",
                    tr!("shared-room.profile-required"),
                ))
            });
        match room.mode {
            Mode::Host => form
                .child(field_label(tr!("shared-room.ipv4")))
                .child(self.shared_room_addresses(state, controls, motion, window, cx))
                .child(room_action(
                    "shared-listening-refresh-addresses",
                    tr!("shared-room.refresh-addresses"),
                    608,
                    controls,
                    || RoomAction::RefreshAddresses,
                    cx,
                ))
                .child(Self::shared_room_submit(
                    "shared-listening-host",
                    tr!("shared-room.create"),
                    Mode::Host,
                    profile_selected
                        && room
                            .address
                            .is_some_and(|address| state.addresses.contains(&address)),
                    controls,
                    cx,
                )),
            Mode::Join => form
                .child(room.invite.clone())
                .child(Self::shared_room_submit(
                    "shared-listening-join",
                    tr!("shared-room.join"),
                    Mode::Join,
                    profile_selected && !room.invite.read(cx).text().trim().is_empty(),
                    controls,
                    cx,
                )),
        }
    }

    fn shared_room_profiles(&self) -> Vec<(String, String)> {
        let mut profiles: Vec<_> = self
            .state
            .home_view()
            .into_iter()
            .flat_map(|(home, _)| &home.accounts)
            .filter(|account| account.provider == ProviderId::OpenSubsonic)
            .map(|account| &account.profile)
            .collect();
        profiles.sort_unstable_by(|left, right| {
            left.name
                .cmp(&right.name)
                .then_with(|| left.id.cmp(&right.id))
        });
        profiles
            .chunk_by(|left, right| left.name == right.name)
            .flat_map(|matching| {
                matching.iter().enumerate().map(move |(index, profile)| {
                    let label = if matching.len() == 1 {
                        profile.name.clone()
                    } else {
                        trf!(
                            "shared-room.duplicate-profile",
                            name = profile.name,
                            number = localization::active().integer(index as u64 + 1)
                        )
                    };
                    (profile.id.clone(), label)
                })
            })
            .collect()
    }

    fn shared_room_profile_selected(&self) -> bool {
        self.state.home_view().is_some_and(|(home, _)| {
            home.accounts.iter().any(|account| {
                account.provider == ProviderId::OpenSubsonic
                    && self.panel.room.profile.as_ref() == Some(&account.profile.id)
            })
        })
    }

    fn shared_room_modes(&self, controls: Material, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id("shared-listening-mode")
            .accessibility_id("shared-listening-mode")
            .role(Role::RadioGroup)
            .aria_label(tr!("shared-room.mode"))
            .flex()
            .gap(px(space::XS))
            .children(
                [
                    (
                        Mode::Host,
                        "shared-listening-mode-host",
                        tr!("shared-room.create-short"),
                        602,
                    ),
                    (
                        Mode::Join,
                        "shared-listening-mode-join",
                        tr!("shared-room.join-short"),
                        603,
                    ),
                ]
                .map(|(mode, id, label, order)| {
                    let active = self.panel.room.mode == mode;
                    action(
                        id,
                        label,
                        order,
                        controls,
                        ControlVariant::SecondaryButton,
                        ControlState {
                            active,
                            ..ControlState::default()
                        },
                    )
                    .role(Role::RadioButton)
                    .aria_toggled(Toggled::from(active))
                    .flex_1()
                    .on_activate(cx.listener(move |view, _, window, cx| {
                        if view.panel.room.mode != mode {
                            view.panel.room.mode = mode;
                            if mode == Mode::Host {
                                view.panel
                                    .room
                                    .invite
                                    .update(cx, |input, cx| input.set_text("", cx));
                                view.dispatch_shared_room_action(
                                    RoomAction::RefreshAddresses,
                                    window,
                                    cx,
                                );
                            } else {
                                view.panel.room.address_menu.reset();
                            }
                            cx.notify();
                        }
                    }))
                }),
            )
    }

    fn shared_room_addresses(
        &self,
        state: &RoomPanelState,
        controls: Material,
        motion: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let room = &self.panel.room;
        let addresses = state.addresses.clone();
        let address = room.address.filter(|address| addresses.contains(address));
        room.address_menu.view(
            SelectLabel {
                trigger: "shared-listening-address",
                menu: "shared-listening-address-options",
                label: tr!("shared-room.ipv4"),
                value: address.map_or_else(
                    || {
                        if addresses.is_empty() {
                            tr!("shared-room.addresses-empty").into()
                        } else {
                            tr!("shared-room.choose-address").into()
                        }
                    },
                    |address| address.to_string().into(),
                ),
                display: None,
                enabled: !addresses.is_empty(),
            },
            addresses
                .iter()
                .map(|candidate| {
                    SelectChoice::new(
                        format!("shared-listening-address-{candidate}"),
                        candidate.to_string(),
                        address == Some(*candidate),
                    )
                })
                .collect(),
            |view| &mut view.panel.room.address_menu,
            move |view, index, _, cx| {
                if let Some(address) = addresses.get(index) {
                    view.panel.room.address = Some(*address);
                    cx.notify();
                }
            },
            controls,
            motion,
            window,
            cx,
        )
    }

    fn shared_room_submit(
        id: &'static str,
        label: &'static str,
        mode: Mode,
        enabled: bool,
        controls: Material,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        action(
            id,
            label,
            609,
            controls,
            ControlVariant::DialogAction,
            ControlState {
                disabled: !enabled,
                ..ControlState::default()
            },
        )
        .when(enabled, |button| {
            button.on_activate(cx.listener(move |view, _, window, cx| {
                view.submit_shared_room(mode, window, cx);
            }))
        })
    }

    fn submit_shared_room(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.shared_room_panel_state();
        if !self.panel.room.open
            || self.panel.room.mode != mode
            || state.status != RoomStatus::Idle
            || !self.shared_room_profile_selected()
        {
            return;
        }
        let Some(profile_id) = self.panel.room.profile.clone() else {
            return;
        };
        let action = match mode {
            Mode::Host => {
                let Some(address) = self
                    .panel
                    .room
                    .address
                    .filter(|address| state.addresses.contains(address))
                else {
                    return;
                };
                RoomAction::Host {
                    profile_id,
                    address,
                }
            }
            Mode::Join => {
                let input = self.panel.room.invite.read(cx).text();
                let code = input.trim();
                if code.is_empty() {
                    return;
                }
                let code = code.to_owned();
                self.panel
                    .room
                    .invite
                    .update(cx, |input, cx| input.set_text("", cx));
                RoomAction::Join { profile_id, code }
            }
        };
        self.dispatch_shared_room_action(action, window, cx);
        window.focus(&self.panel.room.back, cx);
        cx.notify();
    }
}

fn room_status_and_action(
    status: &'static str,
    action_id: &'static str,
    label: &'static str,
    dispatch: impl Fn() -> RoomAction + 'static,
    controls: Material,
    cx: &Context<MainView>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(space::SM))
        .child(room_status("shared-listening-status", status))
        .child(room_action(action_id, label, 609, controls, dispatch, cx))
}

fn room_host(state: &RoomPanelState, controls: Material, cx: &Context<MainView>) -> Div {
    let members = div()
        .id("shared-listening-members")
        .accessibility_id("shared-listening-members")
        .role(Role::List)
        .aria_label(tr!("shared-room.room-members"))
        .flex()
        .flex_col()
        .gap(px(space::XS))
        .children(state.members.iter().enumerate().map(|(index, member)| {
            let member = *member;
            let number = localization::active().integer(member.0);
            let label = trf!("shared-room.guest", number);
            div()
                .id(("shared-listening-member", member.0 as usize))
                .accessibility_id(format!("shared-listening-member-{}", member.0))
                .role(Role::ListItem)
                .aria_label(label.clone())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::XS))
                .child(label)
                .child(room_action(
                    format!("shared-listening-remove-{}", member.0),
                    trf!("shared-room.kick", number),
                    615 + index as isize,
                    controls,
                    move || RoomAction::RemoveMember(member),
                    cx,
                ))
        }));
    div()
        .flex()
        .flex_col()
        .gap(px(space::SM))
        .child(room_status(
            "shared-listening-status",
            tr!("shared-room.you-own"),
        ))
        .child(room_action(
            "shared-listening-copy-invite",
            tr!("shared-room.copy-invite"),
            604,
            controls,
            || RoomAction::IssueInvite,
            cx,
        ))
        .when(state.has_invite, |form| {
            form.child(room_status(
                "shared-listening-invite-ready",
                tr!("shared-room.invite-copied"),
            ))
            .child(room_action(
                "shared-listening-revoke-invite",
                tr!("shared-room.revoke-invite"),
                605,
                controls,
                || RoomAction::RevokeInvite,
                cx,
            ))
        })
        .child(field_label(tr!("shared-room.members")))
        .when(state.members.is_empty(), |form| {
            form.child(room_status(
                "shared-listening-no-members",
                tr!("shared-room.no-guests"),
            ))
        })
        .child(members)
        .child(room_action(
            "shared-listening-end",
            tr!("shared-room.end"),
            630,
            controls,
            || RoomAction::Leave,
            cx,
        ))
}

fn room_action(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    order: isize,
    controls: Material,
    action_for: impl Fn() -> RoomAction + 'static,
    cx: &Context<MainView>,
) -> Stateful<Div> {
    action(
        id,
        label,
        order,
        controls,
        ControlVariant::SecondaryButton,
        ControlState::default(),
    )
    .on_activate(cx.listener(move |view, _, window, cx| {
        let action = action_for();
        let return_focus = matches!(
            &action,
            RoomAction::Cancel
                | RoomAction::Leave
                | RoomAction::RevokeInvite
                | RoomAction::RemoveMember(_)
        );
        view.dispatch_shared_room_action(action, window, cx);
        if return_focus {
            window.focus(&view.panel.room.back, cx);
        }
    }))
}

fn action(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    order: isize,
    controls: Material,
    variant: ControlVariant,
    state: ControlState,
) -> Stateful<Div> {
    let label = label.into();
    variant
        .paint(
            button(id, label.clone(), order)
                .min_h(px(size::SM))
                .min_w_0()
                .px(px(space::SM))
                .text_size(px(text::CAPTION))
                .child(div().child(label)),
            controls,
            state,
        )
        .when(state.disabled, |button| {
            button
                .tab_stop(false)
                .cursor_default()
                .opacity(0.55)
                .aria_description(tr!("shared-room.action-unavailable"))
        })
}

fn field_label(label: &'static str) -> Div {
    div()
        .text_size(px(text::CAPTION))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}

fn room_status(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Status)
        .aria_label(label)
        .whitespace_normal()
        .text_size(px(text::CAPTION))
        .text_color(secondary())
        .child(label)
}

pub(super) fn room_error(error: String) -> Stateful<Div> {
    div()
        .id("shared-listening-error")
        .accessibility_id("shared-listening-error")
        .role(Role::Alert)
        .aria_label(error.clone())
        .whitespace_normal()
        .text_size(px(text::CAPTION))
        .text_color(rgb(tokens::ERROR))
        .child(error)
}
