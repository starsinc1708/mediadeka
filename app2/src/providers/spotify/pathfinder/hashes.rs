use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use tokio::sync::Semaphore;
use ureq::Agent;

use super::Operation;

const SPOTIFY_WEB: &str = "https://open.spotify.com/";
const DESKTOP_BUNDLE: &str = "https://open.spotifycdn.com/cdn/build/web-player/web-player.";
const ARTIST_ROUTES_BUNDLE: &str =
    "https://open.spotifycdn.com/cdn/build/web-player/xpui-routes-artist.";
// Browse and search live outside the main desktop bundle.
const QUERY_REGISTRY: &str = "https://billowing-resonance-da83.johnwatson.workers.dev/hashes";
const DESKTOP_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/138.0.0.0 Safari/537.36";
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const REJECTION_COOLDOWN: Duration = Duration::from_secs(60);
const PAGE_LIMIT: u64 = 1024 * 1024;
const BUNDLE_LIMIT: u64 = 12 * 1024 * 1024;
const REGISTRY_MAX_OPERATIONS: usize = 32;

static DISCOVERY: Semaphore = Semaphore::const_new(1);
static BUNDLE: Mutex<Option<(Instant, Arc<String>)>> = Mutex::new(None);
static ARTIST_BUNDLE: Mutex<Option<(Instant, Arc<String>)>> = Mutex::new(None);
static HOME: Mutex<Option<Discovered>> = Mutex::new(None);
static BROWSE: Mutex<Option<Discovered>> = Mutex::new(None);
static SEARCH: Mutex<Option<Discovered>> = Mutex::new(None);
static ARTIST: Mutex<Option<Discovered>> = Mutex::new(None);
static ARTIST_DISCOGRAPHY_OVERVIEW: Mutex<Option<Discovered>> = Mutex::new(None);
static ARTIST_DISCOGRAPHY: Mutex<Option<Discovered>> = Mutex::new(None);
static ALBUM: Mutex<Option<Discovered>> = Mutex::new(None);

#[derive(Clone)]
struct Discovered {
    when: Instant,
    value: String,
    rejected: bool,
}

impl Discovered {
    fn fresh(&self) -> bool {
        self.when.elapsed()
            < if self.rejected {
                REJECTION_COOLDOWN
            } else {
                MAX_AGE
            }
    }

    fn usable(self) -> Option<String> {
        (!self.rejected).then_some(self.value)
    }
}

fn operation_slot(operation: Operation) -> &'static Mutex<Option<Discovered>> {
    match operation {
        Operation::Home => &HOME,
        Operation::BrowsePage => &BROWSE,
        Operation::Search => &SEARCH,
        Operation::Artist => &ARTIST,
        Operation::ArtistDiscographyOverview => &ARTIST_DISCOGRAPHY_OVERVIEW,
        Operation::ArtistDiscography { .. } => &ARTIST_DISCOGRAPHY,
        Operation::Album { .. } => &ALBUM,
    }
}

pub(super) async fn get(operation: Operation, rejected: Option<String>) -> Option<String> {
    let slot = operation_slot(operation);
    if let Some(rejected) = rejected.as_deref() {
        mark_rejected(slot, rejected, Instant::now() - REJECTION_COOLDOWN);
    }
    get_with(slot, rejected, move |rejected| {
        discover(operation, rejected)
    })
    .await
}

pub(super) fn reject(operation: Operation, rejected: &str) {
    mark_rejected(operation_slot(operation), rejected, Instant::now());
}

fn mark_rejected(slot: &Mutex<Option<Discovered>>, rejected: &str, when: Instant) {
    let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(hash) = slot
        .as_mut()
        .filter(|hash| hash.value == rejected && !hash.rejected)
    {
        hash.when = when;
        hash.rejected = true;
    }
}

async fn get_with(
    slot: &'static Mutex<Option<Discovered>>,
    rejected: Option<String>,
    discover: impl FnOnce(Option<&str>) -> Option<String> + Send + 'static,
) -> Option<String> {
    if let Some(hash) = cached(slot, rejected.as_deref()).filter(Discovered::fresh) {
        return hash.usable();
    }

    run_discovery(move || {
        let cached = cached(slot, rejected.as_deref());
        if let Some(hash) = cached.clone().filter(Discovered::fresh) {
            return hash.usable();
        }
        let rejected = rejected.or_else(|| {
            cached
                .as_ref()
                .filter(|hash| hash.rejected)
                .map(|hash| hash.value.clone())
        });
        let (value, rejected) =
            match discover(rejected.as_deref()).filter(|value| rejected.as_ref() != Some(value)) {
                Some(value) => (value, false),
                None => match rejected {
                    Some(rejected) => (rejected, true),
                    None => return cached.and_then(Discovered::usable),
                },
            };
        let hash = Discovered {
            when: Instant::now(),
            value,
            rejected,
        };
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(hash.clone());
        hash.usable()
    })
    .await
    .flatten()
}

