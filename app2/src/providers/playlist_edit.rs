use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use crate::model::{
    Media, ObjectKind,
    reference::{playlist_id, valid_id, valid_playlist_id, yandex_track_id},
};

use super::{
    Credentials, ErrorKind, Profile, ProviderError, ProviderId,
    collections::{self, Collection, CollectionKind},
    jellyfin, spotify,
    transport::{
        Idempotency, agent, check_cancelled, fetch, fetch_once, http_error, invalid_response,
        request,
    },
    yandex, youtube,
};

pub(crate) struct Playlist {
    pub id: String,
    pub title: String,
}

pub(crate) fn supports_append(provider: ProviderId) -> bool {
    provider.capabilities().playlist_append
}

pub(crate) fn writable(
    provider: ProviderId,
    credentials: &Credentials,
    profile: &Profile,
    cancelled: &AtomicBool,
) -> Result<Vec<Playlist>, ProviderError> {
    if !supports_append(provider) {
        return Ok(Vec::new());
    }
    if provider == ProviderId::Spotify {
        return spotify::PlaylistAdapter::new(credentials, profile, cancelled)
            .writable()
            .map(|cards| {
                cards
                    .into_iter()
                    .map(|card| Playlist {
                        id: card.id,
                        title: card.title,
                    })
                    .collect()
            });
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

pub(super) fn yandex_kind<'a>(user: &str, id: &'a str) -> Option<&'a str> {
    let (owner, kind) = id.split_once(':')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (owner == user && digits(owner) && digits(kind) && kind != "3").then_some(kind)
}

pub(crate) fn present(
    provider: ProviderId,
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<std::collections::BTreeSet<String>, ProviderError> {
    if provider == ProviderId::Spotify && !spotify::PlaylistAdapter::native(credentials) {
        return spotify::PlaylistAdapter::new(credentials, profile, cancelled)
            .read(id)
            .map(|list| list.tracks.into_iter().filter_map(|row| row.id).collect());
    }
    let playlist = super::playlists::read_playlist(provider, Some(credentials), id, cancelled)?;
    Ok(playlist
        .tracks
        .into_iter()
        .flat_map(|track| {
            let media = match track.media {
                Some(Media::Provider {
                    provider: source,
                    id,
                }) if provider == source => Some(id),
                _ => None,
            };
            std::iter::once(track.id).chain(media)
        })
        .filter(|id| valid_id(provider, ObjectKind::Track, id))
        .map(|id| membership_id(provider, &id))
        .collect())
}

pub(crate) fn membership_id(provider: ProviderId, id: &str) -> String {
    if provider == ProviderId::YandexMusic {
        return yandex_track_id(id).to_owned();
    }
    id.to_owned()
}

pub(crate) fn verify_writable(
    provider: ProviderId,
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    check_cancelled(cancelled)?;
    let allowed = match provider {
        ProviderId::Spotify => {
            return spotify::PlaylistAdapter::new(credentials, profile, cancelled)
                .verify_writable(id);
        }
        ProviderId::YouTubeMusic => {
            let session = youtube::restore(&mut credentials.clone(), profile, cancelled)?;
            has_access(provider, &session.credentials, profile, id, cancelled)?
        }
        _ => has_access(provider, credentials, profile, id, cancelled)?,
    };
    allowed.then_some(()).ok_or_else(write_denied)
}

pub(super) fn write_denied() -> ProviderError {
    ProviderError::new(
        ErrorKind::Rejected,
        crate::tr!("provider.playlist.write-forbidden"),
    )
}

#[cfg(test)]
pub(crate) fn append(
    provider: ProviderId,
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    track: &str,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    append_guarded(provider, credentials, profile, id, track, cancelled, || {
        Ok(())
    })
}

pub(crate) fn append_guarded(
    provider: ProviderId,
    credentials: &Credentials,
    profile: &Profile,
    id: &str,
    track: &str,
    cancelled: &AtomicBool,
    verify_binding: impl Fn() -> Result<(), ProviderError>,
) -> Result<(), ProviderError> {
    if !supports_append(provider) {
        return Err(ProviderError::new(
            ErrorKind::Rejected,
            crate::tr!("provider.playlist.creation-unsupported"),
        ));
    }
    if !valid_playlist_id(provider, id) || !valid_id(provider, ObjectKind::Track, track) {
        return Err(invalid_response(provider));
    }
    verify_binding()?;
    let agent = agent();
    match (provider, credentials) {
        (ProviderId::Spotify, Credentials::Spotify { .. }) => {
            return spotify::PlaylistAdapter::new(credentials, profile, cancelled).append_missing(
                id,
                &[track.to_owned()],
                verify_binding,
            );
        }
        (ProviderId::YandexMusic, Credentials::YandexMusic { access_token, .. }) => {
            let kind = yandex_kind(&profile.id, id).ok_or_else(write_denied)?;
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
            verify_binding()?;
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
        (ProviderId::YouTubeMusic, Credentials::YouTubeMusic { .. }) => {
            let credentials =
                youtube::restore(&mut credentials.clone(), profile, cancelled)?.credentials;
            if !youtube::playlist::writable(&credentials, id, cancelled)? {
                return Err(write_denied());
            }
            verify_binding()?;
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
                return Err(write_denied());
            }
            let server = jellyfin::server(server)?;
            let user = jellyfin::profile_user(&server, &profile.id)?;
            let auth = jellyfin::auth(device, Some(access_token))?;
            let url = jellyfin::at(&server, &format!("Playlists/{id}/Items"));
            verify_binding()?;
            let response = request(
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
            if !response.status().is_success() {
                return Err(http_error(provider, &response));
            }
        }
        _ => return Err(invalid_response(provider)),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };

    use super::*;

    #[test]
    fn jellyfin_append_reports_a_server_error() {
        const USER: &str = "0123456789abcdef0123456789abcdef";
        const PLAYLIST: &str = "11111111111111111111111111111111";
        const TRACK: &str = "22222222222222222222222222222222";

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        let profile = Profile {
            id: format!("{address}#{USER}"),
            name: "Listener".into(),
        };
        let credentials = Credentials::Jellyfin {
            server: address.clone(),
            device: "fixture".into(),
            access_token: "fixture".into(),
        };
        let script = thread::spawn(move || {
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                let (status, body) = if request.starts_with("GET ") {
                    ("200 OK", r#"{"CanEdit":true}"#)
                } else {
                    ("500 Internal Server Error", "{}")
                };
                let mut stream = stream;
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });

        let error = append(
            ProviderId::Jellyfin,
            &credentials,
            &profile,
            PLAYLIST,
            TRACK,
            &AtomicBool::new(false),
        )
        .unwrap_err();

        assert_eq!(error.kind, ErrorKind::Network);
        assert!(error.message.contains("500"));
        script.join().unwrap();
    }

    #[test]
    fn soundcloud_is_read_only_for_playlists() {
        let provider = ProviderId::SoundCloud;
        let credentials = Credentials::SoundCloud {
            token: "token".into(),
            client_id: "client".into(),
        };
        let profile = Profile {
            id: "1".into(),
            name: "Listener".into(),
        };
        let cancelled = AtomicBool::new(false);

        assert!(!supports_append(provider));
        assert!(
            writable(provider, &credentials, &profile, &cancelled)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            append(provider, &credentials, &profile, "2", "3", &cancelled),
            Err(error) if error.kind == ErrorKind::Rejected
        ));
    }
}
