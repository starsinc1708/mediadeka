use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use crate::model::{
    ObjectKind,
    reference::{playlist_id, valid_id, valid_playlist_id},
};

use super::{
    Credentials, ErrorKind, Profile, ProviderError, ProviderId,
    collections::{self, Collection, CollectionKind, MAX_PAGES},
    jellyfin, soundcloud, spotify,
    transport::{
        Idempotency, agent, check_cancelled, fetch, fetch_once, invalid_response, request,
    },
    yandex, youtube,
};

pub(crate) struct Playlist {
    pub id: String,
    pub title: String,
}

pub(crate) fn writable(
    provider: ProviderId,
    credentials: &Credentials,
    profile: &Profile,
    cancelled: &AtomicBool,
) -> Result<Vec<Playlist>, ProviderError> {
    if provider == ProviderId::Spotify {
        return spotify_lists(credentials, profile, cancelled);
    }
    let session = if provider == ProviderId::YouTubeMusic {
        Some(youtube::restore(
            &mut credentials.clone(),
            profile,
            cancelled,
        )?)
    } else {
        None
    };
    let Collection::Playlists(cards) =
        collections::read(credentials, profile, CollectionKind::Playlists, cancelled)?
    else {
        return Err(invalid_response(provider));
    };
    let mut result = Vec::new();
    for card in cards {
        check_cancelled(cancelled)?;
        let Some(id) = playlist_id(provider, &card) else {
            continue;
        };
        let allowed = has_access(
            provider,
            session
                .as_ref()
                .map_or(credentials, |session| &session.credentials),
            profile,
            &id,
            cancelled,
        );
        if match allowed {
            Ok(allowed) => allowed,
            Err(error) if matches!(error.kind, ErrorKind::Rejected | ErrorKind::Unavailable) => {
                false
            }
            Err(error) => return Err(error),
        } {
            result.push(Playlist {
                id,
                title: card.title,
            });
        }
    }
    Ok(result)
}

fn spotify_lists(
    credentials: &Credentials,
    profile: &Profile,
    cancelled: &AtomicBool,
) -> Result<Vec<Playlist>, ProviderError> {
    let provider = ProviderId::Spotify;
    let token = spotify::library_access_token(credentials, profile, cancelled)?;
    let agent = agent();
    let mut result = Vec::new();
    for page in 0..MAX_PAGES {
        let data: Value = fetch(provider, Some(cancelled), || {
            agent
                .get(spotify::api_url("/v1/me/playlists"))
                .header("Authorization", format!("Bearer {token}"))
                .query("limit", "50")
                .query("offset", (page * 50).to_string())
                .call()
        })?;
        let rows = data["items"]
            .as_array()
            .ok_or_else(|| invalid_response(provider))?;
        for row in rows {
            let (Some(id), Some(title)) = (
                row["id"]
                    .as_str()
                    .filter(|id| valid_playlist_id(provider, id)),
                row["name"].as_str(),
            ) else {
                continue;
            };
            let writable = row["owner"]["id"].as_str() == Some(&profile.id)
                || (row["collaborative"] == true
                    && spotify_can_write(&agent, token, profile, id, cancelled)?);
            if writable {
                result.push(Playlist {
                    id: id.into(),
                    title: title.into(),
                });
            }
        }
        if rows.is_empty() || data["next"].is_null() {
            return Ok(result);
        }
    }
    Err(invalid_response(provider))
}

