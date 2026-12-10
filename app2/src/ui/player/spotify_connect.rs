mod requests;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Div, FontWeight, Role, Stateful, Task, div, prelude::*, px};

use crate::{
    music::spotify_access::AccessError,
    providers::spotify_connect::{Device, active_target, unique_target},
    runtime,
    storage::Store,
    ui::components::{
        Activate, button,
        glass_control::Material,
        overlay::{self, MenuLayout},
        slider::{Slider, slider},
    },
};

use super::PlayerBar;
use requests::{Command, Request, Snapshot};

#[derive(Default)]
pub(super) struct Panel {
    generation: u64,
    pending: Option<Pending>,
    snapshot: Option<Snapshot>,
    status: Option<String>,
    draft_volume: Option<u8>,
}

struct Pending {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Panel {
    pub(super) fn dismiss(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(pending) = &self.pending {
            pending.cancelled.store(true, Ordering::Relaxed);
        }
        self.snapshot = None;
        self.status = None;
        self.draft_volume = None;
    }

    fn devices(&self) -> &[Device] {
        self.snapshot
            .as_ref()
            .map_or(&[], |snapshot| &snapshot.devices)
    }

    fn volume_device(&self) -> Option<&Device> {
        active_target(self.devices()).filter(|device| device.can_set_volume())
    }
}

impl PlayerBar {
    fn start_spotify_request(&mut self, request: Request, cx: &mut Context<Self>) {
        let panel = &mut self.spotify_connect;
        if !self.devices_open || panel.pending.is_some() {
            return;
        }
        panel.generation = panel.generation.wrapping_add(1);
        let generation = panel.generation;
        panel.draft_volume = None;
        panel.status = Some(
            match &request {
                Request::List => {
                    panel.snapshot = None;
                    crate::tr!("spotify-connect.reading-devices")
                }
                Request::Write {
                    command: Command::Transfer,
                    ..
                } => crate::tr!("spotify-connect.transferring"),
                Request::Write {
                    command: Command::Volume(_),
                    ..
                } => crate::tr!("spotify-connect.setting-volume"),
            }
            .into(),
        );

        let cancelled = Arc::new(AtomicBool::new(false));
        let running = cancelled.clone();
        let task = cx.spawn(async move |bar, cx| {
            let result = match runtime::database().spawn(Store::open_default).await {
                Ok(store) => {
                    runtime::network()
                        .spawn(move || requests::run(&store, request, &running))
                        .await
                }
                Err(error) => Err(AccessError::Store(error)),
            };
            let _ = bar.update(cx, |bar, cx| {
                let panel = &mut bar.spotify_connect;
                panel.pending = None;
                if bar.devices_open && panel.generation == generation {
                    match result {
                        Ok(mut snapshot) => {
                            panel.status = snapshot.status.take();
                            panel.snapshot = Some(snapshot);
                        }
                        Err(error) => {
                            panel.snapshot = None;
                            panel.status = Some(match error {
                                AccessError::Provider(error) if error.needs_sign_in() => {
                                    crate::tr!("spotify-connect.reconnect").into()
                                }
                                error => error.to_string(),
                            });
                        }
                    }
                }
                cx.notify();
            });
        });
        panel.pending = Some(Pending {
            cancelled,
            _task: task,
        });
        cx.notify();
    }

    fn write_spotify(
        &mut self,
        generation: u64,
        device_id: &str,
        command: Command,
        cx: &mut Context<Self>,
    ) {
        if self.in_shared_room() {
            return;
        }
        let panel = &self.spotify_connect;
        if generation == panel.generation
            && let Some(snapshot) = &panel.snapshot
        {
            self.start_spotify_request(
                Request::Write {
                    binding: snapshot.binding.clone(),
                    device_id: device_id.into(),
                    command,
                },
                cx,
            );
        }
    }

    fn edit_spotify_volume(&mut self, value: f64, cx: &mut Context<Self>) {
        let panel = &mut self.spotify_connect;
        if self.devices_open && panel.pending.is_none() && panel.volume_device().is_some() {
            panel.draft_volume = Some(value.round().clamp(0., 100.) as u8);
            cx.notify();
        }
    }