fn cached(slot: &Mutex<Option<Discovered>>, rejected: Option<&str>) -> Option<Discovered> {
    slot.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .filter(|hash| hash.rejected || rejected != Some(&hash.value))
}

async fn run_discovery<T: Send + 'static>(
    attempt: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let permit = DISCOVERY.acquire().await.ok()?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        attempt()
    })
    .await
    .ok()
}

fn discover(operation: Operation, rejected: Option<&str>) -> Option<String> {
    let agent = crate::providers::transport::agent();
    if matches!(
        operation,
        Operation::ArtistDiscographyOverview | Operation::ArtistDiscography { .. }
    ) {
        let route = bundle_script(
            &agent,
            &ARTIST_BUNDLE,
            artist_routes_bundle,
            PAGE_LIMIT,
            operation.name(),
            rejected,
        )?;
        return query_hash(&route, operation.name()).map(str::to_owned);
    }
    if let Some(script) = bundle_script(
        &agent,
        &BUNDLE,
        |page| desktop_bundle(page).map(str::to_owned),
        BUNDLE_LIMIT,
        operation.name(),
        rejected,
    ) && let Some(hash) = query_hash(&script, operation.name())
    {
        return Some(hash.to_owned());
    }
    if matches!(operation, Operation::Home) {
        return None;
    }
    let registry = public_text(&agent, QUERY_REGISTRY, PAGE_LIMIT)?;
    let value: Value = serde_json::from_str(&registry).ok()?;
    registry_hash(&value, operation.name())
}

fn bundle_script(
    agent: &Agent,
    slot: &Mutex<Option<(Instant, Arc<String>)>>,
    find: impl FnOnce(&str) -> Option<String>,
    limit: u64,
    operation: &str,
    rejected: Option<&str>,
) -> Option<Arc<String>> {
    if let Some(script) = cached_bundle(slot, operation, rejected) {
        return Some(script);
    }
    let page = public_text(agent, SPOTIFY_WEB, PAGE_LIMIT)?;
    let script = Arc::new(public_text(agent, &find(&page)?, limit)?);
    *slot.lock().unwrap_or_else(PoisonError::into_inner) =
        Some((Instant::now(), Arc::clone(&script)));
    Some(script)
}

fn cached_bundle(
    slot: &Mutex<Option<(Instant, Arc<String>)>>,
    operation: &str,
    rejected: Option<&str>,
) -> Option<Arc<String>> {
    let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(rejected) = rejected
        && slot
            .as_ref()
            .is_some_and(|(_, script)| query_hash(script, operation) == Some(rejected))
    {
        *slot = None;
    }
    slot.as_ref()
        .filter(|(when, _)| when.elapsed() < MAX_AGE)
        .map(|(_, script)| Arc::clone(script))
}

fn registry_hash(value: &Value, operation: &str) -> Option<String> {
    const OPERATIONS: [&str; 5] = [
        "home",
        "browsePage",
        "searchDesktop",
        "queryArtistOverview",
        "getAlbum",
    ];
    if !OPERATIONS.contains(&operation) {
        return None;
    }
    let operations = value["operations"].as_object()?;
    if operations.len() > REGISTRY_MAX_OPERATIONS {
        return None;
    }
    operations
        .get(operation)?
        .as_str()
        .filter(|hash| valid_digest(hash))
        .map(str::to_owned)
}

fn public_text(agent: &Agent, url: &str, limit: u64) -> Option<String> {
    let mut response = agent
        .get(url)
        .header("User-Agent", DESKTOP_USER_AGENT)
        .call()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_string()
        .ok()
}

fn desktop_bundle(html: &str) -> Option<&str> {
    html.split('"').find(|url| {
        url.strip_prefix(DESKTOP_BUNDLE)
            .and_then(|name| name.strip_suffix(".js"))
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
    })
}

