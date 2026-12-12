use std::time::Duration;

use http_body_util::{BodyExt, Limited};
use librespot_core::Session;
use tokio::time::timeout;
use ureq::http::{Method, Request as HttpRequest, StatusCode, header};

use super::{
    PROVIDER, collection, playlist,
    rate_limit::{self, Step},
};
use crate::providers::{ErrorKind, ProviderError, transport::invalid_response};

pub(super) enum Request<'a> {
    Collection {
        path: &'a str,
        payload: &'a [u8],
        write: bool,
    },
    Playlist {
        path: &'a str,
        payload: Option<&'a [u8]>,
    },
    Permission {
        id: &'a str,
        payload: Option<&'a [u8]>,
    },
    Image(&'a [u8]),
}

pub(super) async fn request(
    session: &Session,
    request: Request<'_>,
) -> Result<Vec<u8>, ProviderError> {
    let cooldown = rate_limit::native(&session.username());
    cooldown.check_native()?;
    let collection = matches!(request, Request::Collection { .. });
    let like = matches!(request, Request::Collection { write: true, .. });
    let service_error = |error| {
        if !collection {
            return playlist::service_error(error);
        }
        super::service_error(
            error,
            super::ServiceFailure {
                unavailable: if like {
                    crate::tr!("provider.spotify.like-write-rejected")
                } else {
                    crate::tr!("provider.spotify.collection-unavailable")
                },
                limited: crate::tr!("provider.spotify.collection-rate-limited"),
                other: crate::tr!("provider.spotify.collection-read-error"),
            },
        )
    };
    let sp = session.spclient();
    let (method, url, content_type, accept, payload) = match request {
        Request::Permission { id, payload } => (
            if payload.is_some() {
                Method::POST
            } else {
                Method::GET
            },
            format!(
                "{}/playlist-permission/v1/playlist/{id}/permission/base",
                sp.base_url().await.map_err(service_error)?
            ),
            "application/json",
            "application/json",
            payload.unwrap_or_default(),
        ),
        Request::Image(jpeg) => (
            Method::POST,
            "https://image-upload.spotify.com/v4/playlist".to_owned(),
            "image/jpeg",
            "application/json",
            jpeg,
        ),
        Request::Collection { path, payload, .. } => (
            Method::POST,
            format!("{}{path}", sp.base_url().await.map_err(service_error)?),
            collection::CONTENT,
            collection::CONTENT,
            payload,
        ),
        Request::Playlist { path, payload } => {
            let mime = "application/x-protobuf";
            (
                if payload.is_some() {
                    Method::POST
                } else {
                    Method::GET
                },
                format!("{}{path}", sp.base_url().await.map_err(service_error)?),
                mime,
                mime,
                payload.unwrap_or_default(),
            )
        }
    };
    let token = session.login5().auth_token().await.map_err(service_error)?;
    let mut builder = HttpRequest::builder()
        .method(method)
        .uri(url)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT, accept)
        .header(
            header::AUTHORIZATION,
            format!("{} {}", token.token_type, token.access_token),
        );
    if let Ok(Ok(token)) = timeout(Duration::from_secs(4), sp.client_token()).await {
        builder = builder.header(librespot_core::spclient::CLIENT_TOKEN, token);
    }
    if matches!(
        request,
        Request::Playlist {
            payload: Some(_),
            ..
        }
    ) {
        let connection = session.connection_id();
        if !connection.is_empty() {
            builder = builder.header("x-spotify-connection-id", connection);
        }
    }
    let request = builder
        .body(payload.to_vec().into())
        .map_err(|_| invalid_response(PROVIDER))?;
    cooldown.check_native()?;
    let response = session
        .http_client()
        .request_fut(request)
        .map_err(service_error)?
        .await
        .map_err(|e| service_error(e.into()))?;
    let (head, body) = response.into_parts();
    let status = head.status;
    if !status.is_success() {
        let step = if like { Step::LikeWrite } else { Step::Library };
        if let Some(limit) = cooldown.record_native_headers(step, status, &head.headers) {
            let quota = status == StatusCode::TOO_MANY_REQUESTS
                && timeout(
                    Duration::from_secs(2),
                    Limited::new(body, 64 * 1024).collect(),
                )
                .await
                .ok()
                .and_then(Result::ok)
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b.to_bytes()).ok())
                .is_some_and(|body| body["error"]["reason"].as_str() == Some("QUOTA_EXCEEDED"));
            return Err(cooldown.finish_native_limit(limit, quota));
        }
        return Err(match status.as_u16() {
            401 => ProviderError::new(ErrorKind::Expired, crate::tr!("provider.spotify.reconnect")),
            403 | 404 => ProviderError::new(
                ErrorKind::Rejected,
                if collection {
                    crate::tr!("provider.spotify.collection-unavailable")
                } else {
                    crate::tr!("provider.spotify.playlist-unavailable")
                },
            ),
            409 | 412 if !collection => playlist::conflict(),
            400 | 413 | 415 | 422 if !collection => {
                crate::providers::transfer::invalid_input(PROVIDER)
            }
            _ => ProviderError::new(
                ErrorKind::Network,
                if collection {
                    crate::tr!("provider.spotify.collection-read-error")
                } else {
                    crate::tr!("provider.spotify.playlist-read-error")
                },
            ),
        });
    }
    if like {
        return Ok(Vec::new());
    }
    let bytes = Limited::new(body, 4 * 1024 * 1024)
        .collect()
        .await
        .map_err(|_| invalid_response(PROVIDER))?
        .to_bytes();
    Ok(bytes.to_vec())
}
