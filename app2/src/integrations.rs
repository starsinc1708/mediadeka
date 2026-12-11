mod discord;
pub(crate) mod listenbrainz;
pub(crate) mod personalization;
pub(crate) mod playback;
pub(crate) mod scrobble;
pub(crate) mod submission;

#[cfg(all(test, windows))]
mod tests;

use serde::{Deserialize, Serialize};

use self::personalization::Consent;

const DEFAULT_DISCORD_APPLICATION_ID: &str = "1578340186385940491";

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub discord_enabled: bool,
    pub discord_paused: bool,
    pub discord_private: bool,
    pub discord_application_id: String,
    pub lastfm_enabled: bool,
    pub listenbrainz_enabled: bool,
    pub lastfm: Consent,
    pub listenbrainz: Consent,
}

#[derive(Debug)]
pub(crate) struct InvalidDiscordId;

impl InvalidDiscordId {
    pub(crate) fn message(&self) -> &'static str {
        crate::tr!("account.discord-numeric-id")
    }
}

impl Preferences {
    pub(crate) fn discord_application_id_override(&self) -> Option<&str> {
        let id = self.discord_application_id.trim();
        (!id.is_empty()).then_some(id)
    }

    pub(crate) fn effective_discord_application_id(&self) -> &str {
        self.discord_application_id_override()
            .unwrap_or(DEFAULT_DISCORD_APPLICATION_ID)
    }

    pub(crate) fn enabled(&self, service: Service) -> bool {
        match service {
            Service::LastFm => self.lastfm_enabled,
            Service::ListenBrainz => self.listenbrainz_enabled,
        }
    }

    pub(crate) fn consent(&self, service: Service) -> Consent {
        let consent = match service {
            Service::LastFm => self.lastfm,
            Service::ListenBrainz => self.listenbrainz,
        };
        if consent.disclosure == 0 && self.enabled(service) {
            Consent {
                scrobble: true,
                now_playing: service == Service::LastFm || consent.now_playing,
                ..consent
            }
        } else {
            consent
        }
    }

    pub(crate) fn restrict_listenbrainz_draft_to(&mut self, bound: &Self) {
        let requested = self.consent(Service::ListenBrainz);
        let allowed = bound
            .consent(Service::ListenBrainz)
            .restricted_to(requested);
        self.listenbrainz = Consent {
            disclosure: allowed.disclosure.max(1),
            ..allowed
        };
        self.listenbrainz_enabled = bound.listenbrainz_enabled;
    }

    pub(crate) fn consent_slot(&mut self, service: Service) -> &mut Consent {
        let consent = self.consent(service);
        let slot = match service {
            Service::LastFm => &mut self.lastfm,
            Service::ListenBrainz => &mut self.listenbrainz,
        };
        *slot = Consent {
            disclosure: consent.disclosure.max(1),
            ..consent
        };
        slot
    }

    pub(crate) fn validate(&mut self) -> Result<(), InvalidDiscordId> {
        let id = self.discord_application_id.trim();
        if !id.is_empty()
            && (!id.bytes().all(|byte| byte.is_ascii_digit())
                || !id.parse::<u64>().is_ok_and(|value| value != 0))
        {
            return Err(InvalidDiscordId);
        }
        self.discord_application_id = id.to_owned();
        Ok(())
    }
}

#[cfg(test)]
mod preference_tests {
    use super::*;

    #[test]
    fn discord_default_and_override_preserve_opt_in() {
        let mut preferences = Preferences {
            discord_application_id: " \t".into(),
            ..Default::default()
        };
        assert!(!preferences.discord_enabled);
        assert_eq!(
            preferences.effective_discord_application_id(),
            "1578340186385940491"
        );
        preferences.discord_enabled = true;
        preferences.validate().unwrap();
        assert!(preferences.discord_application_id.is_empty());

        preferences.discord_application_id = " 42 ".into();
        preferences.validate().unwrap();
        assert_eq!(preferences.discord_application_id, "42");
        assert_eq!(preferences.effective_discord_application_id(), "42");
        for invalid in ["0", "abc", "+42", "18446744073709551616"] {
            preferences.discord_application_id = invalid.into();
            assert!(preferences.validate().is_err());
        }

        preferences.discord_application_id.clear();
        preferences.validate().unwrap();
        assert_eq!(
            preferences.effective_discord_application_id(),
            "1578340186385940491"
        );
        assert!(preferences.discord_enabled);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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
