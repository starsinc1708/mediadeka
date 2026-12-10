use std::{collections::VecDeque, sync::Mutex};

use serde_json::Value;

use super::{PROVIDER, artwork_url};

const ROW_ARTWORK_LIMIT: usize = 256;
const ROW_ARTWORK_URL_LIMIT: usize = 512;
const ROW_ARTWORK_CANDIDATES: usize = 32;

struct RowArtwork {
    original: String,
    renditions: Vec<(u32, String)>,
}

static ROW_ARTWORK: Mutex<VecDeque<RowArtwork>> = Mutex::new(VecDeque::new());

fn public_image_family(url: &str) -> Option<&str> {
    let path = url
        .strip_prefix("https://lh3.googleusercontent.com/")?
        .rsplit_once('=')?
        .0;
    (!path.is_empty()
        && path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')))
    .then_some(path)
}

fn square_edge(image: &Value) -> Option<u32> {
    let edge = image["width"].as_u64()?;
    (image["height"].as_u64() == Some(edge) && (1..=4096).contains(&edge)).then_some(edge as u32)
}

pub(super) fn remember_row_artwork(original: &str, images: &Value) {
    if original.len() > ROW_ARTWORK_URL_LIMIT {
        return;
    }
    let Some(family) = public_image_family(original) else {
        return;
    };
    let Some(images) = images.as_array() else {
        return;
    };
    let measured = |image: &Value| {
        let raw = image["url"].as_str()?;
        if raw.len() > ROW_ARTWORK_URL_LIMIT || public_image_family(raw) != Some(family) {
            return None;
        }
        let url = artwork_url(PROVIDER, raw)?;
        (raw == url).then_some((square_edge(image)?, url))
    };
    let Some(original_edge) = images
        .iter()
        .take(ROW_ARTWORK_CANDIDATES)
        .filter_map(measured)
        .find_map(|(edge, url)| (url == original).then_some(edge))
    else {
        return;
    };
    let mut renditions = images
        .iter()
        .take(ROW_ARTWORK_CANDIDATES)
        .filter_map(measured)
        .filter(|(edge, url)| *edge < original_edge && url != original)
        .collect::<Vec<_>>();
    renditions.sort();
    renditions.dedup_by_key(|(edge, _)| *edge);
    renditions.truncate(4);
    if renditions.is_empty() {
        return;
    }
    let mut cache = ROW_ARTWORK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.retain(|entry| entry.original != original);
    cache.push_back(RowArtwork {
        original: original.to_owned(),
        renditions,
    });
    if cache.len() > ROW_ARTWORK_LIMIT {
        cache.pop_front();
    }
}

pub(crate) fn row_artwork(original: &str, pixels: u32) -> Option<String> {
    public_image_family(original)?;
    ROW_ARTWORK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|entry| entry.original == original)?
        .renditions
        .iter()
        .find_map(|(edge, url)| (*edge >= pixels).then(|| url.clone()))
}
