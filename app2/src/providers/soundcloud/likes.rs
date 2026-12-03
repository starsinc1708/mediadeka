use std::sync::atomic::AtomicBool;

use crate::providers::{
    ErrorKind, ProviderError,
    transport::{Idempotency, agent, check_cancelled, http_error, invalid_response, request},
};

use super::{API, PROVIDER, get_with_cancelled, valid_track_id};

pub(in crate::providers) fn set(
    token: &str,
    client_id: &str,
    user: &str,
    id: &str,
    liked: bool,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    if !valid_track_id(user) || !valid_track_id(id) {
        return Err(invalid_response(PROVIDER));
    }
    let agent = agent();
    if get_with_cancelled(&agent, "/me", token, client_id, Some(cancelled))?["id"].as_u64()
        != user.parse().ok()
    {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.soundcloud.other-profile"),
        ));
    }
    check_cancelled(cancelled)?;
    let url = format!("{API}/users/{user}/track_likes/{id}");
    let authorization = format!("OAuth {token}");
    let response = request(PROVIDER, Some(cancelled), Idempotency::Idempotent, || {
        if liked {
            agent
                .put(&url)
                .query("client_id", client_id)
                .header("Authorization", &authorization)
                .send_empty()
        } else {
            agent
                .delete(&url)
                .query("client_id", client_id)
                .header("Authorization", &authorization)
                .call()
        }
    })?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(http_error(PROVIDER, &response))
    }
}
