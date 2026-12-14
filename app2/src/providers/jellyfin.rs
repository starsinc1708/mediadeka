pub(super) mod catalog;
mod collection;
mod download;
pub(super) mod likes;
mod playlist;
#[cfg(all(test, windows))]
mod recovery_tests;
pub(crate) mod video;

use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use url::Url;

pub(super) use crate::model::reference::jellyfin_item_id as valid_item_id;

use super::{
    Credentials, ErrorKind, Home, HomeItem, HomeSection, HomeSectionStyle, LoginPrompt, Profile,
    ProviderError, ProviderId, Session, transport::*,
};

pub(super) use collection::read_collection;
pub(super) use download::original;
#[cfg(all(test, windows, feature = "capture"))]
pub(crate) use playlist::use_paging_fixture;
pub(super) use playlist::{playlist, track_stream};

const PROVIDER: ProviderId = ProviderId::Jellyfin;
const QUICK_INTERVAL: Duration = Duration::from_secs(3);

pub(super) fn server(input: &str) -> Result<Url, ProviderError> {
    let mut url = Url::parse(input.trim())
        .ok()
        .filter(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        })
        .ok_or_else(|| {
            ProviderError::new(
                ErrorKind::InvalidInput,
                crate::tr!("account.jellyfin-server-invalid"),
            )
        })?;
    if !url.path().ends_with('/') {
        url.path_segments_mut()
            .expect("hierarchical HTTP address")
            .push("");
    }
    Ok(url)
}

pub(super) fn at(server: &Url, endpoint: &str) -> Url {
    server.join(endpoint).expect("constant Jellyfin endpoint")
}

pub(super) fn auth(device: &str, token: Option<&str>) -> Result<String, ProviderError> {
    if !valid_token(device, 128) || token.is_some_and(|value| !valid_token(value, 2048)) {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.jellyfin.invalid-saved"),
        ));
    }
    let mut value = format!(
        "MediaBrowser Client=\"Mediadeka\", Device=\"Windows\", DeviceId=\"{device}\", Version=\"{}\"",
        env!("CARGO_PKG_VERSION")
    );
    if let Some(token) = token {
        value.push_str(&format!(", Token=\"{token}\""));
    }
    Ok(value)
}

pub fn sign_in(address: &str, username: &str, password: &str) -> Result<Session, ProviderError> {
    let server = server(address)?;
    let username = username.trim();
    if username.is_empty() || username.len() > 256 || password.len() > 1024 {
        return Err(ProviderError::new(
            ErrorKind::InvalidInput,
            crate::tr!("provider.jellyfin.username-required"),
        ));
    }
    let device = random()?;
    let header = auth(&device, None)?;
    let result: Value = fetch_once(PROVIDER, None, || {
        agent()
            .post(at(&server, "Users/AuthenticateByName").as_str())
            .header("Authorization", &header)
            .send_json(json!({"Username": username, "Pw": password}))
    })
    .map_err(|error| {
        if error.kind == ErrorKind::Expired {
            ProviderError::new(
                ErrorKind::Rejected,
                crate::tr!("provider.jellyfin.login-rejected"),
            )
        } else {
            error
        }
    })?;
    confirmed(server, device, &result, &AtomicBool::new(false))
}

