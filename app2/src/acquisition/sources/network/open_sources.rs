use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use super::http::SearchHttp;
use serde_json::{Value, json};

use super::torrent_search::OpenReleaseHit;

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

fn decode_page(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1251.decode(bytes).0.into_owned(),
    }
}

fn html_unescape(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&#x3D;", "=")
        .replace("&#x3d;", "=")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn strip_tags(fragment: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for ch in fragment.chars() {
        match ch {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(ch),
            _ => {}
        }
    }
    html_unescape(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn magnet_trackers(title: &str) -> String {
    let mut link = String::new();
    link.push_str("&dn=");
    for byte in title.bytes() {
        let allowed = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if allowed {
            link.push(byte as char);
        } else {
            link.push_str(&format!("%{byte:02X}"));
        }
    }
    for tracker in [
        "udp://tracker.opentrackr.org:1337/announce",
        "udp://open.stealth.si:80/announce",
        "udp://tracker.torrent.eu.org:451/announce",
    ] {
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

fn magnet_for(hash: &str, title: &str) -> String {
    format!(
        "magnet:?xt=urn:btih:{}{}",
        hash.to_uppercase(),
        magnet_trackers(title)
    )
}

fn hash_from_link(link: &str) -> Option<String> {
    let lower = link.to_ascii_lowercase();
    for prefix in ["urn:btih:", "/magnet/", "btih:"] {
        if let Some(index) = lower.find(prefix) {
            let rest = &link[index + prefix.len()..];
            let candidate: String = rest
                .chars()
                .take_while(|ch| ch.is_ascii_hexdigit())
                .collect();
            if candidate.len() == 40 {
                return Some(candidate);
            }
        }
    }
    None
}

fn fetch_text(http: &SearchHttp, url: &str) -> Option<String> {
    let mut response = http
        .agent()?
        .get(url)
        .header("Accept", "text/html")
        .call()
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let bytes = http.bytes(response.body_mut())?;
    Some(decode_page(&bytes))
}

fn magnet_hits(html: &str, source: &str, default_title: &str) -> Vec<OpenReleaseHit> {
    let mut hits = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("magnet:?") {
        let start = from + rel;
        let mut end = start;
        while end < html.len() && !matches!(html.as_bytes()[end], b'"' | b'\'' | b'<' | b'>' | b' ')
        {
            end += 1;
        }
        let raw = html_unescape(&html[start..end]);
        from = end.max(start + 8);
        let Some(hash) = hash_from_link(&raw) else {
            continue;
        };
        let title = url::form_urlencoded::parse(raw.trim_start_matches("magnet:?").as_bytes())
            .find(|(key, _)| key == "dn")
            .map(|(_, value)| value.into_owned())
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| {
                let window_start = html.ceil_char_boundary(start.saturating_sub(600));
                let window = &html[window_start..start];
                window
                    .rfind('>')
                    .and_then(|gt| {
                        let before = &window[..gt];
                        before
                            .rfind('>')
                            .map(|open| strip_tags(&before[open + 1..]))
                    })
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| default_title.to_owned())
            });
        hits.push(OpenReleaseHit {
            id: format!("{source}:{hash}"),
            title: title.clone(),
            source: source.to_owned(),
            size: String::new(),
            size_bytes: 0,
            magnet: raw,
            ..Default::default()
        });
        if hits.len() >= 20 {
            break;
        }
    }
    hits
}

fn search_rutor(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let url = format!(
        "https://rutor.info/search/0/2/300/0/{}",
        encode_component(text)
    );
    let Some(html) = fetch_text(http, &url) else {
        return Vec::new();
    };
    magnet_hits(&html, "Rutor", "")
}

fn search_nnmclub(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let url = format!(
        "https://nnmclub.to/forum/tracker.php?nm={}",
        encode_component(text)
    );
    let Some(html) = fetch_text(http, &url) else {
        return Vec::new();
    };
    let mut topics: Vec<(String, String)> = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("viewtopic.php?t=") {
        let at = from + rel + "viewtopic.php?t=".len();
        from = at;
        let id: String = html[at..]
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .collect();
        if id.is_empty() || topics.iter().any(|(existing, _)| *existing == id) {
            continue;
        }
        let anchor_start = from + id.len();
        let title = html[anchor_start..]
            .find('>')
            .and_then(|gt| {
                let rest = &html[anchor_start + gt + 1..];
                rest.find("</a>").map(|end| strip_tags(&rest[..end]))
            })
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| format!("NNM-Club topic {id}"));
        let title = if title.is_empty() {
            format!("NNM-Club topic {id}")
        } else {
            title
        };
        topics.push((id, title));
        if topics.len() >= 3 {
            break;
        }
    }
    let mut hits = Vec::new();
    for (id, title) in topics {
        let topic_url = format!("https://nnmclub.to/forum/viewtopic.php?t={id}");
        let Some(page) = fetch_text(http, &topic_url) else {
            continue;
        };
        if let Some(mut hit) = magnet_hits(&page, "NNM-Club", &title).into_iter().next() {
            hit.title = title;
            hit.id = format!("nnm:{id}");
            hits.push(hit);
        }
    }
    hits
}

fn search_bitsearch(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let url = format!(
        "https://bitsearch.eu/search?q={}&sort=seeders",
        encode_component(text)
    );
    let Some(html) = fetch_text(http, &url) else {
        return Vec::new();
    };
    magnet_hits(&html, "bitsearch", "")
}

fn search_bt4g(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let url = format!(
        "https://bt4gprx.com/search?q={}&orderby=seeders",
        encode_component(text)
    );
    let Some(html) = fetch_text(http, &url) else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("/magnet/") {
        let at = from + rel + "/magnet/".len();
        from = at;
        let hash: String = html[at..]
            .chars()
            .take_while(|ch| ch.is_ascii_hexdigit())
            .collect();
        if hash.len() != 40 {
            continue;
        }
        let title = html[at..]
            .find('>')
            .and_then(|gt| {
                let rest = &html[at + gt + 1..];
                rest.find("</a>").map(|end| strip_tags(&rest[..end]))
            })
            .filter(|value| !value.is_empty())
            .unwrap_or_default();
        if hits
            .iter()
            .any(|item: &OpenReleaseHit| item.id.ends_with(&hash))
        {
            continue;
        }
        hits.push(OpenReleaseHit {
            id: format!("bt4g:{hash}"),
            title: title.clone(),
            source: "bt4g".into(),
            size: String::new(),
            size_bytes: 0,
            magnet: magnet_for(&hash, &title),
            ..Default::default()
        });
        if hits.len() >= 20 {
            break;
        }
    }
    hits
}

fn encode_component(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn env_value(keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| std::env::var(key).ok())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_default()
}

fn cookie_from_response(response: &ureq::http::Response<ureq::Body>) -> String {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|value| value.split(';').next())
        .collect::<Vec<_>>()
        .join("; ")
}

fn search_rutracker(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let user = env_value(&["MEDIADEKA_RUTRACKER_USER", "TS_RUTRACKER_USER"]);
    let password = env_value(&["MEDIADEKA_RUTRACKER_PASS", "TS_RUTRACKER_PASS"]);
    if user.is_empty() || password.is_empty() {
        return Vec::new();
    }
    let Some(agent) = http.agent() else {
        return Vec::new();
    };
    let login = agent
        .post("https://rutracker.org/forum/login.php")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(format!(
            "login_username={}&login_password={}&login=%E2%F5%EE%E4",
            encode_component(&user),
            encode_component(&password)
        ));
    let Ok(response) = login else {
        return Vec::new();
    };
    let cookie = cookie_from_response(&response);
    drop(response);
    if cookie.is_empty() {
        return Vec::new();
    }
    let url = format!(
        "https://rutracker.org/forum/tracker.php?nm={}",
        encode_component(text)
    );
    let Some(agent) = http.agent() else {
        return Vec::new();
    };
    let Ok(mut response) = agent
        .get(&url)
        .header("Cookie", &cookie)
        .header("Accept", "text/html")
        .call()
    else {
        return Vec::new();
    };
    if response.status().as_u16() != 200 {
        return Vec::new();
    }
    let Some(bytes) = http.bytes(response.body_mut()) else {
        return Vec::new();
    };
    let html = decode_page(&bytes);
    let mut hits = magnet_hits(&html, "RuTracker", "");
    for hit in hits.iter_mut() {
        hit.quality = super::open_index::quality_label(&hit.title);
    }
    hits
}

fn search_kinozal(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let user = env_value(&["MEDIADEKA_KINOZAL_USER", "TS_KINOZAL_USER"]);
    let password = env_value(&["MEDIADEKA_KINOZAL_PASS", "TS_KINOZAL_PASS"]);
    if user.is_empty() || password.is_empty() {
        return Vec::new();
    }
    let Some(agent) = http.agent() else {
        return Vec::new();
    };
    let login = agent
        .post("https://kinozal.tv/take/login.php")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(format!(
            "username={}&password={}&submit=1",
            encode_component(&user),
            encode_component(&password)
        ));
    let Ok(response) = login else {
        return Vec::new();
    };
    let cookie = cookie_from_response(&response);
    drop(response);
    if cookie.is_empty() {
        return Vec::new();
    }
    let url = format!("https://kinozal.tv/browse.php?s={}", encode_component(text));
    let Some(agent) = http.agent() else {
        return Vec::new();
    };
    let Ok(mut response) = agent
        .get(&url)
        .header("Cookie", &cookie)
        .header("Accept", "text/html")
        .call()
    else {
        return Vec::new();
    };
    if response.status().as_u16() != 200 {
        return Vec::new();
    }
    let Some(bytes) = http.bytes(response.body_mut()) else {
        return Vec::new();
    };
    let html = decode_page(&bytes);
    let mut hits = magnet_hits(&html, "Kinozal", "");
    for hit in hits.iter_mut() {
        hit.quality = super::open_index::quality_label(&hit.title);
    }
    hits
}

fn slskd_base() -> (String, String) {
    let base = env_value(&["MEDIADEKA_SLSKD_URL", "TS_SLSKD_URL"]);
    let key = env_value(&["MEDIADEKA_SLSKD_KEY", "TS_SLSKD_KEY"]);
    (base.trim_end_matches('/').to_owned(), key)
}

fn search_soulseek(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let (base, key) = slskd_base();
    if base.is_empty() {
        return Vec::new();
    }

    let request = |method: &str, path: &str| -> Option<Value> {
        let url = format!("{base}{path}");
        let agent = http.agent()?;
        let mut response = if method == "post" {
            let mut builder = agent.post(&url).header("Accept", "application/json");
            if !key.is_empty() {
                builder = builder.header("X-API-Key", &key);
            }
            builder.send_json(json!({"searchText": text})).ok()?
        } else {
            let mut builder = agent.get(&url).header("Accept", "application/json");
            if !key.is_empty() {
                builder = builder.header("X-API-Key", &key);
            }
            builder.call().ok()?
        };
        if response.status().as_u16() >= 400 {
            return None;
        }
        http.json(response.body_mut())
    };
    let Some(created) = request("post", "/api/v0/searches") else {
        return Vec::new();
    };
    let search_id = created
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| created.get("id").and_then(Value::as_u64).map(|_| ""))
        .map(str::to_owned)
        .unwrap_or_default();
    if search_id.is_empty() {
        return Vec::new();
    }
    let deadline = Instant::now() + Duration::from_secs(7);
    loop {
        let Some(status) = request("get", &format!("/api/v0/searches/{search_id}")) else {
            return Vec::new();
        };
        let complete = status
            .get("isComplete")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || status
                .get("state")
                .and_then(Value::as_str)
                .is_some_and(|value| value.eq_ignore_ascii_case("completed"));
        if complete || Instant::now() >= deadline {
            break;
        }
        for _ in 0..16 {
            if http.stopped() {
                return Vec::new();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    let Some(responses) = request("get", &format!("/api/v0/searches/{search_id}/responses")) else {
        return Vec::new();
    };
    let mut grouped: BTreeMap<(String, String), u64> = BTreeMap::new();
    let mut visit = |value: &Value| {
        let username = value.get("username").and_then(Value::as_str).unwrap_or("");
        let files = value.get("files").and_then(Value::as_array);
        let Some(files) = files else {
            return;
        };
        for file in files {
            let Some(name) = file.get("filename").and_then(Value::as_str) else {
                continue;
            };
            let lower = name.to_lowercase();
            let audio = [
                ".flac", ".mp3", ".wav", ".ape", ".m4a", ".ogg", ".opus", ".wv", ".aiff", ".aif",
                ".alac", ".dsf", ".dff",
            ]
            .iter()
            .any(|extension| lower.ends_with(extension));
            if !audio || username.is_empty() {
                continue;
            }
            let normalized = name.replace('\\', "/");
            let directory = normalized
                .rsplit_once('/')
                .map(|(dir, _)| dir.to_owned())
                .unwrap_or_default();
            let size = file.get("size").and_then(Value::as_u64).unwrap_or(0);
            let entry = grouped.entry((username.to_owned(), directory)).or_default();
            *entry = entry.saturating_add(size);
        }
    };
    match responses {
        Value::Array(items) => {
            for item in &items {
                visit(item);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                if let Some(array) = item.as_array() {
                    for value in array {
                        visit(value);
                    }
                } else {
                    visit(item);
                }
            }
        }
        _ => {}
    }

    let mut hits = Vec::new();
    for ((username, directory), size) in grouped {
        if hits.len() >= 30 {
            break;
        }
        let title = directory
            .rsplit('/')
            .next()
            .filter(|part| !part.is_empty())
            .unwrap_or(&username)
            .to_owned();
        let id = format!("{username}|{directory}");
        let mut hit = OpenReleaseHit {
            id,
            title,
            source: "Soulseek".into(),
            size: human_size(size),
            size_bytes: size,
            magnet: String::new(),
            ..Default::default()
        };
        hit.quality = super::open_index::quality_label(&hit.title);

        hits.push(hit);
    }
    hits
}

pub(super) const EXTRA: &[super::open_index::Adapter] = &[
    search_rutor,
    search_nnmclub,
    search_bitsearch,
    search_bt4g,
    search_rutracker,
    search_kinozal,
    search_soulseek,
];
