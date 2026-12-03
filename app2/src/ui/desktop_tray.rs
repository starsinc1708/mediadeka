use gpui::{Context, Task, Window};

use crate::playback::Playback;

use super::{
    MainView,
    tray::{Tray, TrayCommand},
};

pub(super) struct Binding {
    _tray: Tray,
    _commands: Task<()>,
}

impl Binding {
    pub(super) fn attach(window: &mut Window, cx: &mut Context<MainView>) -> Option<Self> {
        let (tray, commands) = match Tray::new(window) {
            Ok(binding) => binding,
            Err(error) => {
                eprintln!("Не удалось открыть значок Mediadeka в системном трее: {error}");
                return None;
            }
        };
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
            _tray: tray,
            _commands: listener,
        })
    }
}

impl MainView {
    pub(in crate::ui) fn handle_tray_command(
        &mut self,
        command: TrayCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shutdown_window.is_some() {
            return;
        }
        let transport: fn(&mut Playback) = match command {
            TrayCommand::TogglePlayback => Playback::toggle_pause,
            TrayCommand::Previous => Playback::previous,
            TrayCommand::Next => Playback::next,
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
            if !bar.queue_restore_pending() {
                bar.command(cx, transport);
            }
        });
    }
}
