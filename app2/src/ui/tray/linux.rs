use std::{
    thread,
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender, TrySendError};
use ksni::{MenuItem, TrayMethods, menu::StandardItem};
use tokio::sync::watch;

use super::{TransportAvailability, TrayCommand};

const CALL_TIMEOUT: Duration = Duration::from_secs(2);
const ICON_NAME: &str = "mediadeka";
const TOKEN_GRACE: Duration = Duration::from_millis(20);
const TOKEN_POLL_INTERVAL: Duration = Duration::from_millis(1);

pub(super) struct Tray {
    _stop: Sender<()>,
    availability: watch::Sender<TransportAvailability>,
}

impl Tray {
    pub(super) fn new(
        commands: Sender<TrayCommand>,
        availability: TransportAvailability,
    ) -> Result<Self, String> {
        let (stop, stopped) = async_channel::bounded(1);
        let item = StatusItem {
            commands,
            availability,
        };
        let (availability, changes) = watch::channel(availability);
        thread::Builder::new()
            .name("mediadeka-tray".into())
            .spawn(move || {
                if let Err(error) = run(item, stopped, changes) {
                    eprintln!("Не удалось открыть значок Mediadeka в системном трее: {error}");
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            _stop: stop,
            availability,
        })
    }

    pub(super) fn set_transport_availability(&self, availability: TransportAvailability) {
        self.availability.send_replace(availability);
    }
}

fn run(
    item: StatusItem,
    stopped: Receiver<()>,
    mut changes: watch::Receiver<TransportAvailability>,
) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("mediadeka-tray-dbus")
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let handle = tokio::time::timeout(CALL_TIMEOUT, item.spawn())
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        loop {
            tokio::select! {
                _ = stopped.recv() => break,
                changed = changes.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    let availability = *changes.borrow_and_update();
                    let _ = tokio::time::timeout(
                        CALL_TIMEOUT,
                        handle.update(|item| item.availability = availability),
                    ).await;
                }
            }
        }
        let _ = tokio::time::timeout(CALL_TIMEOUT, handle.shutdown()).await;
        Ok(())
    })
}

fn activation_token() -> Option<String> {
    ksni::current_xdg_activation_token().or_else(|| {
        tokio::task::block_in_place(|| {
            let deadline = Instant::now() + TOKEN_GRACE;
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return ksni::current_xdg_activation_token();
                }
                thread::sleep(remaining.min(TOKEN_POLL_INTERVAL));
                if let Some(token) = ksni::current_xdg_activation_token() {
                    return Some(token);
                }
            }
        })
    })
}

struct StatusItem {
    commands: Sender<TrayCommand>,
    availability: TransportAvailability,
}

impl StatusItem {
    fn dispatch(&self, command: TrayCommand) {
        if !self.availability.allows(&command) {
            return;
        }
        let command = match command {
            TrayCommand::Open => activation_token()
                .filter(|token| !token.is_empty() && token.len() <= 4096 && !token.contains('\0'))
                .map_or(TrayCommand::Open, TrayCommand::OpenWithToken),
            command => command,
        };
        if let Err(TrySendError::Full(_)) = self.commands.try_send(command) {
            eprintln!("Очередь команд системного трея Mediadeka занята.");
        }
    }

    fn action(&self, label: &str, command: TrayCommand) -> MenuItem<Self> {
        StandardItem {
            label: label.into(),
            enabled: self.availability.allows(&command),
            activate: Box::new(move |item: &mut Self| item.dispatch(command.clone())),
            ..Default::default()
        }
        .into()
    }
}

impl ksni::Tray for StatusItem {
    fn id(&self) -> String {
        ICON_NAME.into()
    }

    fn title(&self) -> String {
        "Mediadeka".into()
    }

    fn icon_name(&self) -> String {
        ICON_NAME.into()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.dispatch(TrayCommand::Open);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            self.action("Воспроизвести / пауза", TrayCommand::TogglePlayback),
            self.action("Предыдущий трек", TrayCommand::Previous),
            self.action("Следующий трек", TrayCommand::Next),
            MenuItem::Separator,
            self.action("Открыть Mediadeka", TrayCommand::Open),
            self.action("Выйти из Mediadeka", TrayCommand::Quit),
        ]
    }
}
