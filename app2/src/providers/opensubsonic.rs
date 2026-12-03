mod catalog;
#[cfg(test)]
mod tests;

use std::{io, sync::atomic::AtomicBool, time::Duration};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use md5::{Digest, Md5};
use serde_json::Value;
use sha2::Sha256;
use ureq::{
    Body,
    http::{Response, StatusCode, header},
};
use url::{Host, Url};

use crate::model::{ObjectKind, reference::valid_id};

use super::{
    Credentials, ErrorKind, OpenSubsonicAuth, Profile, ProviderError, ProviderId, Session,
    transport::{self, Idempotency, check_cancelled, field, invalid_response},
};

pub(super) use catalog::{home, playlist, read, read_bound_song, read_collection, search};

const PROVIDER: ProviderId = ProviderId::OpenSubsonic;
const API_VERSION: &str = "1.16.1";
const CLIENT: &str = "Mediadeka";
const MAX_SECRET_LENGTH: usize = 4096;

pub(super) fn sign_in(
    address: &str,
    username: &str,
    auth: OpenSubsonicAuth,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError> {
    let result = confirm(Client::new(address, username.trim(), auth)?, cancelled);
    result.map_err(|mut error| {
        if error.kind == ErrorKind::Expired {
            error.kind = ErrorKind::Rejected;
        }
        error
    })
}

pub(super) fn restore(
    credentials: &Credentials,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError> {
    let client = Client::from_credentials(credentials)?;
    let expected_user = client.username.clone();
    let session = confirm(client, cancelled)?;
    if session.profile.name != expected_user {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            "Учётные данные OpenSubsonic относятся к другому пользователю.",
        ));
    }
    Ok(session)
}

fn confirm(client: Client, cancelled: &AtomicBool) -> Result<Session, ProviderError> {
    let username = match &client.auth {
        OpenSubsonicAuth::Password { .. } => client.confirm_user(cancelled)?,
        OpenSubsonicAuth::ApiKey { .. } => {
            let data = client
                .json("tokenInfo", &[], RequestKind::Login, cancelled)
                .map_err(|error| {
                    if error.kind == ErrorKind::Unavailable {
                        ProviderError::new(
                            ErrorKind::Unavailable,
                            "Сервер не подтвердил владельца API-ключа. Подключитесь по паролю.",
                        )
                    } else {
                        error
                    }
                })?;
            field(&data["tokenInfo"], "username")
                .filter(|name| valid_username(name))
                .ok_or_else(|| invalid_response(PROVIDER))?
        }
    };
    check_cancelled(cancelled)?;
    let server = client.server.to_string();
    let profile = Profile {
        id: profile_id(&server, &username),
        name: username.clone(),
    };
    Ok(Session::new(
        profile,
        Credentials::OpenSubsonic {
            server,
            username,
            auth: client.auth,
        },
    ))
}

fn profile_id(server: &str, username: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(server.as_bytes());
    digest.update([0]);
    digest.update(username.as_bytes());
    format!("{:x}", digest.finalize())
}

pub(super) fn canonical_server(credentials: &Credentials) -> Result<Url, ProviderError> {
    let Credentials::OpenSubsonic {
        server: address, ..
    } = credentials
    else {
        return Err(super::catalog::missing_access(PROVIDER));
    };
    server(address)
}

fn server(address: &str) -> Result<Url, ProviderError> {
    let input = address.trim();
    let invalid = || {
        ProviderError::new(
            ErrorKind::InvalidInput,
            "Укажите адрес HTTPS или локальный HTTP-адрес сервера OpenSubsonic.",
        )
    };
    if input.len() > 2048 || input.chars().any(char::is_control) || input.contains('\\') {
        return Err(invalid());
    }
    let mut url = Url::parse(input).map_err(|_| invalid())?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.has_host()
        || (url.scheme() != "https" && !(url.scheme() == "http" && private_host(&url)))
    {
        return Err(invalid());
    }
    let base_path = url.path().trim_end_matches('/');
    if base_path != url.path() {
        let base_path = base_path.to_owned();
        url.set_path(&base_path);
    }
    Ok(url)
}

fn private_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain("localhost" | "localhost.")) => true,
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback()
                || ip.is_unique_local()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|ip| ip.is_loopback() || ip.is_private())
        }
        _ => false,
    }
}