pub fn quick_connect(
    address: &str,
    cancelled: &AtomicBool,
    prompt: impl Fn(LoginPrompt),
) -> Result<Session, ProviderError> {
    let server = server(address)?;
    let agent = agent();
    let device = random()?;
    let header = auth(&device, None)?;
    let started: Value = fetch_once(PROVIDER, Some(cancelled), || {
        agent
            .post(at(&server, "QuickConnect/Initiate").as_str())
            .header("Authorization", &header)
            .send_empty()
    })
    .map_err(|error| {
        if matches!(
            error.kind,
            ErrorKind::Rejected | ErrorKind::Unavailable | ErrorKind::Expired
        ) {
            ProviderError::new(
                ErrorKind::Unavailable,
                crate::trf!("provider.jellyfin.quick-connect", details = error.message),
            )
        } else {
            error
        }
    })?;
    let code = field(&started, "Code").ok_or_else(|| invalid_response(PROVIDER))?;
    let secret = field(&started, "Secret").ok_or_else(|| invalid_response(PROVIDER))?;
    check_cancelled(cancelled)?;
    prompt(LoginPrompt::Code {
        code,
        url: at(&server, "web/index.html#!/quickconnect").into(),
    });
    let deadline = Instant::now() + LOGIN_TIMEOUT;
    loop {
        wait(cancelled, QUICK_INTERVAL, deadline)?;
        let status: Value = fetch(PROVIDER, Some(cancelled), || {
            agent
                .get(at(&server, "QuickConnect/Connect").as_str())
                .header("Authorization", &header)
                .query("secret", &secret)
                .call()
        })?;
        if status["Authenticated"] == true {
            break;
        }
    }
    check_cancelled(cancelled)?;
    let result = fetch_once(PROVIDER, Some(cancelled), || {
        agent
            .post(at(&server, "Users/AuthenticateWithQuickConnect").as_str())
            .header("Authorization", &header)
            .send_json(json!({"Secret": &secret}))
    })?;
    confirmed(server, device, &result, cancelled)
}

fn confirmed(
    server: Url,
    device: String,
    result: &Value,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError> {
    let access_token = field(result, "AccessToken").ok_or_else(|| invalid_response(PROVIDER))?;
    let mut credentials = Credentials::Jellyfin {
        server: server.into(),
        device,
        access_token,
    };
    restore(&mut credentials, cancelled)
}

fn me(
    server: &Url,
    device: &str,
    token: &str,
    cancelled: Option<&AtomicBool>,
) -> Result<(String, String), ProviderError> {
    let header = auth(device, Some(token))?;
    let response = request(PROVIDER, cancelled, Idempotency::Idempotent, || {
        agent()
            .get(at(server, "Users/Me").as_str())
            .header("Authorization", &header)
            .call()
    })?;
    match response.status().as_u16() {
        401 => {
            // Jellyfin uses the same empty response after logout and for an unknown token.
            return Err(ProviderError::new(
                ErrorKind::Expired,
                crate::tr!("provider.jellyfin.saved-login-rejected"),
            ));
        }
        403 => {
            // A reverse proxy can forbid the request without validating the Jellyfin token.
            return Err(ProviderError::new(
                ErrorKind::Unavailable,
                crate::tr!("provider.jellyfin.profile-forbidden"),
            ));
        }
        _ => {}
    }
    let result: Value = decode(PROVIDER, Ok(response)).map_err(|error| {
        if error.kind == ErrorKind::InvalidResponse {
            profile_unavailable()
        } else {
            error
        }
    })?;
    let id = field(&result, "Id")
        .filter(|id| valid_item_id(id))
        .ok_or_else(profile_unavailable)?;
    let name = field(&result, "Name").ok_or_else(profile_unavailable)?;
    if cancelled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err(ProviderError::new(
            ErrorKind::Cancelled,
            crate::tr!("provider.jellyfin.cancelled"),
        ));
    }
    Ok((id, name))
}

fn profile_unavailable() -> ProviderError {
    ProviderError::new(
        ErrorKind::Unavailable,
        crate::tr!("provider.jellyfin.profile-unavailable"),
    )
}

