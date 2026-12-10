use serde::{Deserialize, Serialize};

use super::{
    super::{
        listenbrainz::{API, Client},
        personalization::{Error, Listen, ListenKey, Report},
    },
    Play,
};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ListenBrainzAccount {
    token: String,
    #[serde(skip)]
    pub(in crate::integrations) revision: String,
    #[serde(skip)]
    pub(in crate::integrations) durable: bool,
    pub(in crate::integrations) name: String,
    #[cfg(test)]
    #[serde(skip)]
    endpoint: Option<String>,
}

pub(crate) fn listenbrainz_connect(token: String) -> Result<ListenBrainzAccount, String> {
    connect_at(API, token)
}

pub(super) fn connect_at(api: &str, token: String) -> Result<ListenBrainzAccount, String> {
    let token = token.trim().to_owned();
    if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(crate::tr!("account.listenbrainz-token-required").into());
    }

    let answer = Client::at(api, Some(token.clone()))
        .validate_token(None)
        .map_err(error_message)?;
    if !answer.valid {
        return Err(crate::tr!("account.listenbrainz-token-refused").into());
    }
    Ok(ListenBrainzAccount {
        token,
        revision: String::new(),
        durable: false,
        name: answer.user_name.unwrap_or_default(),
        #[cfg(test)]
        endpoint: Some(api.into()),
    })
}

impl ListenBrainzAccount {
    #[cfg(test)]
    pub(in crate::integrations) fn test_at(endpoint: String) -> Self {
        Self {
            token: "fixture-token".into(),
            revision: String::new(),
            durable: false,
            name: "ListenBrainz fixture".into(),
            endpoint: Some(endpoint),
        }
    }

    pub(in crate::integrations) fn now_playing(&self, play: &Play) -> Result<(), String> {
        self.submit(Report::NowPlaying, play)
    }

    pub(in crate::integrations) fn scrobble(&self, play: &Play) -> Result<(), String> {
        self.submit(Report::Scrobble, play)
    }

    fn submit(&self, report: Report, play: &Play) -> Result<(), String> {
        self.client()
            .submit(report, &[listen(play)], None)
            .map_err(error_message)
    }

    pub(in crate::integrations) fn client(&self) -> Client {
        #[cfg(test)]
        let api = self.endpoint.as_deref().unwrap_or(API);
        #[cfg(not(test))]
        let api = API;
        Client::at(api, Some(self.token.clone()))
    }
}

pub(in crate::integrations) fn listen(play: &Play) -> Listen {
    let listened_at = play.timestamp();
    Listen {
        key: ListenKey {
            generation: 0,
            started_at: listened_at,
        },
        artist: play.artist.clone(),
        title: play.title.clone(),
        album: play.release().map(str::to_owned),
        duration: play.duration,
        listened_at,
        recording_mbid: None,
        music_service: None,
    }
}

pub(crate) fn error_message(error: Error) -> String {
    match error {
        Error::Network => crate::tr!("account.listenbrainz-offline").into(),
        Error::Revoked => crate::tr!("account.listenbrainz-token-refused").into(),
        Error::NotConnected => crate::tr!("account.listenbrainz-token-required").into(),
        Error::Cancelled => crate::tr!("account.cancelled-action").into(),
        Error::InvalidResponse | Error::Unsupported | Error::ConsentRequired | Error::Full => {
            crate::tr!("account.listenbrainz-unexpected").into()
        }
        Error::Rejected => crate::trf!("account.listenbrainz-status", status = 400_u16),
        Error::RateLimited { .. } => {
            crate::trf!("account.listenbrainz-status", status = 429_u16)
        }
        Error::Status(status) => crate::trf!("account.listenbrainz-status", status),
    }
}