fn spotify_can_write(
    agent: &ureq::Agent,
    token: &str,
    profile: &Profile,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<bool, ProviderError> {
    let result: Result<Value, _> = fetch(ProviderId::Spotify, Some(cancelled), || {
        agent
            .get(spotify::api_url(&format!("/v1/playlists/{id}")))
            .header("Authorization", format!("Bearer {token}"))
            .query("fields", "owner(id),collaborative,items(total)")
            .call()
    });
    match result {
        Ok(data) => Ok(data["owner"]["id"].as_str() == Some(&profile.id)
            || (data["collaborative"] == true && data["items"]["total"].is_u64())),
        Err(error) if matches!(error.kind, ErrorKind::Rejected | ErrorKind::Unavailable) => {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

fn has_access(
    provider: ProviderId,
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<bool, ProviderError> {
    match (provider, credentials) {
        (ProviderId::YandexMusic, Credentials::YandexMusic { .. }) => {
            Ok(yandex_kind(&profile.id, id).is_some())
        }
        (ProviderId::SoundCloud, Credentials::SoundCloud { token, client_id }) => {
            if !soundcloud::valid_track_id(id) {
                return Ok(false);
            }
            let data = soundcloud::get_with_cancelled(
                &agent(),
                &format!("/playlists/{id}?show_tracks=false"),
                token,
                client_id,
                Some(cancelled),
            )?;
            Ok(data["is_album"] != true
                && data["user_id"]
                    .as_u64()
                    .or_else(|| data["user"]["id"].as_u64())
                    == profile.id.parse::<u64>().ok()
                && profile.id.parse::<u64>().is_ok())
        }
        (ProviderId::YouTubeMusic, Credentials::YouTubeMusic { .. }) => {
            youtube::playlist::writable(credentials, id, cancelled)
        }
        (
            ProviderId::Jellyfin,
            Credentials::Jellyfin {
                server,
                device,
                access_token,
            },
        ) => {
            let server = jellyfin::server(server)?;
            let user = jellyfin::profile_user(&server, &profile.id)?;
            let auth = jellyfin::auth(device, Some(access_token))?;
            let url = jellyfin::at(&server, &format!("Playlists/{id}/Users/{user}"));
            let data: Value = fetch(provider, Some(cancelled), || {
                agent()
                    .get(url.as_str())
                    .header("Authorization", &auth)
                    .call()
            })?;
            Ok(data["CanEdit"] == true || data["canEdit"] == true)
        }
        _ => Err(invalid_response(provider)),
    }
}

fn yandex_kind<'a>(user: &str, id: &'a str) -> Option<&'a str> {
    let (owner, kind) = id.split_once(':')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (owner == user && digits(owner) && digits(kind) && kind != "3").then_some(kind)
}

pub(crate) fn append(
    provider: ProviderId,
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    track: &str,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    if !valid_playlist_id(provider, id) || !valid_id(provider, ObjectKind::Track, track) {
        return Err(invalid_response(provider));
    }
    let agent = agent();
    let denied = || {
        ProviderError::new(
            ErrorKind::Rejected,
            "У этого профиля нет доступа на запись в плейлист.",
        )
    };
    match (provider, credentials) {
        (ProviderId::Spotify, Credentials::Spotify { .. }) => {
            let token = spotify::library_access_token(credentials, profile, cancelled)?;
            if !spotify_can_write(&agent, token, profile, id, cancelled)? {
                return Err(denied());
            }
            let _: Value = fetch_once(provider, Some(cancelled), || {
                agent
                    .post(spotify::api_url(&format!("/v1/playlists/{id}/items")))
                    .header("Authorization", format!("Bearer {token}"))
                    .send_json(json!({"uris":[format!("spotify:track:{track}")]}))
            })?;
        }
        (ProviderId::YandexMusic, Credentials::YandexMusic { access_token, .. }) => {
            let kind = yandex_kind(&profile.id, id).ok_or_else(denied)?;
            let path = format!("/users/{}/playlists/{kind}", profile.id);
            let playlist = yandex::get(&agent, &path, access_token, Some(cancelled))?;
            let revision = yandex::numeric_id(&playlist["result"]["revision"])
                .ok_or_else(|| invalid_response(provider))?;
            let (track, album) = match track.split_once(':') {
                Some((track, album)) => (track.to_owned(), album.to_owned()),
                None => {
                    let result = yandex::get(
                        &agent,
                        &format!("/tracks/{track}"),
                        access_token,
                        Some(cancelled),
                    )?;
                    let album = result["result"][0]["albums"]
                        .as_array()
                        .and_then(|albums| {
                            albums
                                .iter()
                                .find_map(|album| yandex::numeric_id(&album["id"]))
                        })
                        .ok_or_else(|| invalid_response(provider))?;
                    (track.to_owned(), album)
                }
            };
            let index = playlist["result"]["trackCount"]
                .as_u64()
                .unwrap_or_default();
            let diff = json!([{"op":"insert","at":index,"tracks":[{"id":track,"albumId":album}]}])
                .to_string();
            let data: Value = fetch_once(provider, Some(cancelled), || {
                agent
                    .post(yandex::api_endpoint(&format!("{path}/change-relative")))
                    .header("Authorization", format!("OAuth {access_token}"))
                    .send_form([("revision", revision.as_str()), ("diff", diff.as_str())])
            })?;
            if data["result"]["revision"].is_null() {
                return Err(invalid_response(provider));
            }
        }
        (ProviderId::SoundCloud, Credentials::SoundCloud { token, client_id }) => {
            let path = format!("/playlists/{id}");
            if !soundcloud::valid_track_id(id) || !soundcloud::valid_track_id(track) {
                return Err(invalid_response(provider));
            }
            let data =
                soundcloud::get_with_cancelled(&agent, &path, token, client_id, Some(cancelled))?;
            if data["is_album"] == true
                || data["user_id"]
                    .as_u64()
                    .or_else(|| data["user"]["id"].as_u64())
                    != profile.id.parse::<u64>().ok()
                || profile.id.parse::<u64>().is_err()
            {
                return Err(denied());
            }
            let tracks = data["tracks"]
                .as_array()
                .ok_or_else(|| invalid_response(provider))?;
            if data["track_count"].as_u64() != Some(tracks.len() as u64) {
                return Err(invalid_response(provider));
            }
            let mut tracks = tracks
                .iter()
                .map(|row| row["id"].as_u64().ok_or_else(|| invalid_response(provider)))
                .collect::<Result<Vec<_>, _>>()?;
            let track = track
                .parse::<u64>()
                .map_err(|_| invalid_response(provider))?;
            if !tracks.contains(&track) {
                tracks.push(track);
                let tracks = tracks.iter().map(|id| json!({"id":id})).collect::<Vec<_>>();
                let _: Value = fetch_once(provider, Some(cancelled), || {
                    agent
                        .put(format!("{}{path}", soundcloud::API))
                        .query("client_id", client_id)
                        .header("Authorization", format!("OAuth {token}"))
                        .send_json(json!({"playlist":{"tracks":tracks}}))
                })?;
            }
        }
        (ProviderId::YouTubeMusic, Credentials::YouTubeMusic { .. }) => {
            let credentials =
                youtube::restore(&mut credentials.clone(), profile, cancelled)?.credentials;
            if !youtube::playlist::writable(&credentials, id, cancelled)? {
                return Err(denied());
            }
            youtube::playlist::append(&credentials, id, track, cancelled)?;
        }
        (
            ProviderId::Jellyfin,
            Credentials::Jellyfin {
                server,
                device,
                access_token,
            },
        ) => {
            if !has_access(provider, credentials, profile, id, cancelled)? {
                return Err(denied());
            }
            let server = jellyfin::server(server)?;
            let user = jellyfin::profile_user(&server, &profile.id)?;
            let auth = jellyfin::auth(device, Some(access_token))?;
            let url = jellyfin::at(&server, &format!("Playlists/{id}/Items"));
            request(
                provider,
                Some(cancelled),
                Idempotency::NonIdempotent,
                || {
                    agent
                        .post(url.as_str())
                        .query("ids", track)
                        .query("userId", user)
                        .header("Authorization", &auth)
                        .send_empty()
                },
            )?;
        }
        _ => return Err(invalid_response(provider)),
    }
    Ok(())
}