fn valid_username(username: &str) -> bool {
    !username.is_empty() && username.len() <= 512 && !username.chars().any(char::is_control)
}

#[derive(Clone)]
struct Client {
    server: Url,
    username: String,
    auth: OpenSubsonicAuth,
}

#[derive(Clone, Copy)]
enum RequestKind<'a> {
    Login,
    Read,
    BoundRead(&'a dyn Fn() -> bool),
    Stream {
        range: Option<&'a str>,
        has_access: &'a dyn Fn() -> bool,
    },
}

impl Client {
    fn new(address: &str, username: &str, auth: OpenSubsonicAuth) -> Result<Self, ProviderError> {
        let server = server(address)?;
        let valid = match &auth {
            OpenSubsonicAuth::Password { password } => {
                valid_username(username)
                    && !password.is_empty()
                    && password.len() <= MAX_SECRET_LENGTH
            }
            OpenSubsonicAuth::ApiKey { key } => {
                !key.is_empty()
                    && key.len() <= MAX_SECRET_LENGTH
                    && !key
                        .chars()
                        .any(|character| character.is_whitespace() || character.is_control())
            }
        };
        if !valid {
            return Err(ProviderError::new(
                ErrorKind::InvalidInput,
                "Заполните данные для входа в OpenSubsonic.",
            ));
        }
        Ok(Self {
            server,
            username: username.to_owned(),
            auth,
        })
    }

    fn from_credentials(credentials: &Credentials) -> Result<Self, ProviderError> {
        let Credentials::OpenSubsonic {
            server,
            username,
            auth,
        } = credentials
        else {
            return Err(super::catalog::missing_access(PROVIDER));
        };
        Self::new(server, username, auth.clone())
    }

    fn confirm_user(&self, cancelled: &AtomicBool) -> Result<String, ProviderError> {
        let data = self.json(
            "getUser",
            &[("username", self.username.as_str())],
            RequestKind::Login,
            cancelled,
        )?;
        field(&data["user"], "username")
            .filter(|name| valid_username(name))
            .ok_or_else(|| invalid_response(PROVIDER))
    }

    fn read(
        &self,
        endpoint: &str,
        parameters: &[(&str, &str)],
        cancelled: &AtomicBool,
    ) -> Result<Value, ProviderError> {
        self.json(endpoint, parameters, RequestKind::Read, cancelled)
    }

    fn json(
        &self,
        endpoint: &str,
        parameters: &[(&str, &str)],
        kind: RequestKind<'_>,
        cancelled: &AtomicBool,
    ) -> Result<Value, ProviderError> {
        let response = self.post(endpoint, parameters, kind, cancelled)?;
        let json = decode_json(response);
        check_cancelled(cancelled)?;
        json
    }