    pub(super) fn spotify_device_rows(
        &self,
        layout: MenuLayout,
        material: Material,
        order: isize,
        cx: &Context<Self>,
    ) -> (Stateful<Div>, usize) {
        let panel = &self.spotify_connect;
        let busy = panel.pending.is_some();
        let generation = panel.generation;
        let status = panel
            .status
            .as_deref()
            .or(busy.then_some(crate::tr!("spotify-connect.finishing")));
        let volume_device = panel.volume_device();
        let volume_unavailable =
            volume_device.is_none() && panel.devices().iter().any(|device| device.is_active);
        let count = 2
            + panel.devices().len()
            + 2 * usize::from(status.is_some())
            + usize::from(volume_unavailable)
            + 3 * usize::from(volume_device.is_some());
        let section = div()
            .id("spotify-connect")
            .role(Role::Group)
            .aria_label("Spotify Connect")
            .flex_none()
            .flex()
            .flex_col()
            .child(
                row_text(layout)
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Spotify Connect"),
            )
            .child(
                menu_button(
                    "spotify-connect-list",
                    crate::tr!("spotify-connect.refresh-label"),
                    order,
                    !busy,
                    layout,
                    material,
                )
                .child(crate::tr!("action.refresh-list"))
                .when(!busy, |row| {
                    row.on_activate(cx.listener(|bar, _, _, cx| {
                        bar.start_spotify_request(Request::List, cx);
                    }))
                }),
            )
            .when_some(status, |section, status| {
                section.child(
                    row_text(layout)
                        .id("spotify-connect-status")
                        .accessibility_id("spotify-connect-status")
                        .role(Role::Status)
                        .aria_label(status.to_owned())
                        .h(px(2. * layout.item_height))
                        .child(status.to_owned()),
                )
            })
            .children(panel.devices().iter().enumerate().map(|(index, device)| {
                let target = device
                    .id()
                    .filter(|&id| {
                        device.can_transfer()
                            && !device.is_active
                            && unique_target(panel.devices(), id).is_some()
                    })
                    .map(str::to_owned);
                let enabled = !busy && target.is_some();
                let state = if device.is_active {
                    crate::tr!("spotify-connect.active")
                } else if target.is_some() {
                    crate::tr!("spotify-connect.transfer")
                } else {
                    crate::tr!("status.unavailable")
                };
                let label = format!("{} · {} · {state}", device.name, device.device_type);
                menu_button(
                    format!("spotify-connect-device-{index}"),
                    label,
                    order + 1 + index as isize,
                    enabled,
                    layout,
                    material,
                )
                .when(device.is_active, |row| row.opacity(1.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(device.name.clone()),
                )
                .child(div().flex_none().text_size(px(11.)).child(state))
                .when_some(target.filter(|_| enabled), |row, target| {
                    row.on_activate(cx.listener(move |bar, _, _, cx| {
                        bar.write_spotify(generation, &target, Command::Transfer, cx);
                    }))
                })
            }))
            .when(volume_unavailable, |section| {
                section
                    .child(row_text(layout).child(crate::tr!("spotify-connect.volume-unsupported")))
            })
            .when_some(volume_device, |section, device| {
                let id = device.id().unwrap_or_default().to_owned();
                let volume = panel.draft_volume.or(device.volume_percent).unwrap_or(50);
                let apply = panel
                    .draft_volume
                    .filter(|&value| Some(value) != device.volume_percent);
                let enabled = !busy && apply.is_some();
                let order = order + 1 + panel.devices().len() as isize;
                let caption = match (panel.draft_volume, device.volume_percent) {
                    (Some(value), _) => crate::trf!("spotify-connect.set-volume-to", value),
                    (None, Some(value)) => crate::trf!("spotify-connect.volume-value", value),
                    (None, None) => crate::tr!("spotify-connect.volume-unknown").into(),
                };
                section
                    .child(row_text(layout).child(caption))
                    .child(row_text(layout).child(slider(
                        "spotify-connect-volume",
                        crate::tr!("spotify-connect.volume"),
                        order,
                        Slider {
                            value: f64::from(volume),
                            min: 0.,
                            max: 100.,
                            step: 1.,
                            enabled: !busy,
                        },
                        Self::edit_spotify_volume,
                        cx,
                    )))
                    .child(
                        menu_button(
                            "spotify-connect-apply-volume",
                            crate::tr!("spotify-connect.apply-volume-label"),
                            order + 1,
                            enabled,
                            layout,
                            material,
                        )
                        .child(crate::tr!("spotify-connect.apply-volume"))
                        .when_some(
                            apply.filter(|_| enabled),
                            |row, volume| {
                                row.on_activate(cx.listener(move |bar, _, _, cx| {
                                    bar.write_spotify(generation, &id, Command::Volume(volume), cx);
                                }))
                            },
                        ),
                    )
            });
        (section, count)
    }
}

fn row_text(layout: MenuLayout) -> Div {
    div()
        .h(px(layout.item_height))
        .flex_none()
        .flex()
        .items_center()
        .px(px(8.))
        .text_size(px(13.))
}

fn menu_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    order: isize,
    enabled: bool,
    layout: MenuLayout,
    material: Material,
) -> Stateful<Div> {
    let row = button(id, label, order);
    if enabled {
        overlay::menu_item(row, layout, material, false)
    } else {
        overlay::menu_item_disabled(
            row.tab_stop(false)
                .a11y_synthetic_children(|tree| tree.parent_node().set_disabled()),
            layout,
            material,
        )
    }
}
