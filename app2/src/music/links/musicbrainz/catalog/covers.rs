use std::sync::atomic::{AtomicBool, Ordering};

use super::{CatalogError, CatalogResult, PROJECT_AGENT, http};
use crate::{
    music::identity::normalize_mbid,
    providers::{Service, with_service_budget},
};

fn approved_redirect(location: &str) -> bool {
    let Some(url) = crate::model::parse_https(location, None) else {
        return false;
    };
    if url.host_str() != Some("archive.org") || url.query().is_some() || url.fragment().is_some() {
        return false;
    }
    let parts: Vec<_> = url.path_segments().into_iter().flatten().collect();
    let ["download", folder, file] = parts.as_slice() else {
        return false;
    };
    let Some(id) = folder.strip_prefix("mbid-").and_then(normalize_mbid) else {
        return false;
    };
    let Some(name) = file.strip_prefix(&format!("mbid-{id}-")) else {
        return false;
    };
    let Some(number) = name
        .strip_suffix("_thumb250.jpg")
        .or_else(|| name.strip_suffix("-250.jpg"))
    else {
        return false;
    };
    !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn group_thumbnail(id: &str, stop: &AtomicBool) -> CatalogResult<Option<String>> {
    let id = normalize_mbid(id).ok_or(CatalogError::Unavailable)?;
    let url = format!("https://coverartarchive.org/release-group/{id}/front-250");
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    let confirmed = with_service_budget(Service::PublicLinks, Some(stop), || {
        let response = http::client()
            .head(&url)
            .header("User-Agent", PROJECT_AGENT)
            .call()
            .ok()?;
        let location = response.headers().get("location")?.to_str().ok()?;
        (response.status().as_u16() == 307 && approved_redirect(location)).then_some(())
    })
    .ok()
    .flatten()
    .is_some();
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    Ok(confirmed.then_some(url))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_proven_archive_thumbnail_is_accepted() {
        let id = "ca698173-cff6-4532-880a-2b0b704bd44f";
        let target = format!("https://archive.org/download/mbid-{id}/mbid-{id}-123_thumb250.jpg");
        assert!(approved_redirect(&target));
        for candidate in [
            target.replace("archive.org", "localhost"),
            target.replace("https:", "http:"),
            target.replace("123_thumb250.jpg", "music.flac"),
            format!("{target}?token=x"),
        ] {
            assert!(!approved_redirect(&candidate));
        }
    }
}
