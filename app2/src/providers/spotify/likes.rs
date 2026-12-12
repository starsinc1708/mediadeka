use std::sync::atomic::AtomicBool;

use sha2::{Digest, Sha256};

use crate::providers::{
    Credentials, ErrorKind, Profile, ProviderError,
    likes::status,
    transport::{Flight, agent, check_cancelled, decode, invalid_response},
};

static CONTAINS_FLIGHT: Flight<ContainsKey, bool> =
    Flight::named(crate::telemetry::diagnostics::spotify_web("check_likes"));

#[derive(Clone, Eq, PartialEq)]
struct ContainsKey {
    profile: String,
    id: String,
    grant: [u8; 8],
}

fn contains_key(credentials: &Credentials, profile: &Profile, id: &str) -> ContainsKey {
    let grant = match credentials {
        Credentials::Spotify {
            client_id,
            refresh_token,
            ..
        } => {
            let mut digest = Sha256::new();
            digest.update(client_id.as_bytes());
            digest.update([0]);
            digest.update(refresh_token.as_bytes());
            let digest = digest.finalize();
            digest[..8].try_into().expect("eight digest bytes")
        }
        _ => [0; 8],
    };
    ContainsKey {
        profile: profile.id.clone(),
        id: id.to_owned(),
        grant,
    }
}

use super::{
    PROVIDER,
    collection::tracks,
    library_access_token,
    rate_limit::{LIBRARY, Step},
};

pub(in crate::providers) fn contains(
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<bool, ProviderError> {
    if tracks::enabled(credentials) {
        return tracks::contains(credentials, profile, id, cancelled);
    }
    let key = contains_key(credentials, profile, id);
    CONTAINS_FLIGHT.run(&key, Some(cancelled), || {
        let token = library_access_token(credentials, profile, cancelled)?;
        let agent = agent();
        let endpoint = super::api_url("/v1/me/library/contains");
        let uri = format!("spotify:track:{id}");
        let authorization = format!("Bearer {token}");
        let response = LIBRARY.call_retryable(Step::Library, cancelled, || {
            agent
                .get(&endpoint)
                .query("uris", &uri)
                .header("Authorization", &authorization)
                .call()
        })?;
        check_cancelled(cancelled)?;
        let marks: Vec<bool> = decode(PROVIDER, Ok(response))?;
        marks
            .first()
            .copied()
            .ok_or_else(|| invalid_response(PROVIDER))
    })
}

pub(in crate::providers) fn set(
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    liked: bool,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    if tracks::enabled(credentials) {
        return tracks::change(credentials, profile, &[id.to_owned()], liked, cancelled);
    }
    let token = library_access_token(credentials, profile, cancelled)?;
    let agent = agent();
    let endpoint = super::api_url("/v1/me/library");
    let uri = format!("spotify:track:{id}");
    let authorization = format!("Bearer {token}");
    let response = LIBRARY.call_retryable(Step::LikeWrite, cancelled, || {
        if liked {
            agent
                .put(&endpoint)
                .query("uris", &uri)
                .header("Authorization", &authorization)
                .send_empty()
        } else {
            agent
                .delete(&endpoint)
                .query("uris", &uri)
                .header("Authorization", &authorization)
                .call()
        }
    })?;
    // Once the server has replied to a write, report that result even if the
    // originating UI closed. The next read must see what happened remotely.
    status(PROVIDER, Ok(response)).map_err(|error| {
        if error.kind == ErrorKind::Rejected {
            ProviderError::new(
                error.kind,
                crate::tr!("provider.spotify.like-write-rejected"),
            )
        } else {
            error
        }
    })
}
