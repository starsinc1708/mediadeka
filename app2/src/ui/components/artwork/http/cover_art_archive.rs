use std::{sync::LazyLock, time::Instant};

use ureq::{
    Body,
    http::{Response as HttpResponse, StatusCode},
};

use url::Url;

use super::{CONNECT_TIMEOUT, DOWNLOAD_TIMEOUT, Response, read_response};
use crate::{
    model::{parse_https, valid_mbid},
    telemetry::diagnostics,
};

const HOPS: [&str; 3] = ["thumbnail_origin", "thumbnail_archive", "thumbnail_storage"];

static CLIENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .build()
        .new_agent()
});

pub(super) fn release(url: &str) -> Option<(Url, Option<String>)> {
    let url = parse_https(url, None)?;
    if url.host_str() != Some("coverartarchive.org")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let parts: Vec<_> = url.path_segments()?.collect();
    let [
        kind @ ("release" | "release-group"),
        id,
        "front-250" | "front-500",
    ] = parts.as_slice()
    else {
        return None;
    };
    if !valid_mbid(id) {
        return None;
    }
    let expected = (*kind == "release").then(|| id.to_ascii_lowercase());
    Some((url, expected))
}

#[derive(PartialEq, Eq)]
struct Thumbnail {
    release: String,
    image: String,
    edge: u32,
}

fn redirect(location: &str, expected_release: Option<&str>) -> Option<(Url, Thumbnail)> {
    let url = parse_https(location, None)?;
    if url.query().is_some() || url.fragment().is_some() {
        return None;
    }
    let parts: Vec<_> = url.path_segments()?.collect();
    let (item, filename) = match (url.host_str()?, parts.as_slice()) {
        ("archive.org", ["download", item, file]) => (item, file),
        ("s3.us.archive.org", [item, file]) => (item, file),
        (host, [shard, "items", item, file])
            if host.ends_with(".archive.org")
                && shard.len() <= 4
                && shard.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            (item, file)
        }
        _ => return None,
    };
    let id = item.strip_prefix("mbid-")?;
    if !valid_mbid(id) || expected_release.is_some_and(|expected| id != expected) {
        return None;
    }
    let image_id = filename
        .strip_prefix(*item)?
        .strip_prefix('-')?
        .strip_suffix(".jpg")?;
    let (image_id, edge) = [250, 500].into_iter().find_map(|edge| {
        image_id
            .strip_suffix(&format!("_thumb{edge}"))
            .or_else(|| image_id.strip_suffix(&format!("-{edge}")))
            .map(|id| (id, edge))
    })?;
    if image_id.is_empty() || image_id.len() > 20 || !image_id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let target = Thumbnail {
        release: id.to_owned(),
        image: image_id.to_owned(),
        edge,
    };
    Some((url, target))
}

pub(super) fn download(origin: &str) -> Option<Response> {
    let deadline = Instant::now() + DOWNLOAD_TIMEOUT;
    fetch(origin, |url, stage| {
        let trace = stage_trace(stage);
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            if let Some(trace) = trace {
                trace.failed("timeout");
            }
            return None;
        }
        let response = CLIENT
            .get(url.as_str())
            .config()
            .timeout_global(Some(remaining))
            .build()
            .header("Accept", "image/jpeg, image/png, image/webp")
            .call();
        if let Some(trace) = trace {
            match &response {
                Ok(response) => trace.http_response(
                    response.status().as_u16(),
                    None,
                    diagnostics::content_length(response.headers()),
                ),
                Err(error) => trace.failed(match error {
                    ureq::Error::Timeout(_) => "timeout",
                    ureq::Error::HostNotFound => "dns",
                    ureq::Error::ConnectionFailed => "connection",
                    _ => "network",
                }),
            }
        }
        response.ok()
    })
}

fn stage_trace(stage: &'static str) -> Option<diagnostics::Trace> {
    diagnostics::transport_operation("cover_art_archive", "ureq_artwork", stage)
}

