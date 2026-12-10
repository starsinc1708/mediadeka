use std::sync::LazyLock;

use url::Url;

use super::{CONNECT_TIMEOUT, DOWNLOAD_TIMEOUT, Response, read_response};
use crate::model::{parse_https, valid_mbid};

static CLIENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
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
    let [kind @ ("release" | "release-group"), id, "front-250"] = parts.as_slice() else {
        return None;
    };
    if !valid_mbid(id) {
        return None;
    }
    let expected = (*kind == "release").then(|| id.to_ascii_lowercase());
    Some((url, expected))
}

fn redirect(location: &str, expected_release: Option<&str>) -> Option<(Url, String)> {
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
    let image_id = image_id
        .strip_suffix("_thumb250")
        .or_else(|| image_id.strip_suffix("-250"))?;
    if image_id.is_empty() || image_id.len() > 20 || !image_id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id = id.to_owned();
    Some((url, id))
}

pub(super) fn download(origin: &str) -> Option<Response> {
    let (mut current, mut expected) = release(origin)?;
    for attempt in 0..=2 {
        let response = CLIENT
            .get(current.as_str())
            .header("Accept", "image/jpeg, image/png, image/webp")
            .call()
            .ok()?;
        if response.status().is_redirection() && attempt < 2 {
            let location = response.headers().get("Location")?.to_str().ok()?;
            let (next, id) = redirect(location, expected.as_deref())?;
            current = next;
            expected = Some(id);
            continue;
        }
        let Response::Image {
            image, validators, ..
        } = read_response(response, false)?
        else {
            return None;
        };
        return Some(Response::Image {
            image,
            validators,
            no_store: true,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "76df3287-6cda-33eb-8e9a-044b5e15ffdd";

    #[test]
    fn cover_art_archive_thumbnail_stays_on_https_and_binds_the_release() {
        let release_url = format!("https://coverartarchive.org/release/{ID}/front-250");
        let (_, expected) = release(&release_url).unwrap();
        assert_eq!(expected.as_deref(), Some(ID));
        let suffix = format!("mbid-{ID}/mbid-{ID}-829521842_thumb250.jpg");
        let archive = format!("https://archive.org/download/{suffix}");
        let shard = format!("https://dn711103.ca.archive.org/0/items/{suffix}");
        assert!(redirect(&archive, expected.as_deref()).is_some());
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
