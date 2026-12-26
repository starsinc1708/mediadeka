use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;
use ureq::Agent;

use super::{PreparedSearch, TorrentSearchQuery, check_cancelled, torrent_search::OpenReleaseHit};

const TRACKERS: &[&str] = &[
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://open.stealth.si:80/announce",
    "udp://tracker.torrent.eu.org:451/announce",
];

fn agent() -> Agent {
    Agent::config_builder()
        .https_only(false)
        .proxy(None)
        .max_redirects(2)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .new_agent()
}

pub(crate) fn search_terms(query: &TorrentSearchQuery) -> Vec<String> {
    let artist = query.artist.as_deref().map(str::trim).unwrap_or("");
    let album = query.album.as_deref().map(str::trim).unwrap_or("");
    let track = query.track.as_deref().map(str::trim).unwrap_or("");
    let text = if !artist.is_empty() && !album.is_empty() {
        format!("{artist} {album}")
    } else if !artist.is_empty() && !track.is_empty() {
        format!("{artist} {track}")
    } else if !album.is_empty() {
        album.to_owned()
    } else if !track.is_empty() {
        track.to_owned()
    } else {
        artist.to_owned()
    };
    let trimmed = text.trim().to_owned();
    let mut terms = Vec::new();
    if !trimmed.is_empty() {
        terms.push(trimmed);
    }
    if !artist.is_empty() && album.is_empty() && !track.is_empty() {
        terms.push(track.to_owned());
    }
    if !artist.is_empty() && !album.is_empty() {
        terms.push(artist.to_owned());
    }
    terms
}

