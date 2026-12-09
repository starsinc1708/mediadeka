use std::{collections::HashSet, path::Path, sync::atomic::{AtomicBool, Ordering}};
use serde_json::{Value, json};
use url::Url;

const BODY_LIMIT: u64 = 2 * 1024 * 1024;
const MAX_ENTRIES: usize = 2048;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Server(Url);

#[derive(Clone)]
pub(crate) enum Target { Torrent(String), File(String) }

pub(crate) struct Row { pub label: String, pub target: Target }
pub(crate) struct Catalog { pub rows: Vec<Row>, pub partial: bool }

impl Server {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let input = text.trim();
        let authority = input.split_once("://")?.1.split(['/', '?', '#']).next()?;
        if authority.contains('@') { return None; }
        let url = Url::parse(input).ok()?;
        (matches!(url.scheme(), "http" | "https") && url.host().is_some()
            && url.username().is_empty() && url.password().is_none()
            && url.path() == "/" && url.query().is_none() && url.fragment().is_none()).then_some(Self(url))
    }

    pub(crate) fn read(&self, hash: Option<&str>, cancel: &AtomicBool) -> Result<Catalog, String> {
        let invalid = || crate::tr!("video.remote.invalid").to_owned();
        if cancel.load(Ordering::Acquire) { return Err(crate::tr!("action.cancel").to_owned()); }
        let action = match hash {
            Some(hash) if valid_hash(hash) => json!({"action":"get","hash":hash}),
            Some(_) => return Err(invalid()),
            None => json!({"action":"list"}),
        };
        let endpoint = self.0.join("torrents").map_err(|_| invalid())?;
        let mut response = super::transport::agent().post(endpoint.as_str())
            .config().proxy(None).max_redirects(0).build().send_json(action)
            .map_err(|_| crate::tr!("video.remote.offline").to_owned())?;
        match response.status().as_u16() {
            200 => {}
            401 | 403 => return Err(crate::tr!("video.remote.forbidden").to_owned()),
            _ => return Err(crate::tr!("video.remote.offline").to_owned()),
        }
        let data: Value = serde_json::from_reader(response.body_mut().with_config().limit(BODY_LIMIT).reader())
            .map_err(|_| invalid())?;
        if cancel.load(Ordering::Acquire) { return Err(crate::tr!("action.cancel").to_owned()); }
        let (items, files) = match hash {
            None => (data.as_array().ok_or_else(invalid)?, false),
            Some(hash) => {
                if !data["hash"].as_str().is_some_and(|got| got.eq_ignore_ascii_case(hash)) {
                    return Err(invalid());
                }
                (data["file_stats"].as_array().ok_or_else(|| crate::tr!("video.remote.no-files").to_owned())?, true)
            }
        };
        let mut seen = HashSet::new();
        let mut result = Catalog { rows: Vec::new(), partial: items.len() > MAX_ENTRIES };
        for item in items.iter().take(MAX_ENTRIES) {
            if cancel.load(Ordering::Acquire) { return Err(crate::tr!("action.cancel").to_owned()); }
            let row = if files {
                let Some(name) = item["path"].as_str().and_then(|path| path.rsplit(['/', '\\']).next()) else {
                    result.partial = true; continue;
                };
                if !crate::video::is_video_file(Path::new(name)) { continue; }
                let Some(index) = item["id"].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0) else {
                    result.partial = true; continue;
                };
                let stream = format!("{}stream?link={}&index={index}&play", self.0, hash.unwrap_or_default());
                if !seen.insert(stream.clone()) { continue; }
                Row { label: name.chars().take(512).collect(), target: Target::File(stream) }
            } else {
                let Some(hash) = item["hash"].as_str().filter(|s| valid_hash(s)) else {
                    result.partial = true; continue;
                };
                let hash = hash.to_ascii_lowercase();
                if !seen.insert(hash.clone()) { continue; }
                let name = item["title"].as_str().filter(|s| !s.trim().is_empty())
                    .or_else(|| item["name"].as_str().filter(|s| !s.trim().is_empty()))
                    .unwrap_or(crate::tr!("video.library.untitled"));
                Row { label: name.chars().take(512).collect(), target: Target::Torrent(hash) }
            };
            result.rows.push(row);
        }
        Ok(result)
    }
}

fn valid_hash(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit())
}
