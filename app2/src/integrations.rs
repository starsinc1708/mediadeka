mod discord;
pub(crate) mod playback;
pub(crate) mod scrobble;
pub(crate) mod submission;

#[cfg(all(test, windows))]
mod tests;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub discord_enabled: bool,
    pub discord_paused: bool,
    pub discord_private: bool,
    pub discord_application_id: String,
    pub lastfm_enabled: bool,
    pub listenbrainz_enabled: bool,
}

#[derive(Debug)]
pub(crate) struct InvalidDiscordId;

impl InvalidDiscordId {
    pub(crate) fn message(&self) -> &'static str {
        crate::tr!("account.discord-numeric-id")
    }
}

impl Preferences {
    pub(crate) fn enabled(&self, service: Service) -> bool {
        match service {
            Service::LastFm => self.lastfm_enabled,
            Service::ListenBrainz => self.listenbrainz_enabled,
        }
    }

    pub(crate) fn validate(&mut self) -> Result<(), InvalidDiscordId> {
        let id = self.discord_application_id.trim();
        if (self.discord_enabled || !id.is_empty())
            && (!id.bytes().all(|byte| byte.is_ascii_digit())
                || !id.parse::<u64>().is_ok_and(|value| value != 0))
        {
            return Err(InvalidDiscordId);
        }
        self.discord_application_id = id.to_owned();
        Ok(())
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Service {
    LastFm,
    ListenBrainz,
}

impl Service {
    pub(crate) const ALL: [Self; 2] = [Self::LastFm, Self::ListenBrainz];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::LastFm => "lastfm",
            Self::ListenBrainz => "listenbrainz",
        }
    }
}

#[derive(Eq, PartialEq)]
pub(crate) enum AccountStatus {
    Loading,
    Disconnected,
    Connecting,
    Connected(String),
    Failed(String),
}
