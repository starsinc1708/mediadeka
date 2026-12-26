use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use super::http::SearchHttp;
use serde_json::Value;

use super::{PreparedSearch, TorrentSearchQuery, check_cancelled, torrent_search::OpenReleaseHit};

const TRACKERS: &[&str] = &[
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://open.stealth.si:80/announce",
    "udp://tracker.torrent.eu.org:451/announce",
];

pub(crate) fn search_terms(query: &TorrentSearchQuery) -> Vec<String> {
    let artist = query.artist.as_deref().map(str::trim).unwrap_or("");
    let album = query.album.as_deref().map(str::trim).unwrap_or("");
    let track = query.track.as_deref().map(str::trim).unwrap_or("");
    let edition = query.edition.as_deref().map(str::trim).unwrap_or("");
    let year = query.year.map(|year| year.to_string()).unwrap_or_default();
    let mut terms = Vec::new();
    if artist.is_empty() && album.is_empty() && track.is_empty() {
        return terms;
    }
    let mut add = |fields: &[&str]| {
        let term = fields
            .iter()
            .copied()
            .filter(|field| !field.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !term.is_empty() && !terms.contains(&term) {
            terms.push(term);
        }
    };
    add(&[artist, album, track, edition, &year]);
    if !track.is_empty() {
        add(&[artist, track]);
        if album.is_empty() {
            add(&[track]);
        }
    } else if !album.is_empty() {
        add(&[artist, album]);
        add(&[artist]);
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

fn search_apibay(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let Some(agent) = http.agent() else {
        return Vec::new();
    };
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
    let Some(value) = http.json(response.body_mut()) else {
        return Vec::new();
    };
    let Some(rows) = value.as_array() else {
        return Vec::new();
    };
    rows.iter()
        .take(64)
        .take_while(|_| !http.stopped())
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

fn search_torrents_csv(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let Some(agent) = http.agent() else {
        return Vec::new();
    };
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
    let Some(value) = http.json(response.body_mut()) else {
        return Vec::new();
    };
    let rows = value
        .get("torrents")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .take(64)
        .take_while(|_| !http.stopped())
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

fn search_knaben(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let Some(agent) = http.agent() else {
        return Vec::new();
    };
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
    let Some(value) = http.json(response.body_mut()) else {
        return Vec::new();
    };
    let rows = value
        .get("hits")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .take(64)
        .take_while(|_| !http.stopped())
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
                id: if link.is_empty() { hash } else { link },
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

fn search_archive(http: &SearchHttp, text: &str) -> Vec<OpenReleaseHit> {
    let cleaned = text.replace(
        [
            '+', '-', '!', '(', ')', '{', '}', '[', ']', '^', '"', '~', '*', '?', ':', '\\', '/',
            '&', '|',
        ],
        " ",
    );
    let Some(agent) = http.agent() else {
        return Vec::new();
    };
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
    let Some(value) = http.json(response.body_mut()) else {
        return Vec::new();
    };
    let rows = value
        .get("response")
        .and_then(|response| response.get("docs"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .take(64)
        .take_while(|_| !http.stopped())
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
        .filter(|token| !token.is_empty())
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
    }
    if let Some(track) = query.track.as_deref() {
        result.extend(tokens(track));
    }
    if let Some(edition) = query.edition.as_deref() {
        result.extend(tokens(edition));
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

pub(super) type Adapter = fn(&SearchHttp, &str) -> Vec<OpenReleaseHit>;
const PRIMARY: &[Adapter] = &[
    search_apibay,
    search_torrents_csv,
    search_knaben,
    search_archive,
];
const SEARCH_LIMIT: usize = 4;
const SOURCE_COUNT: usize = PRIMARY.len() + super::open_sources::EXTRA.len();
const BUDGET: Duration = Duration::from_secs(10);

struct Task {
    source: usize,
    adapter: Adapter,
    http: SearchHttp,
    text: Arc<str>,
    results: mpsc::Sender<Vec<OpenReleaseHit>>,
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Task>,
    active: HashSet<usize>,
    #[cfg(test)]
    closed: bool,
}

#[derive(Default)]
struct Pool {
    queue: Mutex<Queue>,
    ready: Condvar,
}

impl Pool {
    fn start() -> Result<Arc<Self>, String> {
        let pool = Arc::new(Self::default());
        let mut started = 0;
        for index in 0..SEARCH_LIMIT {
            let worker = pool.clone();
            if thread::Builder::new()
                .name(format!("open-search-{index}"))
                .spawn(move || worker.work())
                .is_ok()
            {
                started += 1;
            }
        }
        if started == 0 {
            return Err("open search unavailable".into());
        }
        Ok(pool)
    }

    fn work(&self) {
        loop {
            let task = {
                let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
                loop {
                    #[cfg(test)]
                    if queue.closed {
                        return;
                    }
                    queue.pending.retain(|task| !task.http.stopped());
                    if let Some(position) = queue
                        .pending
                        .iter()
                        .position(|task| !queue.active.contains(&task.source))
                        && let Some(task) = queue.pending.remove(position)
                    {
                        queue.active.insert(task.source);
                        break task;
                    }
                    queue = self
                        .ready
                        .wait(queue)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            let rows = std::panic::catch_unwind(|| (task.adapter)(&task.http, &task.text))
                .unwrap_or_default();
            {
                let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
                queue.active.remove(&task.source);
            }
            self.ready.notify_all();
            if !task.http.stopped() {
                let _ = task.results.send(rows);
            }
        }
    }

    fn submit(&self, tasks: Vec<Task>) -> Result<(), String> {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.pending.retain(|task| !task.http.stopped());
        if queue.pending.len() + tasks.len() > SEARCH_LIMIT * SOURCE_COUNT {
            return Err("open search busy".into());
        }
        queue.pending.extend(tasks);
        self.ready.notify_all();
        Ok(())
    }
}

fn run_term(
    pool: &Pool,
    text: &str,
    stop: &AtomicBool,
    deadline: Instant,
) -> Result<Vec<OpenReleaseHit>, String> {
    let (sender, receiver) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let text: Arc<str> = text.into();
    let extra_deadline = deadline.min(Instant::now() + Duration::from_secs(8));
    let tasks = PRIMARY
        .iter()
        .chain(super::open_sources::EXTRA)
        .enumerate()
        .map(|(source, &adapter)| Task {
            source,
            adapter,
            text: text.clone(),
            results: sender.clone(),
            http: SearchHttp {
                deadline: if source < PRIMARY.len() {
                    deadline
                } else {
                    extra_deadline
                },
                cancelled: cancelled.clone(),
            },
        })
        .collect();
    drop(sender);
    pool.submit(tasks)?;
    collect_term(pool, receiver, stop, deadline, &cancelled)
}

fn collect_term(
    pool: &Pool,
    receiver: mpsc::Receiver<Vec<OpenReleaseHit>>,
    stop: &AtomicBool,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<Vec<OpenReleaseHit>, String> {
    let mut hits = Vec::new();
    while !stop.load(Ordering::Acquire) {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        match receiver.recv_timeout(remaining.min(Duration::from_millis(25))) {
            Ok(rows) => hits.extend(rows),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    cancelled.store(true, Ordering::Release);
    pool.queue
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .pending
        .retain(|task| !task.http.stopped());
    pool.ready.notify_all();
    check_cancelled(stop)?;
    Ok(hits)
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
        let relevance = right.match_score.total_cmp(&left.match_score);
        if !relevance.is_eq() {
            return relevance;
        }
        if kind == 1 {
            let left_lossless = tier(left) >= 4;
            let right_lossless = tier(right) >= 4;
            right_lossless
                .cmp(&left_lossless)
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

fn compatible(query: &TorrentSearchQuery, hit: &OpenReleaseHit) -> bool {
    use crate::music::identity::version_markers;
    let requested: std::collections::BTreeSet<_> =
        [&query.artist, &query.album, &query.track, &query.edition]
            .into_iter()
            .flatten()
            .flat_map(|field| version_markers(field))
            .collect();
    if hit.title.len() > 1024
        || hit.title.trim().is_empty()
        || version_markers(&hit.title) != requested
    {
        return false;
    }
    if let Some(year) = query.year {
        let dates = tokens(&hit.title)
            .into_iter()
            .filter_map(|word| word.parse::<u16>().ok())
            .filter(|value| (1900..=2100).contains(value))
            .collect::<Vec<_>>();
        if (hit.year != 0 && hit.year != u32::from(year))
            || (!dates.is_empty() && !dates.contains(&year))
        {
            return false;
        }
    }
    true
}

fn matches_target(query: &TorrentSearchQuery, hit: &OpenReleaseHit, required: &[String]) -> bool {
    if required.is_empty() || !compatible(query, hit) || match_score(&hit.title, required) < 1.0 {
        return false;
    }
    let title = tokens(&hit.title);
    if let Some(track) = query
        .track
        .as_deref()
        .filter(|track| !track.trim().is_empty())
    {
        let track = tokens(track);
        if track.is_empty() || !title.windows(track.len()).any(|words| words == track) {
            return false;
        }
    }
    if let Some(year) = query.year {
        if hit.year == 0 && !title.contains(&year.to_string()) {
            return false;
        }
        if title
            .iter()
            .filter_map(|word| word.parse::<u16>().ok())
            .any(|value| (1900..=2100).contains(&value) && value != year)
        {
            return false;
        }
    }
    true
}

pub(super) fn automatic_magnets(
    query: &TorrentSearchQuery,
    hits: &[OpenReleaseHit],
) -> Vec<String> {
    let mut hashes = HashSet::new();
    let mut magnets = Vec::new();
    let required = query_tokens(query);
    for hit in hits {
        if hit.magnet.is_empty() || !matches_target(query, hit, &required) {
            continue;
        }
        let Some(params) = hit.magnet.strip_prefix("magnet:?") else {
            continue;
        };
        let Some(hash) = url::form_urlencoded::parse(params.as_bytes())
            .find(|(key, _)| key == "xt")
            .and_then(|(_, value)| {
                value
                    .to_ascii_lowercase()
                    .strip_prefix("urn:btih:")
                    .map(str::to_owned)
            })
            .filter(|hash| hash.len() == 40 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        else {
            continue;
        };
        if hashes.insert(hash.clone()) {
            magnets.push(magnet(&hash, &hit.title));
        }
    }
    magnets
}

pub(super) fn search_queued(
    query: &TorrentSearchQuery,
    stop: &AtomicBool,
    preference: Option<&str>,
    enqueued: Instant,
) -> Result<Vec<OpenReleaseHit>, String> {
    static POOL: OnceLock<Result<Arc<Pool>, String>> = OnceLock::new();
    PreparedSearch::parse(query)?;
    check_cancelled(stop)?;
    let deadline = enqueued.min(Instant::now()) + BUDGET;
    if Instant::now() >= deadline {
        return Err("open search timeout".into());
    }
    let pool = POOL
        .get_or_init(Pool::start)
        .as_ref()
        .map_err(Clone::clone)?;
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    for term in search_terms(query) {
        check_cancelled(stop)?;
        if Instant::now() >= deadline {
            break;
        }
        let rows = run_term(pool, &term, stop, deadline)?;
        for row in rows {
            check_cancelled(stop)?;
            if compatible(query, &row) && seen.insert((row.source.clone(), row.id.clone())) {
                hits.push(row);
            }
        }
        if Instant::now() >= deadline || automatic_magnets(query, &hits).len() >= 3 {
            break;
        }
    }
    if hits.is_empty() && Instant::now() >= deadline {
        return Err("open search timeout".into());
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
    check_cancelled(stop)?;
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saturated_pool_reclaims_pending_batches_before_active_reads_drain() {
        fn stalled(http: &SearchHttp, _: &str) -> Vec<OpenReleaseHit> {
            while !http.stopped() {
                thread::sleep(Duration::from_millis(2));
            }
            Vec::new()
        }

        let pool = Pool::start().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let submit = |count, adapter: Adapter| {
            let cancelled = Arc::new(AtomicBool::new(false));
            let (sender, receiver) = mpsc::channel();
            let tasks = (0..count)
                .map(|source| Task {
                    source,
                    adapter,
                    text: Arc::from(""),
                    http: SearchHttp {
                        deadline,
                        cancelled: cancelled.clone(),
                    },
                    results: sender.clone(),
                })
                .collect();
            pool.submit(tasks).map(|()| (cancelled, receiver))
        };
        let (active, waiting) = submit(SEARCH_LIMIT, stalled).unwrap();
        let limit = Instant::now() + Duration::from_secs(2);
        while pool.queue.lock().unwrap().active.len() != SEARCH_LIMIT {
            assert!(Instant::now() < limit);
            thread::sleep(Duration::from_millis(2));
        }
        let stop = AtomicBool::new(true);
        for _ in 0..5 {
            let results = thread::scope(|scope| {
                let workers = (0..20)
                    .map(|_| scope.spawn(|| submit(SOURCE_COUNT, stalled)))
                    .collect::<Vec<_>>();
                workers
                    .into_iter()
                    .map(|worker| worker.join().unwrap())
                    .collect::<Vec<_>>()
            });
            assert_eq!(
                results.iter().filter(|result| result.is_ok()).count(),
                SEARCH_LIMIT
            );
            assert_eq!(
                pool.queue.lock().unwrap().pending.len(),
                SEARCH_LIMIT * SOURCE_COUNT
            );
            for result in results {
                match result {
                    Ok((cancelled, receiver)) => {
                        assert!(
                            collect_term(&pool, receiver, &stop, deadline, &cancelled).is_err()
                        );
                    }
                    Err(error) => assert_eq!(error, "open search busy"),
                }
            }
            let queue = pool.queue.lock().unwrap();
            assert!(queue.pending.is_empty());
            assert_eq!(queue.active.len(), SEARCH_LIMIT);
        }
        let (expired, receiver) = submit(SOURCE_COUNT, stalled).unwrap();
        assert!(
            collect_term(
                &pool,
                receiver,
                &AtomicBool::new(false),
                Instant::now(),
                &expired
            )
            .unwrap()
            .is_empty()
        );
        assert!(pool.queue.lock().unwrap().pending.is_empty());
        assert!(collect_term(&pool, waiting, &stop, deadline, &active).is_err());
        let limit = Instant::now() + Duration::from_secs(1);
        while !pool.queue.lock().unwrap().active.is_empty() {
            assert!(Instant::now() < limit);
            thread::sleep(Duration::from_millis(2));
        }
        let (_, retry) = submit(SOURCE_COUNT, |_, _| Vec::new()).unwrap();
        for _ in 0..SOURCE_COUNT {
            retry.recv_timeout(Duration::from_secs(1)).unwrap();
        }
        let mut queue = pool.queue.lock().unwrap();
        assert!(queue.pending.is_empty() && queue.active.is_empty());
        queue.closed = true;
        pool.ready.notify_all();
    }

    #[test]
    fn search_pool_limits_sources_and_drains_after_cancel() {
        fn stalled(http: &SearchHttp, _: &str) -> Vec<OpenReleaseHit> {
            while !http.stopped() {
                thread::sleep(Duration::from_millis(5));
            }
            Vec::new()
        }

        let pool = Pool::start().unwrap();
        let cancelled = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let deadline = Instant::now() + Duration::from_secs(5);
        let task = |source| Task {
            source,
            adapter: stalled,
            text: Arc::from(""),
            http: SearchHttp {
                deadline,
                cancelled: cancelled.clone(),
            },
            results: sender.clone(),
        };
        pool.submit([0, 0, 1, 1, 2, 2, 3, 3, 4, 4].map(task).into())
            .unwrap();
        let limit = Instant::now() + Duration::from_secs(2);
        loop {
            let queue = pool.queue.lock().unwrap();
            if queue.active.len() == SEARCH_LIMIT {
                assert_eq!(queue.pending.len(), 6);
                break;
            }
            assert!(Instant::now() < limit);
            drop(queue);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(pool.submit((0..50).map(task).collect()).is_err());
        drop(sender);
        let stop = AtomicBool::new(true);
        assert!(collect_term(&pool, receiver, &stop, deadline, &cancelled).is_err());
        let limit = Instant::now() + Duration::from_millis(500);
        loop {
            let mut queue = pool.queue.lock().unwrap();
            if queue.active.is_empty() && queue.pending.is_empty() {
                queue.closed = true;
                pool.ready.notify_all();
                break;
            }
            assert!(Instant::now() < limit);
            drop(queue);
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn expired_queue_budget_prevents_dispatch() {
        let query = TorrentSearchQuery {
            artist: Some("Artist".into()),
            ..Default::default()
        };
        assert_eq!(
            search_queued(
                &query,
                &AtomicBool::new(false),
                None,
                Instant::now() - BUDGET
            )
            .unwrap_err(),
            "open search timeout"
        );
    }

    #[test]
    fn compilation_search_keeps_track_in_terms_and_score() {
        let query = TorrentSearchQuery {
            artist: Some("Quartz".into()),
            album: Some("Orbit".into()),
            track: Some("Amber".into()),
            ..Default::default()
        };
        assert_eq!(search_terms(&query), ["Quartz Orbit Amber", "Quartz Amber"]);
        let required = query_tokens(&query);
        let wrong = OpenReleaseHit {
            title: "Quartz Orbit Birch FLAC".into(),
            ..Default::default()
        };
        let exact = OpenReleaseHit {
            title: "Quartz Orbit Amber MP3".into(),
            ..Default::default()
        };
        assert!(match_score(&exact.title, &required) > match_score(&wrong.title, &required));
        assert!(!matches_target(&query, &wrong, &required));
        assert!(matches_target(&query, &exact, &required));
    }

    #[test]
    fn exact_recording_requires_version_and_year_evidence() {
        let query = TorrentSearchQuery {
            artist: Some("Quartz".into()),
            album: Some("Orbit".into()),
            track: Some("Amber Sun".into()),
            edition: Some("Live".into()),
            year: Some(2021),
        };
        assert_eq!(search_terms(&query)[0], "Quartz Orbit Amber Sun Live 2021");
        let required = query_tokens(&query);
        let row = |title: &str, year| OpenReleaseHit {
            title: title.into(),
            year,
            ..Default::default()
        };
        for candidate in [
            row("Quartz Orbit Birch Live 2021 FLAC", 0),
            row("Quartz Orbit Sun Amber Live 2021 FLAC", 0),
            row("Quartz Orbit Amber Sun 2021 FLAC", 0),
            row("Quartz Orbit Amber Sun Live 2020 FLAC", 0),
            row("Quartz Orbit Amber Sun Live 2021 FLAC", 2020),
            row("Quartz Orbit Amber Sun Live FLAC", 0),
            row("Quartz Orbit Amber Sun Live 2020-2021 FLAC", 0),
        ] {
            assert!(
                !matches_target(&query, &candidate, &required),
                "{}",
                candidate.title
            );
        }
        assert!(matches_target(
            &query,
            &row("Quartz Orbit Amber Sun Live MP3", 2021),
            &required
        ));
        assert!(matches_target(
            &query,
            &row("Quartz Orbit Amber Sun Live 2021 MP3", 0),
            &required
        ));
    }

    #[test]
    fn compilation_magnets_exclude_other_tracks_and_versions() {
        let query = TorrentSearchQuery {
            artist: Some("Quartz".into()),
            album: Some("Orbit".into()),
            track: Some("Amber".into()),
            edition: Some("Live".into()),
            year: Some(2021),
        };
        let row = |title: &str, hash: &str| OpenReleaseHit {
            title: title.into(),
            magnet: magnet(&hash.repeat(40), title),
            ..Default::default()
        };
        let exact = row("Quartz Orbit Amber Live 2021 MP3", "a");
        let hits = [
            row("Quartz Orbit Birch Live 2021 FLAC", "b"),
            row("Quartz Orbit Amber 2021 FLAC", "c"),
            row("Quartz Orbit Amber Live 2020 FLAC", "d"),
            exact.clone(),
        ];
        assert_eq!(automatic_magnets(&query, &hits), vec![exact.magnet]);
    }

    #[test]
    fn edition_and_year_gate_quality() {
        let query = TorrentSearchQuery {
            artist: Some("Кино".into()),
            album: Some("Группа крови".into()),
            year: Some(1988),
            ..Default::default()
        };
        let row = |title: &str| OpenReleaseHit {
            title: title.into(),
            quality: quality_label(title),
            ..Default::default()
        };
        assert!(compatible(&query, &row("Кино Группа крови 1988 MP3")));
        for title in [
            "Кино Группа крови 1988 Концерт FLAC",
            "Кино Группа крови 1988 Remastered FLAC",
            "Кино Группа крови 1990 FLAC",
        ] {
            assert!(!compatible(&query, &row(title)), "{title}");
        }
    }

    #[test]
    fn studio_precedes_live_and_requires_matching_recording() {
        let mut query = TorrentSearchQuery {
            artist: Some("Кино".into()),
            track: Some("Группа крови".into()),
            ..Default::default()
        };
        let row = |title: &str, hash: &str| OpenReleaseHit {
            title: title.into(),
            quality: quality_label(title),
            magnet: magnet(&hash.repeat(40), title),
            ..Default::default()
        };
        let live = row("Кино Группа крови Live FLAC", "a");
        let studio = row("Кино Группа крови MP3 320", "b");
        let mut rows = vec![
            live.clone(),
            row("Чужая Группа крови FLAC", "c"),
            studio.clone(),
            studio.clone(),
            row("Кино Группа крови FLAC", "z"),
        ];
        for preference in ["lossless", "maximum", "space-saver", "ask"] {
            apply_preference(&mut rows, Some(preference));
            assert_eq!(
                automatic_magnets(&query, &rows),
                vec![studio.magnet.clone()]
            );
        }
        query.edition = Some("Live".into());
        assert_eq!(automatic_magnets(&query, &rows), vec![live.magnet]);
    }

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