pub fn restore(
    credentials: &mut Credentials,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError> {
    let Credentials::Jellyfin {
        server: address,
        device,
        access_token,
    } = &*credentials
    else {
        unreachable!()
    };
    let server = server(address)?;
    let (id, name) = me(&server, device, access_token, Some(cancelled))?;
    let id = format!("{server}#{id}");
    Ok(Session::new(Profile { id, name }, credentials.clone()))
}

pub(super) fn home(
    address: &str,
    device: &str,
    token: &str,
    profile_id: &str,
    cancelled: &AtomicBool,
) -> Result<Home, ProviderError> {
    check_cancelled(cancelled)?;
    let server = server(address)?;
    let user = profile_user(&server, profile_id)?;
    let header = auth(device, Some(token))?;
    let agent = agent();
    let (audio, playlists) = std::thread::scope(|scope| {
        let audio =
            scope.spawn(|| home_items(&agent, &server, &header, user, "Audio", Some(cancelled)));
        let playlists =
            scope.spawn(|| home_items(&agent, &server, &header, user, "Playlist", Some(cancelled)));
        (
            audio
                .join()
                .unwrap_or_else(|_| Err(super::worker_stopped())),
            playlists
                .join()
                .unwrap_or_else(|_| Err(super::worker_stopped())),
        )
    });
    let title =
        crate::localization::text_for(crate::localization::Locale::Russian, "home.jellyfin-recent");
    let mut items = audio?;
    let mut sections = Vec::new();
    let playlists = playlists.unwrap_or_default();
    if !playlists.is_empty() {
        if !items.is_empty() {
            sections.push(HomeSection {
                title: title.into(),
                len: items.len(),
                ..Default::default()
            });
        }
        sections.push(HomeSection {
            title: crate::localization::text_for(
                crate::localization::Locale::Russian,
                "home.jellyfin-playlists",
            )
            .into(),
            start: items.len(),
            len: playlists.len(),
            style: HomeSectionStyle::Collections,
            ..Default::default()
        });
        items.extend(playlists);
    }
    Ok(Home {
        title: title.into(),
        items,
        sections,
    })
}

pub(super) fn profile_user<'a>(
    server: &Url,
    profile_id: &'a str,
) -> Result<&'a str, ProviderError> {
    profile_id
        .split_once('#')
        .filter(|(address, id)| *address == server.as_str() && valid_item_id(id))
        .map(|(_, id)| id)
        .ok_or_else(|| invalid_response(PROVIDER))
}

pub(super) fn catalog_profile(profile: &str) -> Option<(Url, &str)> {
    let (address, user) = profile.split_once('#')?;
    let address = server(address).ok()?;
    valid_item_id(user).then_some((address, user))
}

