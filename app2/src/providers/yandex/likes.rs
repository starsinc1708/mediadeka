use std::{
    collections::HashSet,
    sync::{Arc, atomic::AtomicBool},
};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::providers::{
    Credentials, ErrorKind, Profile, ProviderError,
    transport::{Flight, agent, check_cancelled, fetch, invalid_response},
};

use super::{PROVIDER, api_endpoint, auth::confirm_profile, get, numeric_id};

#[cfg(all(test, windows))]
mod tests;

static LIKED_LIST: Flight<LikedListKey, Arc<HashSet<String>>> =
    Flight::named(crate::telemetry::diagnostics::yandex_likes());

#[derive(Clone, Eq, PartialEq)]
struct LikedListKey {
    profile: String,
    grant: [u8; 32],
}

pub(in crate::providers) fn contains(
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<bool, ProviderError> {
    let user = &profile.id;
    if user.is_empty() || !user.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid_response(PROVIDER));
    }
    let Credentials::YandexMusic { access_token, .. } = credentials else {
        return Err(invalid_response(PROVIDER));
    };
    check_cancelled(cancelled)?;
    let key = LikedListKey {
        profile: user.clone(),
        grant: Sha256::digest(access_token.as_bytes()).into(),
    };
    let tracks = LIKED_LIST.run(&key, Some(cancelled), || {
        let data = get(
            &agent(),
            &format!("/users/{user}/likes/tracks"),
            access_token,
            Some(cancelled),
        )?;
        check_cancelled(cancelled)?;
        let tracks = data["result"]["library"]["tracks"]
            .as_array()
            .ok_or_else(|| invalid_response(PROVIDER))?
            .iter()
            .filter_map(|track| numeric_id(&track["id"]))
            .collect();
        Ok(Arc::new(tracks))
    })?;
    check_cancelled(cancelled)?;
    let id = crate::model::reference::yandex_track_id(id);
    Ok(tracks.contains(id))
}

pub(in crate::providers) fn set(
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    liked: bool,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    let user = &profile.id;
    if user.is_empty() || !user.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid_response(PROVIDER));
    }
    let Credentials::YandexMusic { access_token, .. } = credentials else {
        return Err(invalid_response(PROVIDER));
    };
    check_cancelled(cancelled)?;
    let agent = agent();
    if confirm_profile(&agent, access_token, Some(cancelled))?.id != *user {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.yandex.other-profile"),
        ));
    }
    check_cancelled(cancelled)?;
    let action = if liked { "add-multiple" } else { "remove" };
    let response: Value = fetch(PROVIDER, Some(cancelled), || {
        agent
            .post(&api_endpoint(&format!(
                "/users/{user}/likes/tracks/{action}"
            )))
            .header("Authorization", format!("OAuth {access_token}"))
            .send_form([("track-ids", id)])
    })?;
    confirm_revision(&response)
}

pub(super) fn confirm_revision(response: &Value) -> Result<(), ProviderError> {
    numeric_id(&response["result"]["revision"])
        .map(|_| ())
        .ok_or_else(|| invalid_response(PROVIDER))
}

#[cfg(test)]
mod acknowledgment {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_only_a_numeric_success_revision() {
        for revision in [json!(0), json!(12), json!("12")] {
            assert!(confirm_revision(&json!({"result": {"revision": revision}})).is_ok());
        }
        for response in [
            json!({"result": {"revision": false}}),
            json!({"result": {"revision": []}}),
            json!({"result": {"revision": {}}}),
            json!({"result": {"revision": ""}}),
            json!({"result": {"revision": "pending"}}),
            json!({"result": {"revision": -1}}),
            json!({"result": {"revision": 2.5}}),
            json!({"result": {"revision": null}}),
            json!({"result": {}}),
        ] {
            assert_eq!(
                confirm_revision(&response).unwrap_err().kind,
                ErrorKind::InvalidResponse
            );
        }
    }
}
