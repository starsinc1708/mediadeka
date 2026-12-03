use std::sync::atomic::{AtomicBool, Ordering};

use crate::{
    music::spotify_access::{self, AccessError},
    providers::{
        Credentials, ErrorKind, ProviderError, ProviderId,
        spotify_connect::{self, Device},
    },
    storage::{Account, Store},
};

pub(super) enum Request {
    List,
    Write {
        binding: Account,
        device_id: String,
        command: Command,
    },
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Transfer,
    Volume(u8),
}

pub(super) struct Snapshot {
    pub binding: Account,
    pub devices: Vec<Device>,
    pub status: Option<String>,
}

pub(super) fn run(
    store: &Store,
    request: Request,
    cancelled: &AtomicBool,
) -> Result<Snapshot, AccessError> {
    let binding = match &request {
        Request::List => store
            .preferred_account(ProviderId::Spotify)?
            .ok_or_else(|| {
                access_error(
                    ErrorKind::InvalidInput,
                    "Подключите Spotify в настройках площадок.",
                )
            })?,
        Request::Write { binding, .. } => binding.clone(),
    };
    let (binding, credentials) =
        spotify_access::prepare_for_account(store, &binding, cancelled, None)?;
    let mut access = Access {
        store,
        binding,
        credentials,
        cancelled,
    };
    let result = access.list();
    access.check_binding()?;
    let mut devices = result?;
    let status = match request {
        Request::List => devices.is_empty().then(|| {
            "Spotify не нашёл доступных устройств. Откройте Spotify на нужном устройстве и обновите список.".into()
        }),
        Request::Write {
            device_id, command, ..
        } => {
            if let Some(device) = command.target(&devices, &device_id) {
                access.check_binding()?;
                let result = access.write(device, command);
                devices.clear();
                let refreshed = access.list();
                access.check_binding()?;
                match (result, refreshed) {
                    (Ok(()), Ok(refreshed)) => {
                        devices = refreshed;
                        Some(command.confirmation(&devices, &device_id).into())
                    }
                    (Err(error), Ok(refreshed)) => {
                        devices = refreshed;
                        Some(action_error(&error))
                    }
                    (Ok(()), Err(error)) => Some(format!(
                        "Spotify принял команду. Список не обновился. {error}"
                    )),
                    (Err(error), Err(refresh)) => Some(format!(
                        "{} Список не обновился. {refresh}",
                        action_error(&error)
                    )),
                }
            } else {
                Some("Устройство недоступно для выбранного действия. Список обновлён.".into())
            }
        }
    };
    Ok(Snapshot {
        binding: access.binding,
        devices,
        status,
    })
}

struct Access<'a> {
    store: &'a Store,
    binding: Account,
    credentials: Credentials,
    cancelled: &'a AtomicBool,
}

impl Access<'_> {
    fn check_binding(&self) -> Result<(), AccessError> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(access_error(
                ErrorKind::Cancelled,
                "Запрос Spotify отменён.",
            ));
        }
        if self.store.account_binding_is_current(&self.binding)? {
            Ok(())
        } else {
            Err(access_error(
                ErrorKind::InvalidInput,
                "Подключение Spotify изменилось. Обновите список устройств.",
            ))
        }
    }

    fn list(&mut self) -> Result<Vec<Device>, AccessError> {
        self.check_binding()?;
        let read = |access: &Self| {
            spotify_connect::list(
                &access.credentials,
                &access.binding.profile,
                access.cancelled,
            )
        };
        match read(self) {
            Err(error) if error.kind == ErrorKind::Expired => {
                (self.binding, self.credentials) = spotify_access::prepare_for_account(
                    self.store,
                    &self.binding,
                    self.cancelled,
                    Some(&self.credentials),
                )?;
                self.check_binding()?;
                read(self).map_err(AccessError::Provider)
            }
            result => result.map_err(AccessError::Provider),
        }
    }

    fn write(&self, device: &Device, command: Command) -> Result<(), ProviderError> {
        let profile = &self.binding.profile;
        let credentials = &self.credentials;
        let cancelled = self.cancelled;
        let ensure_current = || {
            self.check_binding().map_err(|error| match error {
                AccessError::Provider(error) => error,
                AccessError::Store(error) => ProviderError {
                    kind: ErrorKind::Unavailable,
                    message: error.to_string(),
                },
            })
        };
        match command {
            Command::Transfer => {
                spotify_connect::transfer(credentials, profile, device, cancelled, ensure_current)
            }
            Command::Volume(volume) => spotify_connect::set_volume(
                credentials,
                profile,
                device,
                volume,
                cancelled,
                ensure_current,
            ),
        }
    }
}

impl Command {
    fn target<'a>(self, devices: &'a [Device], id: &str) -> Option<&'a Device> {
        let mut matches = devices.iter().filter(|device| device.id() == Some(id));
        let device = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let available = match self {
            Self::Transfer => device.can_transfer(),
            Self::Volume(_) => device.can_set_volume(),
        };
        available.then_some(device)
    }

    fn confirmation(self, devices: &[Device], device_id: &str) -> &'static str {
        let active = devices.iter().find(|device| device.is_active);
        let target = active.filter(|device| device.id() == Some(device_id));
        match self {
            Self::Transfer if target.is_some() => "Воспроизведение Spotify перенесено.",
            Self::Transfer => "Spotify принял перенос. Устройство пока не отмечено активным.",
            Self::Volume(volume)
                if target.and_then(|device| device.volume_percent) == Some(volume) =>
            {
                "Громкость Spotify изменена."
            }
            Self::Volume(_) => "Spotify принял команду. Текущая громкость пока не обновилась.",
        }
    }
}

fn access_error(kind: ErrorKind, message: &'static str) -> AccessError {
    AccessError::Provider(ProviderError {
        kind,
        message: message.into(),
    })
}

fn action_error(error: &ProviderError) -> String {
    if error.needs_sign_in() {
        "Команда не подтверждена. Подключите Spotify заново в настройках площадок.".into()
    } else {
        format!("Команда не подтверждена. {error}")
    }
}