fn fetch(
    origin: &str,
    mut get: impl FnMut(&Url, &'static str) -> Option<HttpResponse<Body>>,
) -> Option<Response> {
    let (mut current, expected) = release(origin)?;
    let edge = if current.path().ends_with("/front-500") {
        500
    } else {
        250
    };
    let mut thumbnail: Option<Thumbnail> = None;
    for (hop, stage) in HOPS.into_iter().enumerate() {
        let response = get(&current, stage)?;
        if response.status().is_redirection() {
            let release = thumbnail
                .as_ref()
                .map(|t| t.release.as_str())
                .or(expected.as_deref());
            let next = response
                .headers()
                .get("Location")
                .and_then(|value| value.to_str().ok())
                .and_then(|location| redirect(location, release))
                .filter(|(_, target)| {
                    target.edge == edge
                        && thumbnail.as_ref().is_none_or(|previous| previous == target)
                });
            if hop + 1 == HOPS.len() || next.is_none() {
                if let Some(trace) = stage_trace(stage) {
                    trace.failed("invalid_redirect");
                }
                return None;
            }
            let (next, target) = next?;
            current = next;
            thumbnail = Some(target);
            continue;
        }
        if response.status() != StatusCode::OK {
            return None;
        }
        let Some(Response::Image {
            image, no_store, ..
        }) = read_response(response, false)
        else {
            if let Some(trace) = stage_trace(stage) {
                trace.failed("invalid_image_response");
            }
            return None;
        };
        return Some(Response::Image {
            image,
            validators: Default::default(),
            no_store,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "76df3287-6cda-33eb-8e9a-044b5e15ffdd";
    const GROUP: &str = "48140466-cff6-3222-bd55-63c27e43190d";

    fn response(status: u16, location: &str) -> HttpResponse<Body> {
        HttpResponse::builder()
            .status(status)
            .header("Location", location)
            .body(Body::builder().data(Vec::new()))
            .unwrap()
    }

    #[test]
    fn cover_art_archive_group_chain_returns_a_decodable_thumbnail_without_disk_source_validators()
    {
        let origin = format!("https://coverartarchive.org/release-group/{GROUP}/front-250");
        let archive =
            format!("https://archive.org/download/mbid-{ID}/mbid-{ID}-829521842_thumb250.jpg");
        let storage = format!(
            "https://dn711103.ca.archive.org/0/items/mbid-{ID}/mbid-{ID}-829521842_thumb250.jpg"
        );
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode_image(&image::DynamicImage::new_rgb8(2, 2))
            .unwrap();
        let mut chain = [
            (origin.as_str(), HOPS[0], response(307, &archive)),
            (archive.as_str(), HOPS[1], response(302, &storage)),
            (
                storage.as_str(),
                HOPS[2],
                HttpResponse::builder()
                    .body(Body::builder().mime_type("image/jpeg").data(bytes))
                    .unwrap(),
            ),
        ]
        .into_iter();
        let Some(Response::Image {
            image,
            no_store: false,
            ..
        }) = fetch(&origin, |at, stage| {
            let (expected, expected_stage, response) = chain.next()?;
            assert_eq!(at.as_str(), expected);
            assert_eq!(stage, expected_stage);
            Some(response)
        })
        else {
            panic!("CAA thumbnail did not reach the artwork decoder");
        };
        assert!(chain.next().is_none());
        let decoded = super::super::super::decode::decode(&image).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (2, 2));

        for (next_response, calls) in [
            (Some(response(302, &storage.replace("829521842", "123"))), 2),
            (Some(response(403, "")), 2),
            (None, 2),
            (Some(response(302, &storage)), 3),
        ] {
            let mut observed = 0;
            let mut next_response = next_response;
            assert!(
                fetch(&origin, |_, _| {
                    observed += 1;
                    if observed == 1 {
                        Some(response(307, &archive))
                    } else {
                        next_response.take()
                    }
                })
                .is_none()
            );
            assert_eq!(observed, calls);
        }
    }

    #[test]
    fn cover_art_archive_thumbnail_stays_on_https_and_binds_the_release() {
        let release_url = format!("https://coverartarchive.org/release/{ID}/front-250");
        let (_, expected) = release(&release_url).unwrap();
        assert_eq!(expected.as_deref(), Some(ID));
        let suffix = format!("mbid-{ID}/mbid-{ID}-829521842_thumb250.jpg");
        let archive = format!("https://archive.org/download/{suffix}");
        let shard = format!("https://dn711103.ca.archive.org/0/items/{suffix}");
        assert!(redirect(&archive, expected.as_deref()).is_some());
        let large = release_url.replace("front-250", "front-500");
        assert!(release(&large).is_some());
        assert_eq!(
            redirect(&archive.replace("_thumb250", "_thumb500"), Some(ID))
                .unwrap()
                .1
                .edge,
            500
        );
        let mut calls = 0;
        assert!(
            fetch(&large, |_, _| {
                calls += 1;
                Some(response(307, &archive))
            })
            .is_none()
        );
        assert_eq!(calls, 1);
        assert!(redirect(&shard, expected.as_deref()).is_some());
        assert!(redirect(&archive.replace("https:", "http:"), Some(ID)).is_none());
        assert!(
            redirect(
                &archive.replace("archive.org", "archive.org.invalid"),
                Some(ID)
            )
            .is_none()
        );
        assert!(redirect(&archive.replace("archive.org", "x@archive.org"), Some(ID)).is_none());
        assert!(redirect(&archive.replace("_thumb250", ""), Some(ID)).is_none());
        assert!(redirect(&archive, Some("99b09d02-9cc9-3fed-8431-f162165a9371")).is_none());
        assert!(release(&format!("{release_url}?private=1")).is_none());
    }
}