fn magnet(hash: &str, name: &str) -> String {
    let mut link = format!("magnet:?xt=urn:btih:{hash}");
    if !name.is_empty() {
        link.push_str("&dn=");
        for byte in name.bytes() {
            let allowed = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
            if allowed {
                link.push(byte as char);
            } else {
                link.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    for tracker in TRACKERS {
        link.push_str("&tr=");
        for byte in tracker.bytes() {
            let allowed = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
            if allowed {
                link.push(byte as char);
            } else {
                link.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    link
}

fn text_field(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.trim().to_owned(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

fn number_field(value: &Value, key: &str) -> u64 {
    match value.get(key) {
        Some(Value::Number(number)) => number.as_u64().unwrap_or(0),
        Some(Value::String(text)) => text.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

fn human_size(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", units[unit])
    }
}

fn search_apibay(agent: &Agent, text: &str) -> Vec<OpenReleaseHit> {
    let Ok(mut response) = agent
        .get("https://apibay.org/q.php")
        .query("q", text)
        .query("cat", "101")
        .header("Accept", "application/json")
        .call()
    else {
        return Vec::new();
    };
    if response.status().as_u16() != 200 {
        return Vec::new();
    }
    let Ok(value) = response.body_mut().read_json::<Value>() else {
        return Vec::new();
    };
    let Some(rows) = value.as_array() else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let id = text_field(row, "id");
            let title = text_field(row, "name");
            let hash = text_field(row, "info_hash");
            if id.is_empty() || id == "0" || title.is_empty() || hash.len() != 40 {
                return None;
            }
            let size = number_field(row, "size");
            Some(OpenReleaseHit {
                id: id.clone(),
                title,
                source: "TPB".into(),
                artist: String::new(),
                album: String::new(),
                year: 0,
                quality: String::new(),
                size: human_size(size),
                size_bytes: size,
                seeds: number_field(row, "seeders").min(u32::MAX as u64) as u32,
                leeches: number_field(row, "leechers").min(u32::MAX as u64) as u32,
                magnet: magnet(&hash.to_uppercase(), &text_field(row, "name")),
                match_score: 0.5,
                ..Default::default()
            })
        })
        .collect()
}

fn search_torrents_csv(agent: &Agent, text: &str) -> Vec<OpenReleaseHit> {
    let Ok(mut response) = agent
        .get("https://torrents-csv.com/service/search")
        .query("q", text)
        .query("size", "50")
        .header("Accept", "application/json")
        .call()
    else {
        return Vec::new();
    };
    if response.status().as_u16() != 200 {
        return Vec::new();
    }
    let Ok(value) = response.body_mut().read_json::<Value>() else {
        return Vec::new();
    };
    let rows = value
        .get("torrents")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .filter_map(|row| {
            let hash = text_field(row, "infohash");
            let title = text_field(row, "name");
            if hash.is_empty() || title.is_empty() {
                return None;
            }
            let size = number_field(row, "size_bytes");
            Some(OpenReleaseHit {
                id: hash.clone(),
                title: title.clone(),
                source: "torrents-csv".into(),
                artist: String::new(),
                album: String::new(),
                year: 0,
                quality: String::new(),
                size: human_size(size),
                size_bytes: size,
                seeds: number_field(row, "seeders").min(u32::MAX as u64) as u32,
                leeches: number_field(row, "leechers").min(u32::MAX as u64) as u32,
                magnet: magnet(&hash, &title),
                match_score: 0.5,
                ..Default::default()
            })
        })
        .collect()
}

fn search_knaben(agent: &Agent, text: &str) -> Vec<OpenReleaseHit> {
    let Ok(mut response) = agent
        .get("https://api.knaben.org/v2/search")
        .query("sf", "title")
        .query("q", text)
        .query(
            "c",
            "1000000,1001000,1002000,1003000,1004000,1005000,1006000",
        )
        .query("s", "32")
        .query("o", "seeders")
        .query("d", "desc")
        .header("Accept", "application/json")
        .call()
    else {
        return Vec::new();
    };
    if response.status().as_u16() != 200 {
        return Vec::new();
    }
    let Ok(value) = response.body_mut().read_json::<Value>() else {
        return Vec::new();
    };
    let rows = value
        .get("hits")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .filter_map(|row| {
            let title = text_field(row, "title");
            if title.is_empty() {
                return None;
            }
            let hash = text_field(row, "hash");
            let link = text_field(row, "link");
            let magnet = if hash.len() == 40 {
                magnet(&hash.to_uppercase(), &title)
            } else if link.starts_with("magnet:?") {
                link.clone()
            } else {
                return None;
            };
            let size = number_field(row, "bytes");
            let tracker = text_field(row, "tracker");
            Some(OpenReleaseHit {
                id: link.clone(),
                title: title.clone(),
                source: if tracker.is_empty() {
                    "Knaben".into()
                } else {
                    tracker
                },
                artist: String::new(),
                album: String::new(),
                year: 0,
                quality: String::new(),
                size: human_size(size),
                size_bytes: size,
                seeds: number_field(row, "seeders").min(u32::MAX as u64) as u32,
                leeches: number_field(row, "peers").min(u32::MAX as u64) as u32,
                magnet,
                match_score: 0.5,
                ..Default::default()
            })
        })
        .collect()
}

fn search_archive(agent: &Agent, text: &str) -> Vec<OpenReleaseHit> {
    let cleaned = text.replace(
        [
            '+', '-', '!', '(', ')', '{', '}', '[', ']', '^', '"', '~', '*', '?', ':', '\\', '/',
            '&', '|',
        ],
        " ",
    );
    let Ok(mut response) = agent
        .get("https://archive.org/advancedsearch.php")
        .query(
            "q",
            &format!(
                "mediatype:audio AND title:({}) AND -access-restricted-item:true",
                cleaned.trim()
            ),
        )
        .query("fl[]", "identifier")
        .query("fl[]", "title")
        .query("fl[]", "creator")
        .query("fl[]", "item_size")
        .query("sort[]", "downloads desc")
        .query("rows", "20")
        .query("output", "json")
        .header("Accept", "application/json")
        .call()
    else {
        return Vec::new();
    };
    if response.status().as_u16() != 200 {
        return Vec::new();
    }
    let Ok(value) = response.body_mut().read_json::<Value>() else {
        return Vec::new();
    };
    let rows = value
        .get("response")
        .and_then(|response| response.get("docs"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .filter_map(|row| {
            let id = text_field(row, "identifier");
            let title = text_field(row, "title");
            if id.is_empty() || title.is_empty() {
                return None;
            }
            let size = number_field(row, "item_size");
            Some(OpenReleaseHit {
                id: id.clone(),
                title: format!("{} — Internet Archive", title),
                source: "Internet Archive".into(),
                artist: text_field(row, "creator"),
                album: String::new(),
                year: 0,
                quality: String::new(),
                size: human_size(size),
                size_bytes: size,
                seeds: 0,
                leeches: 0,
                magnet: String::new(),
                match_score: 0.3,
                ..Default::default()
            })
        })
        .collect()
}

fn tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| token.chars().count() > 1)
        .map(str::to_owned)
        .collect()
}

fn query_tokens(query: &TorrentSearchQuery) -> Vec<String> {
    let mut result = Vec::new();
    if let Some(artist) = query.artist.as_deref() {
        result.extend(tokens(artist));
    }
    if let Some(album) = query.album.as_deref() {
        result.extend(tokens(album));
    } else if let Some(track) = query.track.as_deref() {
        result.extend(tokens(track));
    }
    result.sort();
    result.dedup();
    result
}

fn match_score(title: &str, query_tokens: &[String]) -> f64 {
    if query_tokens.is_empty() {
        return 0.5;
    }
    let title_tokens = tokens(title);
    let matched = query_tokens
        .iter()
        .filter(|token| title_tokens.iter().any(|part| part == *token))
        .count();
    matched as f64 / query_tokens.len() as f64
}

pub(crate) fn quality_label(title: &str) -> String {
    let lower = title.to_lowercase();
    if lower.contains("dsd") {
        "DSD".into()
    } else if lower.contains("flac") || lower.contains("alac") {
        "FLAC".into()
    } else if lower.contains("wav") || lower.contains("ape") || lower.contains("lossless") {
        "Lossless".into()
    } else if lower.contains("320") {
        "MP3 320".into()
    } else if lower.contains("mp3") {
        "MP3".into()
    } else if lower.contains("aac")
        || lower.contains("m4a")
        || lower.contains("ogg")
        || lower.contains("opus")
    {
        "Lossy".into()
    } else {
        String::new()
    }
}

fn quality_tier(quality: &str) -> u8 {
    match quality {
        "DSD" => 5,
        "FLAC" | "Lossless" => 4,
        "MP3 320" => 3,
        "MP3" | "Lossy" => 2,
        _ => 0,
    }
}

fn run_term(text: &str, stop: &AtomicBool, deadline: Instant) -> Vec<OpenReleaseHit> {
    let (sender, receiver) = mpsc::channel();
    {
        let term = text.to_owned();
        let sender = sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send(super::open_sources::run_extra_workers(&term));
        });
    }
    let workers = [
        ("apibay", true),
        ("torrents-csv", true),
        ("knaben", true),
        ("archive", true),
    ];
    for (name, _) in workers {
        let term = text.to_owned();
        let sender = sender.clone();
        std::thread::spawn(move || {
            let agent = agent();
            let rows = match name {
                "apibay" => search_apibay(&agent, &term),
                "torrents-csv" => search_torrents_csv(&agent, &term),
                "knaben" => search_knaben(&agent, &term),
                _ => search_archive(&agent, &term),
            };
            let _ = sender.send(rows);
        });
    }
    drop(sender);
    let mut hits = Vec::new();
    let mut received = 0usize;
    while received < 5 && !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match receiver.recv_timeout((deadline - now).min(Duration::from_millis(100))) {
            Ok(rows) => {
                received += 1;
                hits.extend(rows);
                if hits.iter().filter(|hit| !hit.magnet.is_empty()).count() >= 3 {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    hits
}

pub(crate) fn apply_preference(hits: &mut [OpenReleaseHit], preference: Option<&str>) {
    let kind = match preference {
        Some("lossless") => 1,
        Some("space-saver") | Some("ask") => 2,
        _ => 0,
    };
    if kind == 0 {
        return;
    }
    hits.sort_by(|left, right| {
        let tier = |hit: &OpenReleaseHit| quality_tier(&hit.quality);
        if kind == 1 {
            let left_lossless = tier(left) >= 4;
            let right_lossless = tier(right) >= 4;
            right_lossless
                .cmp(&left_lossless)
                .then_with(|| {
                    right
                        .match_score
                        .partial_cmp(&left.match_score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| right.seeds.cmp(&left.seeds))
        } else {
            let bucket = |hit: &OpenReleaseHit| {
                if hit.magnet.is_empty() {
                    2
                } else if tier(hit) <= 3 && tier(hit) > 0 {
                    0
                } else {
                    1
                }
            };
            bucket(left)
                .cmp(&bucket(right))
                .then_with(|| left.size_bytes.cmp(&right.size_bytes))
                .then_with(|| right.seeds.cmp(&left.seeds))
        }
    });
}

pub(crate) fn search_in_process_pref(
    query: &TorrentSearchQuery,
    stop: &AtomicBool,
    preference: Option<&str>,
) -> Result<Vec<OpenReleaseHit>, String> {
    PreparedSearch::parse(query)?;
    check_cancelled(stop)?;
    let terms = search_terms(query);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    for (index, term) in terms.iter().enumerate() {
        check_cancelled(stop)?;
        if Instant::now() >= deadline {
            break;
        }
        let rows = run_term(term, stop, deadline);
        check_cancelled(stop)?;
        let mut added = 0usize;
        for row in rows {
            if seen.insert((row.source.clone(), row.id.clone())) {
                added += 1;
                hits.push(row);
            }
        }
        if index == 0 && hits.iter().filter(|hit| !hit.magnet.is_empty()).count() >= 3 {
            break;
        }
        if index > 0 && added == 0 {
            continue;
        }
    }
    check_cancelled(stop)?;
    let query_tokens = query_tokens(query);
    for hit in hits.iter_mut() {
        hit.match_score = (match_score(&hit.title, &query_tokens) * 1000.0).round() / 1000.0;
        hit.quality = quality_label(&hit.title);
    }
    hits.sort_by(|left, right| {
        right
            .match_score
            .partial_cmp(&left.match_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| quality_tier(&right.quality).cmp(&quality_tier(&left.quality)))
            .then_with(|| left.magnet.is_empty().cmp(&right.magnet.is_empty()))
            .then_with(|| right.seeds.cmp(&left.seeds))
            .then_with(|| left.title.cmp(&right.title))
    });
    apply_preference(&mut hits, preference);
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_prefer_artist_and_album() {
        let query = TorrentSearchQuery {
            artist: Some("Кино".into()),
            album: Some("Группа крови".into()),
            ..Default::default()
        };
        assert_eq!(search_terms(&query)[0], "Кино Группа крови");
    }

    #[test]
    fn magnet_builder_percent_encodes_trackers_and_names() {
        let link = magnet("ABCDEF", "Кино - Группа крови");
        assert!(link.starts_with("magnet:?xt=urn:btih:ABCDEF&dn="));
        assert!(link.contains("&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337%2Fannounce"));
    }

    #[test]
    fn matching_title_scores_above_unrelated_release() {
        let query = TorrentSearchQuery {
            artist: Some("Кино".into()),
            album: Some("Группа крови".into()),
            ..Default::default()
        };
        let terms = query_tokens(&query);
        assert!(match_score("Кино - Группа крови (1988) FLAC", &terms) > 0.9);
        assert!(match_score("Виктор Цой - Кино - Группа крови [MP3]", &terms) > 0.5);
        assert!(match_score("Burial - Untrue", &terms) < 0.2);
    }

    #[test]
    fn quality_label_detects_formats() {
        assert_eq!(quality_label("Album [FLAC 24/96]"), "FLAC");
        assert_eq!(quality_label("Album [DSD128]"), "DSD");
        assert_eq!(quality_label("Album 320 kbps"), "MP3 320");
        assert_eq!(quality_label("Album"), "");
        assert!(quality_tier("DSD") > quality_tier("FLAC"));
        assert!(quality_tier("FLAC") > quality_tier("MP3 320"));
    }
}
