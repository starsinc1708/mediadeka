use std::sync::atomic::AtomicBool;

use serde_json::Value;

use crate::model::reference::yandex_user_playlist_parts;
use crate::providers::{
    Credentials, ErrorKind, Profile, ProviderError,
    transport::{agent, check_cancelled, fetch_once, invalid_response},
};

use super::{
    PROVIDER, api_endpoint, confirmed_account, get, numeric_id, playlists::playlist_endpoint,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlaylistVisibility {
    Private,
    Public,
}

impl PlaylistVisibility {
    fn parse(value: &Value) -> Option<Self> {
        match value.as_str()? {
            "private" => Some(Self::Private),
            "public" => Some(Self::Public),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
        }
    }
}

pub(crate) fn playlist_visibility(
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<Option<PlaylistVisibility>, ProviderError> {
    let agent = agent();
    let token = confirmed_account(&agent, credentials, profile, cancelled)?;
    Ok(read_owned(&agent, token, &profile.id, id, cancelled)?.map(|(_, visibility)| visibility))
}

pub(crate) fn set_playlist_visibility(
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    visibility: PlaylistVisibility,
    cancelled: &AtomicBool,
) -> Result<PlaylistVisibility, ProviderError> {
    let agent = agent();
    let token = confirmed_account(&agent, credentials, profile, cancelled)?;
    let user = &profile.id;
    let (kind, current) = read_owned(&agent, token, user, id, cancelled)?.ok_or_else(|| {
        ProviderError::new(
            ErrorKind::Rejected,
            "Яндекс Музыка не подтвердила возможность изменить видимость этого плейлиста.",
        )
    })?;
    if current == visibility {
        return Ok(current);
    }
    let endpoint = api_endpoint(&format!("/users/{user}/playlists/{kind}/visibility"));
    let response: Value = fetch_once(PROVIDER, Some(cancelled), || {
        agent
            .post(&endpoint)
            .header("Authorization", format!("OAuth {token}"))
            .send_form([("value", visibility.as_str())])
    })?;
    check_cancelled(cancelled)?;
    let result = &response["result"];
    if owned(result, user, Some(kind)) != Some((kind, visibility)) {
        return Err(invalid_response(PROVIDER));
    }
    Ok(visibility)
}

fn read_owned(
    agent: &ureq::Agent,
    token: &str,
    user: &str,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<Option<(u64, PlaylistVisibility)>, ProviderError> {
    let endpoint =
        playlist_endpoint(id).ok_or_else(|| crate::providers::catalog::invalid_id(PROVIDER))?;
    let expected_kind = if let Some((owner, kind)) = yandex_user_playlist_parts(id) {
        let kind = kind
            .parse::<u64>()
            .map_err(|_| crate::providers::catalog::invalid_id(PROVIDER))?;
        if matches!(kind, 0 | 3)
            || (owner.bytes().all(|byte| byte.is_ascii_digit()) && owner != user)
        {
            return Ok(None);
        }
        Some(kind)
    } else {
        None
    };
    let response = get(agent, &endpoint, token, Some(cancelled))?;
    check_cancelled(cancelled)?;
    Ok(owned(&response["result"], user, expected_kind))
}

fn owned(
    value: &Value,
    user: &str,
    expected_kind: Option<u64>,
) -> Option<(u64, PlaylistVisibility)> {
    let kind = numeric_id(&value["kind"])?.parse::<u64>().ok()?;
    if matches!(kind, 0 | 3)
        || expected_kind.is_some_and(|expected| expected != kind)
        || !value["generatedPlaylistType"].is_null()
        || !value["madeFor"].is_null()
        || !value["madeForUser"].is_null()
        || value["isPremiere"] == true
    {
        return None;
    }
    let owners = [&value["uid"], &value["owner"]["uid"]];
    let mut owners = owners
        .into_iter()
        .filter(|owner| !owner.is_null())
        .peekable();
    if owners.peek().is_none() || owners.any(|owner| numeric_id(owner).as_deref() != Some(user)) {
        return None;
    }
    Some((kind, PlaylistVisibility::parse(&value["visibility"])?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn visibility_requires_explicit_consistent_owner_kind_and_known_value() {
        let own = json!({"uid": 7, "kind": 42, "visibility": "private"});
        assert_eq!(
            owned(&own, "7", Some(42)),
            Some((42, PlaylistVisibility::Private))
        );
        assert_eq!(owned(&own, "8", Some(42)), None);
        assert_eq!(owned(&own, "7", Some(43)), None);
        assert_eq!(
            owned(
                &json!({"owner": {"uid": "7"}, "kind": "42", "visibility": "public"}),
                "7",
                None
            ),
            Some((42, PlaylistVisibility::Public))
        );
        for value in [
            json!({"owner": {"displayName": "Me"}, "kind": 42, "visibility": "public"}),
            json!({"uid": 7, "owner": {"uid": 9}, "kind": 42, "visibility": "public"}),
            json!({"uid": 7, "visibility": "public"}),
            json!({"uid": 7, "kind": 42}),
            json!({"uid": 7, "kind": 42, "visibility": "friends"}),
            json!({"uid": 7, "kind": 3, "visibility": "public"}),
            json!({"uid": 7, "kind": 42, "visibility": "public", "generatedPlaylistType": "recentTracks"}),
        ] {
            assert_eq!(owned(&value, "7", None), None, "{value}");
        }
    }
}
