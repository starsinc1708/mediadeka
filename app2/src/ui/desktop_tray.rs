use gpui::{Context, Entity, Subscription, Task, Window};

use crate::playback::Playback;

use super::{
    MainView,
    player::{PlayerBar, SharedRoomUserAction},
    tray::{TransportAvailability, Tray, TrayCommand},
};

pub(super) struct Binding {
    tray: Tray,
    availability: TransportAvailability,
    _player: Subscription,
    _commands: Task<()>,
}

impl Binding {
    pub(super) fn attach(
        window: &mut Window,
        player: &Entity<PlayerBar>,
        cx: &mut Context<MainView>,
    ) -> Option<Self> {
        let availability = transport_availability(player.read(cx));
        let (tray, commands) = match Tray::new(window, availability) {
            Ok(binding) => binding,
            Err(error) => {
                eprintln!("Не удалось открыть значок Mediadeka в системном трее: {error}");
                return None;
            }
        };
        let player = cx.observe(player, |view, player, cx| {
            let Some(binding) = &mut view.desktop_tray else {
                return;
            };
            let availability = transport_availability(player.read(cx));
            if binding.availability != availability {
                binding.availability = availability;
                binding.tray.set_transport_availability(availability);
            }
        });
        let listener = cx.spawn_in(window, async move |view, cx| {
            while let Ok(command) = commands.recv().await {
                if view
                    .update_in(cx, |view, window, cx| {
                        view.handle_tray_command(command, window, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Some(Self {
            tray,
            availability,
            _player: player,
            _commands: listener,
        })
    }
}

fn transport_availability(player: &PlayerBar) -> TransportAvailability {
    if !player.in_shared_room() {
        return TransportAvailability::ALL;
    }
    TransportAvailability {
        toggle: player.transport_available(SharedRoomUserAction::Toggle),
        previous: player.transport_available(SharedRoomUserAction::Previous),
        next: player.transport_available(SharedRoomUserAction::Next),
    }
}

impl MainView {
    #[cfg(target_os = "macos")]
    pub(in crate::ui) fn refresh_tray_language(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shutdown_window.is_none() && self.desktop_tray.take().is_some() {
            self.desktop_tray = Binding::attach(window, &self.player, cx);
        }
    }

    #[cfg(target_os = "linux")]
    pub(in crate::ui) fn refresh_tray_language(&mut self, _: &mut Window, _: &mut Context<Self>) {
        if let Some(binding) = &self.desktop_tray {
            binding
                .tray
                .set_transport_availability(binding.availability);
        }
    }

    pub(in crate::ui) fn handle_tray_command(
        &mut self,
        command: TrayCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shutdown_window.is_some() {
            return;
        }
        let (action, local): (_, fn(&mut Playback)) = match command {
            TrayCommand::TogglePlayback => (SharedRoomUserAction::Toggle, Playback::toggle_pause),
            TrayCommand::Previous => (SharedRoomUserAction::Previous, Playback::previous),
            TrayCommand::Next => (SharedRoomUserAction::Next, Playback::next),
            TrayCommand::Open => {
                #[cfg(not(windows))]
                {
                    cx.activate(true);
                    window.activate_window();
                }
                return;
            }
            #[cfg(target_os = "linux")]
            TrayCommand::OpenWithToken(token) => {
                if !window.activate_with_token(token) {
                    cx.activate(true);
                    window.activate_window();
                }
                return;
            }
            TrayCommand::Quit => {
                self.tray_quit_pending = true;
                if self.close_after_saved_route(window, cx) {
                    self.tray_quit_pending = false;
                    cx.defer(|cx| cx.quit());
                }
                return;
            }
        };
        self.player.update(cx, |bar, cx| {
            if bar.queue_restore_pending() {
                return;
            }
            if bar.in_shared_room() {
                bar.transport(action, cx);
            } else {
                bar.command(cx, local);
            }
        });
    }
}