fn home_items(
    agent: &ureq::Agent,
    server: &Url,
    header: &str,
    user: &str,
    kind: &str,
    cancelled: Option<&AtomicBool>,
) -> Result<Vec<HomeItem>, ProviderError> {
    let value: Value = fetch(PROVIDER, cancelled, || {
        let mut request = agent
            .get(at(server, "Items").as_str())
            .header("Authorization", header)
            .query("UserId", user)
            .query("Recursive", "true")
            .query("IncludeItemTypes", kind)
            .query("SortBy", "DateCreated")
            .query("SortOrder", "Descending")
            .query("Limit", HOME_LIMIT.to_string());
        if kind == "Playlist" {
            request = request.query("MediaType", "Audio");
        }
        request.call()
    })?;
    Ok(value["Items"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?
        .iter()
        .filter_map(|row| {
            let id = field(row, "Id").filter(|id| valid_item_id(id))?;
            let is_playlist = kind == "Playlist";
            Some(HomeItem {
                id: if is_playlist {
                    format!("playlist:{id}")
                } else {
                    id.clone()
                },
                title: field(row, "Name")?,
                subtitle: if is_playlist {
                    "Плейлист".into()
                } else {
                    row["Artists"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                },
                url: is_playlist.then(|| playlist::link(server, &id)),
                artwork: None,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, ErrorKind as IoErrorKind, Write},
        net::{TcpListener, TcpStream},
        thread,
    };

    use super::*;

    #[test]
    fn preserves_server_subpath_and_rejects_embedded_credentials() {
        assert_eq!(
            at(&server("https://example.com/media").unwrap(), "Users/Me").as_str(),
            "https://example.com/media/Users/Me"
        );
        assert!(server("https://user:pass@example.com/media").is_err());
        assert!(server("https://example.com/media?other=1").is_err());
    }

    #[test]
    fn jellyfin_home_reuses_confirmed_user_for_both_catalog_requests() {
        const USER: &str = "9a94ac325cdf47c08cb748b21ab8817c";
        const PROFILE_PATH: &str = "/jellyfin/Users/Me";
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = format!("http://{}/jellyfin/", listener.local_addr().unwrap());
        let requests = thread::scope(|scope| {
            let server = scope.spawn(move || {
                (0..3)
                    .map(|_| {
                        let mut stream = accept(&listener);
                        let target = request_target(&mut stream);
                        let body = if target == PROFILE_PATH {
                            json!({"Id": USER, "Name": "Listener"})
                        } else {
                            json!({"Items": []})
                        }
                        .to_string();
                        write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .unwrap();
                        target
                    })
                    .collect::<Vec<_>>()
            });
            let mut credentials = Credentials::Jellyfin {
                server: address.clone(),
                device: "fixture-device".into(),
                access_token: "fixture-token".into(),
            };
            let restored = restore(&mut credentials, &AtomicBool::new(false)).unwrap();
            let home = super::super::home(&restored, &AtomicBool::new(false)).unwrap();
            assert!(home.items.is_empty());
            server.join().unwrap()
        });
        assert_eq!(requests[0], PROFILE_PATH);
        let mut kinds = Vec::new();
        for target in &requests[1..] {
            let url = Url::parse(&address).unwrap().join(target).unwrap();
            assert_eq!(url.path(), "/jellyfin/Items");
            let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
            assert_eq!(query["UserId"], USER);
            kinds.push(query["IncludeItemTypes"].to_string());
        }
        kinds.sort_unstable();
        assert_eq!(kinds, ["Audio", "Playlist"]);
    }

    #[test]
    fn a_stream_token_is_not_exposed_in_the_url_on_windows() {
        let cancelled = AtomicBool::new(false);
        let stream = track_stream(
            "http://127.0.0.1:1/",
            "fixture-device",
            "fixture-token",
            "29ef048cedd44ff8b81c413058f60d00",
            &cancelled,
        )
        .unwrap();
        #[cfg(windows)]
        {
            assert!(!stream.url.contains("api_key"), "{}", stream.url);
            assert_eq!(
                stream.headers,
                [(
                    "Authorization".into(),
                    "MediaBrowser Token=\"fixture-token\"".into()
                )]
            );
        }
        #[cfg(not(windows))]
        {
            assert!(stream.url.contains("api_key=fixture-token"));
            assert!(stream.headers.is_empty());
        }
        cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        let error = track_stream(
            "http://127.0.0.1:1/",
            "fixture-device",
            "fixture-token",
            "29ef048cedd44ff8b81c413058f60d00",
            &cancelled,
        )
        .err()
        .expect("a cancelled stream request must fail");
        assert_eq!(error.kind, ErrorKind::Cancelled);
    }

    #[test]
    fn jellyfin_profile_denial_does_not_confuse_an_invalid_token_with_a_server_failure() {
        for (status, expected) in [
            ("401 Unauthorized", ErrorKind::Expired),
            ("403 Forbidden", ErrorKind::Unavailable),
            ("503 Service Unavailable", ErrorKind::Network),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = format!("http://{}/", listener.local_addr().unwrap());
            thread::scope(|scope| {
                let probe = scope.spawn(move || {
                    let mut stream = accept(&listener);
                    assert_eq!(request_target(&mut stream), "/Users/Me");
                    write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                });
                let mut credentials = Credentials::Jellyfin {
                    server: address,
                    device: "fixture-device".into(),
                    access_token: "fixture-token".into(),
                };
                let restored = restore(&mut credentials, &AtomicBool::new(false));
                assert!(matches!(restored, Err(error) if error.kind == expected));
                probe.join().unwrap();
            });
        }
    }

    fn accept(listener: &TcpListener) -> TcpStream {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match listener.accept() {
                Ok((stream, _)) => return stream,
                Err(error) if error.kind() == IoErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "Jellyfin request did not arrive");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("Jellyfin listener: {error}"),
            }
        }
    }

    fn request_target(stream: &mut TcpStream) -> String {
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let target = line.split_whitespace().nth(1).unwrap().to_owned();
        loop {
            line.clear();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                return target;
            }
        }
    }
}