fn artist_routes_bundle(html: &str) -> Option<String> {
    let (_, tag) = html.split_once("id=\"__CDN_FILE_URLS__\"")?;
    let (_, content) = tag.split_once('>')?;
    let (encoded, _) = content.split_once("</script>")?;
    let manifest: Value = serde_json::from_slice(&STANDARD.decode(encoded.trim()).ok()?).ok()?;
    let mut bundles = manifest
        .as_object()?
        .values()
        .filter_map(Value::as_str)
        .filter(|url| {
            url.strip_prefix(ARTIST_ROUTES_BUNDLE)
                .and_then(|path| path.strip_suffix(".js"))
                .is_some_and(|hash| {
                    hash.len() == 8 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
        });
    let bundle = bundles.next()?;
    bundles
        .all(|other| other == bundle)
        .then(|| bundle.to_owned())
}

fn query_hash<'a>(script: &'a str, operation: &str) -> Option<&'a str> {
    let marker = format!("\"{operation}\",\"query\",\"");
    let (_, tail) = script.split_once(&marker)?;
    let (hash, _) = tail.split_once('"')?;
    valid_digest(hash).then_some(hash)
}

fn valid_digest(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn artist_discography_digest_comes_from_the_artist_route() {
        let manifest = serde_json::json!({
            "1": format!("{DESKTOP_BUNDLE}a7dfa184.js"),
            "2": "/xpui-routes-artist.07804647.js",
            "3": format!("{ARTIST_ROUTES_BUNDLE}07804647.js")
        });
        let encoded = STANDARD.encode(manifest.to_string());
        let page =
            format!("<script id=\"__CDN_FILE_URLS__\" type=\"text/plain\">{encoded}</script>");
        assert_eq!(
            artist_routes_bundle(&page).as_deref(),
            manifest["3"].as_str()
        );
    }

    #[tokio::test]
    async fn queued_hash_read_reuses_the_completed_discovery() {
        static SLOT: Mutex<Option<Discovered>> = Mutex::new(None);
        let calls = Arc::new(AtomicUsize::new(0));
        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let first_calls = Arc::clone(&calls);
        let first = tokio::spawn(get_with(&SLOT, None, move |_| {
            first_calls.fetch_add(1, Ordering::Relaxed);
            entered.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(3)).unwrap();
            Some("ab".repeat(32))
        }));
        started.await.unwrap();
        let second_calls = Arc::clone(&calls);
        let second = get_with(&SLOT, None, move |_| {
            second_calls.fetch_add(1, Ordering::Relaxed);
            Some("ab".repeat(32))
        });
        tokio::pin!(second);
        assert!(
            tokio::time::timeout(Duration::from_millis(30), &mut second)
                .await
                .is_err()
        );
        release.send(()).unwrap();
        assert_eq!(first.await.unwrap(), Some("ab".repeat(32)));
        assert_eq!(second.await, Some("ab".repeat(32)));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn cancelled_hash_reader_still_publishes_its_discovery() {
        static SLOT: Mutex<Option<Discovered>> = Mutex::new(None);
        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let first = tokio::spawn(get_with(&SLOT, None, move |_| {
            entered.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(3)).unwrap();
            Some("cd".repeat(32))
        }));
        started.await.unwrap();
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        let second = get_with(&SLOT, None, |_| {
            panic!("the completed blocking discovery must publish before releasing its permit")
        });
        tokio::pin!(second);
        assert!(
            tokio::time::timeout(Duration::from_millis(30), &mut second)
                .await
                .is_err()
        );
        release.send(()).unwrap();
        assert_eq!(second.await, Some("cd".repeat(32)));
    }

    #[tokio::test]
    async fn hash_refresh_preserves_only_non_rejected_stale_fallbacks() {
        static SLOT: Mutex<Option<Discovered>> = Mutex::new(None);
        *SLOT.lock().unwrap() = Some(Discovered {
            when: Instant::now() - MAX_AGE,
            value: "ef".repeat(32),
            rejected: false,
        });
        assert_eq!(get_with(&SLOT, None, |_| None).await, Some("ef".repeat(32)));
        assert!(
            get_with(&SLOT, Some("ef".repeat(32)), |_| Some("ef".repeat(32)))
                .await
                .is_none()
        );
        assert_eq!(
            get_with(&SLOT, None, |_| panic!(
                "cooldown must prevent another discovery"
            ))
            .await,
            None
        );
        SLOT.lock().unwrap().as_mut().unwrap().when -= REJECTION_COOLDOWN;
        assert_eq!(
            get_with(&SLOT, None, |rejected| {
                assert_eq!(rejected, Some("ef".repeat(32).as_str()));
                Some("ab".repeat(32))
            })
            .await,
            Some("ab".repeat(32))
        );
        assert_eq!(
            get_with(&SLOT, Some("ef".repeat(32)), |_| panic!("reuse fresh hash")).await,
            Some("ab".repeat(32))
        );
    }

    #[test]
    fn rejection_invalidates_only_the_bundle_containing_the_rejected_operation_hash() {
        let operation = Operation::ArtistDiscography { offset: 0 }.name();
        let old = "ab".repeat(32);
        let new = "cd".repeat(32);
        let entry = |digest: &str| {
            (
                Instant::now(),
                Arc::new(format!("\"{operation}\",\"query\",\"{digest}\"")),
            )
        };
        let slot = Mutex::new(Some(entry(&old)));
        assert!(cached_bundle(&slot, operation, Some(&old)).is_none());
        *slot.lock().unwrap() = Some(entry(&new));
        assert!(cached_bundle(&slot, operation, Some(&old)).is_some());
    }

    #[tokio::test]
    async fn cancelling_discovery_keeps_its_slot_until_the_reader_exits() {
        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let first = tokio::spawn(run_discovery(move || {
            entered.send(()).unwrap();
            blocked.recv().unwrap();
        }));

        started.await.unwrap();
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        let next = tokio::spawn(run_discovery(|| 2));
        assert_eq!(DISCOVERY.available_permits(), 0);
        release.send(()).unwrap();
        assert_eq!(next.await.unwrap(), Some(2));
    }

    #[test]
    fn discovers_https_desktop_bundle_and_valid_persisted_query() {
        let url = format!("{DESKTOP_BUNDLE}abcdef.js");
        let html = format!(
            r#"<script src="https://example.org/web-player.abc.js"></script><script src="{url}"></script>"#
        );
        assert_eq!(desktop_bundle(&html), Some(url.as_str()));
        assert!(desktop_bundle(r#"<script src="https://open.spotifycdn.com/cdn/build/web-player/web-player.bad.js/other.js"></script>"#).is_none());
        let digest = "9f".repeat(32);
        assert_eq!(
            query_hash(
                &format!(r#"new Query("home","query","{digest}",null)"#),
                "home"
            ),
            Some(digest.as_str())
        );
        assert!(query_hash(r#"new Query("home","query","no")"#, "home").is_none());
    }

    #[test]
    fn the_registry_only_supplies_well_formed_hashes_for_known_operations() {
        let digest = "ab".repeat(32);
        let value = serde_json::json!({
            "operations": {
                "searchDesktop": digest,
                "getAlbum": "not-a-digest",
                "unknownOperation": "cd".repeat(32),
            }
        });
        assert_eq!(
            registry_hash(&value, "searchDesktop"),
            Some("ab".repeat(32))
        );
        assert!(registry_hash(&value, "getAlbum").is_none());
        assert!(registry_hash(&value, "unknownOperation").is_none());
        assert!(registry_hash(&value, "queryArtistOverview").is_none());
        let too_many = serde_json::json!({
            "operations": (0..=REGISTRY_MAX_OPERATIONS)
                .map(|index| (format!("operation{index}"), Value::String("ef".repeat(32))))
                .collect::<serde_json::Map<_, _>>()
        });
        assert!(registry_hash(&too_many, "operation0").is_none());
        assert!(registry_hash(&serde_json::json!({"operations": []}), "home").is_none());
    }

    #[test]
    fn the_registry_endpoint_is_https_and_pinned() {
        let url = url::Url::parse(QUERY_REGISTRY).unwrap();
        assert_eq!(url.scheme(), "https");
        assert_eq!(
            url.host_str(),
            Some("billowing-resonance-da83.johnwatson.workers.dev")
        );
        assert_eq!(url.path(), "/hashes");
    }

    #[test]
    #[ignore = "reads the public Spotify desktop bundle and Sonora query registry"]
    fn live_discovers_spotify_home_query_digests() {
        for operation in [
            Operation::Home,
            Operation::BrowsePage,
            Operation::Search,
            Operation::Artist,
            Operation::Album { offset: 0 },
        ] {
            assert!(discover(operation, None).is_some(), "{}", operation.name());
        }
    }
}