    fn post(
        &self,
        endpoint: &str,
        parameters: &[(&str, &str)],
        kind: RequestKind<'_>,
        cancelled: &AtomicBool,
    ) -> Result<Response<Body>, ProviderError> {
        check_cancelled(cancelled)?;
        let mut url = self.server.clone();
        url.path_segments_mut()
            .expect("validated HTTP URL")
            .pop_if_empty()
            .push("rest")
            .push(&format!("{endpoint}.view"));
        let agent = transport::agent();
        let send = || {
            let config = agent.post(url.as_str()).config().proxy(None);
            let mut request = match kind {
                RequestKind::Stream { .. } => config
                    .timeout_global(None)
                    .timeout_recv_response(Some(Duration::from_secs(12)))
                    .timeout_per_read(Some(Duration::from_secs(5)))
                    .build(),
                _ => config.build(),
            };
            if let RequestKind::Stream {
                range: Some(range), ..
            } = kind
            {
                request = request.header(header::RANGE, range);
            }
            let mut form = vec![("v", API_VERSION), ("c", CLIENT), ("f", "json")];
            form.extend_from_slice(parameters);
            let (salt, token);
            match &self.auth {
                OpenSubsonicAuth::Password { password } => {
                    let mut random = [0_u8; 16];
                    getrandom::fill(&mut random)
                        .map_err(|_| ureq::Error::Io(io::Error::other("salt unavailable")))?;
                    salt = URL_SAFE_NO_PAD.encode(random);
                    let mut digest = Md5::new();
                    digest.update(password.as_bytes());
                    digest.update(salt.as_bytes());
                    token = format!("{:x}", digest.finalize());
                    form.extend([("u", self.username.as_str()), ("s", &salt), ("t", &token)]);
                }
                OpenSubsonicAuth::ApiKey { key } => form.push(("apiKey", key)),
            }
            request
                .header(header::ACCEPT_ENCODING, "identity")
                .send_form(form)
        };
        let outcome = match kind {
            RequestKind::Login => {
                transport::request(PROVIDER, Some(cancelled), Idempotency::NonIdempotent, send)
            }
            RequestKind::Read => {
                transport::request(PROVIDER, Some(cancelled), Idempotency::Idempotent, send)
            }
            RequestKind::BoundRead(has_access) => transport::request_checked(
                PROVIDER,
                cancelled,
                || {
                    if has_access() {
                        Ok(())
                    } else {
                        Err(super::catalog::missing_access(PROVIDER))
                    }
                },
                send,
            ),
            RequestKind::Stream { has_access, .. } => transport::with_budget(
                PROVIDER,
                transport::current_priority(),
                Some(cancelled),
                || {
                    if !has_access() {
                        return Err(super::catalog::missing_access(PROVIDER));
                    }
                    check_cancelled(cancelled)?;
                    send().map_err(|error| transport::network(PROVIDER, error))
                },
            )?,
        };
        check_cancelled(cancelled)?;
        outcome
    }
}

fn decode_json(response: Response<Body>) -> Result<Value, ProviderError> {
    let mut data: Value = transport::decode(PROVIDER, Ok(response))?;
    let payload = data
        .get_mut("subsonic-response")
        .map(Value::take)
        .ok_or_else(|| invalid_response(PROVIDER))?;
    match payload["status"].as_str() {
        Some("ok") => Ok(payload),
        Some("failed") => Err(api_error(&payload["error"])),
        _ => Err(invalid_response(PROVIDER)),
    }
}

fn api_error(error: &Value) -> ProviderError {
    let Some(code) = error["code"].as_u64() else {
        return invalid_response(PROVIDER);
    };
    let kind = match code {
        40 | 44 => ErrorKind::Expired,
        41..=43 | 50 => ErrorKind::Rejected,
        _ => ErrorKind::Unavailable,
    };
    ProviderError::new(kind, format!("OpenSubsonic вернул ошибку API {code}."))
}

#[derive(Clone)]
pub(crate) struct OpenSubsonicStream {
    client: Client,
    id: String,
}

pub(super) fn prepare_stream(
    credentials: &Credentials,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<OpenSubsonicStream, ProviderError> {
    check_cancelled(cancelled)?;
    if !valid_id(PROVIDER, ObjectKind::Track, id) {
        return Err(super::catalog::invalid_id(PROVIDER));
    }
    Ok(OpenSubsonicStream {
        client: Client::from_credentials(credentials)?,
        id: id.to_owned(),
    })
}

impl OpenSubsonicStream {
    pub(crate) fn request(
        &self,
        range: Option<&str>,
        cancelled: &AtomicBool,
        has_access: impl Fn() -> bool,
    ) -> Result<Response<Body>, ProviderError> {
        let response = self.client.post(
            "stream",
            &[("id", self.id.as_str()), ("format", "raw")],
            RequestKind::Stream {
                range,
                has_access: &has_access,
            },
            cancelled,
        )?;
        match response.status() {
            StatusCode::RANGE_NOT_SATISFIABLE => return Ok(response),
            StatusCode::OK | StatusCode::PARTIAL_CONTENT => {}
            _ => return Err(transport::http_error(PROVIDER, &response)),
        }
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if content_type == "application/json" {
            let result = decode_json(response);
            check_cancelled(cancelled)?;
            return result.and_then(|_| Err(invalid_response(PROVIDER)));
        }
        if (content_type.starts_with("audio/") && !content_type.contains("mpegurl"))
            || matches!(
                content_type.as_str(),
                "application/octet-stream" | "application/ogg" | "video/mp4"
            )
        {
            return Ok(response);
        }
        Err(invalid_response(PROVIDER))
    }
}
