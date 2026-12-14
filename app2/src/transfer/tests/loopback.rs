use super::*;
use crate::providers::{
    Capabilities, Credentials, Profile, SpotifySessionCredentials, use_spotify_loopback_for_test,
    yandex::test_server,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
    time::Duration,
};

const SONG: &str = "1234567890123456789012";
const OTHER: &str = "2234567890123456789012";
const CHILD: &str = "MEDIADEKA_TRANSFER_CHILD";

#[derive(Default)]
struct State {
    rejected: bool,
    staged: String,
    quota: bool,
    quota_calls: usize,
    spotify: bool,
    yandex: bool,
    writes: usize,
    searches: usize,
    playlist: Vec<String>,
    created: bool,
    limited: std::collections::HashMap<String, std::time::Instant>,
    reverse: Vec<String>,
    revision: usize,
    batches: Vec<usize>,
    changed_target: bool,
    confirmed_day: bool,
}

fn spotify(id: &str, title: &str) -> Value {
    json!({"id":id,"name":title,"artists":[{"name":"Ensemble"}],"duration_ms":181000,"explicit":false})
}

fn yandex(id: u32, title: &str) -> Value {
    json!({"id":id,"title":title,"artists":[{"id":30,"name":"Ensemble"}],"albums":[{"id":20}],"durationMs":181000,"explicit":false})
}

impl State {
    fn respond(&mut self, method: &str, url: &str, body: &str) -> (u16, Value) {
        let path = url.split('?').next().unwrap();
        if self.quota && path.starts_with("/v1/") {
            self.quota_calls += 1;
            return (
                429,
                json!({"error":{"status":429,"reason":"QUOTA_EXCEEDED"}}),
            );
        }
        if method == "POST"
            && matches!(
                path,
                "/v1/me/playlists" | "/v1/playlists/3333333333333333333333/items"
            )
        {
            let start = self.limited.entry(path.to_owned());
            match start {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(std::time::Instant::now());
                    return (429, json!({"error":{"status":429}}));
                }
                std::collections::hash_map::Entry::Occupied(slot) => {
                    assert!(slot.get().elapsed() >= Duration::from_secs(1))
                }
            }
        }
        let data = match (method, path) {
            ("POST", "/users/42/playlists/create") => {
                assert_eq!(self.revision, 0);
                assert!(body.contains("visibility=private"));
                self.revision = 1;
                self.staged = url::form_urlencoded::parse(body.as_bytes())
                    .find(|(k, _)| k == "title")
                    .unwrap()
                    .1
                    .into_owned();
                return (500, json!({"error":"lost creation acknowledgement"}));
            }
            ("GET", "/users/42/playlists/list") => {
                json!({"result":[{"uid":42,"kind":1001,"title":self.staged,"visibility":"private"}]})
            }
            ("GET", "/users/42/likes/playlists") => json!({"result":[]}),
            ("POST", "/users/42/playlists/1001/name") => {
                json!({"result":{"kind":1001,"title":"Source"}})
            }
            ("GET", "/users/42/playlists/1001") => {
                let tracks = self
                    .reverse
                    .iter()
                    .map(|t| {
                        if t == "10" {
                            yandex(10, "Night")
                        } else {
                            yandex(11, "Day")
                        }
                    })
                    .collect::<Vec<_>>();
                json!({"result":{"uid":42,"kind":1001,"title":"Source","trackCount":tracks.len(),"revision":self.revision,"tracks":tracks}})
            }
            ("POST", "/users/42/playlists/1001/change-relative") => {
                let fields = url::form_urlencoded::parse(body.as_bytes())
                    .collect::<std::collections::HashMap<_, _>>();
                assert_eq!(fields["revision"], self.revision.to_string());
                let diff: Value = serde_json::from_str(&fields["diff"]).unwrap();
                assert_eq!(diff[0]["at"], self.reverse.len());
                if self.reverse.len() == 50 && !self.rejected {
                    self.rejected = true;
                    return (400, json!({"error":"rejected before commit"}));
                }
                let rows = diff[0]["tracks"].as_array().unwrap();
                assert!(rows.len() <= 50);
                self.reverse.extend(
                    rows.iter()
                        .map(|row| row["id"].as_str().unwrap().to_owned()),
                );
                self.revision += 1;
                json!({"result":{"revision":self.revision}})
            }
            ("GET", "/v1/me/tracks") => {
                let mut items = vec![json!({"track":spotify(SONG,"Night")})];
                if self.spotify {
                    items.push(json!({"track":spotify(OTHER,"Day")}))
                }
                json!({"items":items,"next":null,"offset":0,"total":items.len()})
            }
            ("GET", "/users/42/likes/tracks") => {
                let mut day = yandex(11, "Day");
                if self.confirmed_day {
                    day["isrc"] = json!("USABC1234567");
                }
                let mut tracks = vec![day];
                if self.yandex {
                    tracks.push(yandex(10, "Night"))
                }
                json!({"result":{"library":{"tracks":tracks}}})
            }
            ("GET", "/account/status") => json!({"result":{"account":{"uid":42}}}),
            ("GET", "/search") => {
                self.searches += 1;
                let title = if self.changed_target {
                    "Night (Live)"
                } else {
                    "Night"
                };
                json!({"result":{"tracks":{"results":[yandex(10,title),yandex(11,"Day")]}}})
            }
            ("GET", "/v1/search") => {
                self.searches += 1;
                let recording = if url.contains("Night") {
                    spotify(SONG, "Night")
                } else {
                    let mut day = spotify(OTHER, "Day");
                    if self.confirmed_day {
                        day["external_ids"]["isrc"] = json!("USABC1234567");
                    }
                    day
                };
                json!({"tracks":{"items":[recording]}})
            }
            ("PUT", "/v1/me/library") => {
                assert!(url.contains(OTHER));
                self.writes += 1;
                assert!(!self.spotify);
                self.spotify = true;
                return (500, json!({"error":"lost acknowledgement"}));
            }
            ("POST", "/users/42/likes/tracks/add-multiple") => {
                assert!(body.contains("track-ids=10"), "{body}");
                self.writes += 1;
                assert!(!self.yandex);
                if self.writes == 2 {
                    return (500, json!({"error":"unavailable"}));
                }
                self.yandex = true;
                json!({"result":{"revision":2}})
            }
            ("GET", "/users/42/playlists/1000") => {
                let tracks = (0..101)
                    .map(|i| {
                        if i % 2 == 0 {
                            yandex(10, "Night")
                        } else {
                            yandex(11, "Day")
                        }
                    })
                    .collect::<Vec<_>>();
                json!({"result":{"uid":42,"kind":1000,"title":"Source","description":"Example","trackCount":101,"revision":7,"tracks":tracks}})
            }
            ("GET", "/v1/me/playlists") => json!({"items":[],"total":0,"offset":0,"next":null}),
            ("POST", "/v1/me/playlists") => {
                assert!(!self.created);
                let payload: Value = serde_json::from_str(body).unwrap();
                assert_eq!(payload["public"], false);
                assert_eq!(payload["description"], "Example");
                assert!(payload["name"].as_str().unwrap().starts_with("Mediadeka"));
                self.created = true;
                json!({"id":"3333333333333333333333"})
            }
            ("PUT", "/v1/playlists/3333333333333333333333") => {
                assert!(body.contains("Source"));
                json!({})
            }
            ("GET", "/v1/playlists/3333333333333333333333") => {
                json!({"id":"3333333333333333333333","name":"Source","owner":{"id":"fixture"},"snapshot_id":format!("v{}",self.playlist.len()),"items":{"total":self.playlist.len()}})
            }
            ("GET", "/v1/playlists/3333333333333333333333/items") => {
                let offset = if url.contains("offset=100") { 100 } else { 0 };
                let items = self
                    .playlist
                    .iter()
                    .skip(offset)
                    .take(100)
                    .map(|id| json!({"item":spotify(id,if id==SONG{"Night"}else{"Day"})}))
                    .collect::<Vec<_>>();
                let next = (offset + items.len() < self.playlist.len()).then_some(
                    "https://api.spotify.com/v1/playlists/3333333333333333333333/items?offset=100",
                );
                json!({"items":items,"total":self.playlist.len(),"offset":offset,"next":next})
            }
            ("POST", "/v1/playlists/3333333333333333333333/items") => {
                let payload: Value = serde_json::from_str(body).unwrap();
                assert_eq!(payload["position"], self.playlist.len());
                let tracks = payload["uris"].as_array().unwrap();
                self.batches.push(tracks.len());
                self.playlist.extend(tracks.iter().map(|uri| {
                    uri.as_str()
                        .unwrap()
                        .strip_prefix("spotify:track:")
                        .unwrap()
                        .to_owned()
                }));
                if self.playlist.len() == 100 {
                    return (500, json!({"error":"lost"}));
                }
                json!({"snapshot_id":"v101"})
            }
            _ => panic!("{method} {url}"),
        };
        (200, data)
    }
}

fn server(listener: TcpListener, state: Arc<Mutex<State>>) {
    for connection in listener.incoming() {
        let mut stream = connection.unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(8)))
            .unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap();
        let url = parts.next().unwrap();
        let mut size = 0;
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                break;
            }
            if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                size = value.trim().parse::<usize>().unwrap();
            }
        }
        let mut body = vec![0; size];
        reader.read_exact(&mut body).unwrap();
        let (status, json) =
            state
                .lock()
                .unwrap()
                .respond(method, url, std::str::from_utf8(&body).unwrap());
        let reply = json.to_string();
        let retry = if json["error"]["reason"] == "QUOTA_EXCEEDED" {
            "Retry-After: 86400\r\n"
        } else if status == 429 {
            "Retry-After: 1\r\n"
        } else {
            ""
        };
        write!(stream,"HTTP/1.1 {status} Test\r\n{retry}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
    }
}

struct Accounts(Store);
impl Drop for Accounts {
    fn drop(&mut self) {
        for (provider, id) in [(SP, "fixture"), (YA, "42")] {
            self.0
                .disconnect_account(provider, id, || Some(()))
                .unwrap();
        }
    }
}

fn test_accounts(store: &Store) -> (Accounts, (String, String)) {
    let pair = ("fixture".to_owned(), "42".to_owned());
    let saved = Accounts(store.clone());
    for (provider, id, credentials) in [
        (
            SP,
            &pair.0,
            Credentials::Spotify {
                client_id: "client".into(),
                access_token: "token".into(),
                refresh_token: "refresh".into(),
                access_expires_at: Some(u64::MAX),
                scope: None,
                librespot: Some(SpotifySessionCredentials {
                    username: pair.0.clone(),
                    auth_data: vec![1],
                    binding: None,
                }),
            },
        ),
        (
            YA,
            &pair.1,
            Credentials::YandexMusic {
                access_token: "token".into(),
                refresh_token: None,
                access_expires_at: None,
            },
        ),
    ] {
        let session = Session {
            provider,
            profile: Profile {
                id: id.clone(),
                name: "Test".into(),
            },
            credentials,
            capabilities: Capabilities {
                home: true,
                profile_selection: false,
                device_code: false,
            },
        };
        assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    }
    (saved, pair)
}

#[test]
fn background_likes_wait_for_the_exact_saved_choice() {
    if std::env::var(CHILD).as_deref() != Ok("background") {
        let profile = tempfile::tempdir().unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "transfer::tests::loopback::background_likes_wait_for_the_exact_saved_choice",
                "--nocapture",
            ])
            .env(CHILD, "background")
            .env(crate::profile::OVERRIDE, profile.path())
            .output()
            .unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        return;
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    use_spotify_loopback_for_test(format!("http://{address}"));
    test_server::use_loopback(address);
    let state = Arc::new(Mutex::new(State::default()));
    let wire = state.clone();
    std::thread::spawn(move || server(listener, wire));
    let store = Store::open_default().unwrap();
    let (_saved, pair) = test_accounts(&store);
    let cancel = AtomicBool::new(false);
    let direction = Direction::SpotifyToYandex;
    set_sync(Some(direction), &pair).unwrap();
    let run = || sync(&cancel, &pair, &|_, _| {}).unwrap().unwrap();
    let postponed = run();
    assert_eq!((postponed.added, postponed.skipped), (0, 1));
    assert!(postponed.errors.is_empty());
    assert_eq!(state.lock().unwrap().writes, 0);

    let request = Request {
        direction,
        likes: true,
        playlists: vec![],
    };
    let manual = preview(request.clone(), &pair, &cancel, &|_, _| {}).unwrap();
    assert_eq!(manual.rows[0].status, Status::Exact);
    assert!(manual.rows[0].selected.is_some());
    let choice = manual.choice(0).unwrap();
    assert!(save_choice(choice.clone(), &(pair.0.clone(), "other".into())).is_err());
    save_choice(choice, &pair).unwrap();

    state.lock().unwrap().changed_target = true;
    let changed = run();
    assert_eq!((changed.added, changed.skipped), (0, 1));
    assert_eq!(state.lock().unwrap().writes, 0);
    state.lock().unwrap().changed_target = false;

    let database = rusqlite::Connection::open(store.directory().join("mediadeka.sqlite3")).unwrap();
    let region = crate::music::region();
    let store_isrc =
        |provider: ProviderId, profile: &str, region: &str, track: &str, isrc: &str| {
            database
                .execute(
                    "INSERT INTO music_snapshot (provider, profile_id, region, slot, payload)
             VALUES (?1, ?2, ?3, ?4, ?5)",
                    rusqlite::params![
                        provider.as_str(),
                        profile,
                        region,
                        format!("track:{track}"),
                        json!({"reference":{"id":track},"isrc":isrc}).to_string()
                    ],
                )
                .unwrap();
        };
    store_isrc(SP, &pair.0, &region, SONG, "USABC1234567");
    store_isrc(YA, &pair.1, &region, "10", "USABC1234568");
    store_isrc(YA, &pair.1, &region, "10:20", "USABC1234567");
    store_isrc(YA, "other-account", &region, "10", "USABC1234568");
    store_isrc(YA, &pair.1, "other-region", "10", "USABC1234568");
    let conflicting = run();
    assert_eq!((conflicting.added, conflicting.skipped), (0, 1));
    assert_eq!(state.lock().unwrap().writes, 0);
    let still_manual = preview(request, &pair, &cancel, &|_, _| {}).unwrap();
    assert!(still_manual.rows[0].selected.is_some());
    database.execute(
        "DELETE FROM music_snapshot WHERE provider = 'yandex-music' AND profile_id = ?1 AND region = ?2 AND slot IN ('track:10', 'track:10:20')",
        rusqlite::params![pair.1, region],
    ).unwrap();
    drop(database);

    let applied = run();
    assert_eq!((applied.added, applied.skipped), (1, 0));
    assert!(applied.errors.is_empty());
    assert_eq!(run().added, 0);
    assert_eq!(state.lock().unwrap().writes, 1);

    state.lock().unwrap().confirmed_day = true;
    set_sync(Some(Direction::YandexToSpotify), &pair).unwrap();
    let confirmed = run();
    assert_eq!((confirmed.added, confirmed.skipped), (1, 1));
    assert!(confirmed.errors.is_empty());
    assert_eq!(run().added, 0);
    assert_eq!(state.lock().unwrap().writes, 2);
}

#[test]
fn unavailable_native_session_before_create_does_not_leave_an_uncertain_write() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let (_saved, pair) = test_accounts(&store);
    let cancel = AtomicBool::new(false);
    let mut engine = Engine::new(store.clone(), &cancel, &pair).unwrap();
    let account = &engine.accounts[0];
    let mut credentials = store.credentials(account).unwrap().unwrap();
    let Credentials::Spotify {
        librespot: Some(saved),
        ..
    } = &mut credentials
    else {
        panic!()
    };
    saved.binding = Some(Arc::new(crate::providers::SpotifyCatalogBinding::new(
        directory.path().into(),
        pair.0.clone(),
        [1; 32],
        || None,
    )));
    engine.api[0] = TransferProvider::new(&Session {
        provider: SP,
        profile: account.profile.clone(),
        credentials,
        capabilities: account.capabilities,
    })
    .unwrap();
    assert!(engine.api[0].uses_native_playlists());
    let mut plan = fixture();
    plan.profiles = engine.profiles();
    plan.request = Request {
        direction: Direction::YandexToSpotify,
        likes: false,
        playlists: vec!["42:1000".into()],
    };
    plan.groups.push(Group {
        from: 1,
        playlist: Some(TransferPlaylist {
            id: "42:1000".into(),
            title: "Test".into(),
            ..Default::default()
        }),
        rows: 0..1,
    });
    let report = engine.apply(&plan, &|_, _| {}, false).unwrap();
    assert_eq!(report.errors.len(), 1);
    assert!(report.errors[0].contains(crate::tr!("provider.spotify.start-failed")));
    drop(engine);
    let reopened = Engine::new(Store::open(directory.path()).unwrap(), &cancel, &pair).unwrap();
    assert!(
        reopened
            .journal
            .get::<String>("creating", "1:42:1000")
            .unwrap()
            .is_none()
    );
}

#[test]
fn additive_union_reconciles_lost_ack_and_restarts_after_partial_failure() {
    if std::env::var_os(CHILD).is_none() {
        let profile = tempfile::tempdir().unwrap();
        let child=std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact","transfer::tests::loopback::additive_union_reconciles_lost_ack_and_restarts_after_partial_failure","--nocapture"])
            .env(CHILD,"1").env(crate::profile::OVERRIDE,profile.path()).output().unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
        return;
    }
    if std::env::var(CHILD).as_deref() == Ok("restore") {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        use_spotify_loopback_for_test(format!("http://{}", listener.local_addr().unwrap()));
        listener.set_nonblocking(true).unwrap();
        let pair = ("fixture".to_owned(), "42".to_owned());
        assert!(spotify_cooldown_seconds().is_none());
        crate::providers::transfer::restore_spotify_cooldown(Duration::from_secs(2));
        pending(&pair).unwrap();
        let (remaining, quota) = native_cooldown(&pair.0).unwrap();
        assert!(quota && remaining.as_secs() > 0 && remaining.as_secs() <= 1800);
        assert!(spotify_cooldown_seconds().unwrap() > 86000);
        let error =
            playlists(Direction::SpotifyToYandex, &AtomicBool::new(false), &pair).unwrap_err();
        assert!(
            error.contains(crate::tr!("transfer.waiting-limit")),
            "{error}"
        );
        assert!(listener.accept().is_err());
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    use_spotify_loopback_for_test(format!("http://{address}"));
    test_server::use_loopback(address);
    let state = Arc::new(Mutex::new(State::default()));
    let wire = state.clone();
    std::thread::spawn(move || server(listener, wire));
    let store = Store::open_default().unwrap();
    let (saved, pair) = test_accounts(&store);
    let cancel = AtomicBool::new(false);
    assert!(sync(&cancel, &pair, &|_, _| {}).unwrap().is_none());
    assert!(set_sync(Some(Direction::Both), &("wrong".into(), pair.1.clone())).is_err());
    let request = Request {
        direction: Direction::Both,
        likes: true,
        playlists: vec![],
    };
    let plan = preview(request.clone(), &pair, &cancel, &|_, _| {}).unwrap();
    assert_eq!(plan.rows.len(), 2);
    assert!(plan.rows.iter().all(|row| row.status == Status::Exact));
    assert_eq!(state.lock().unwrap().writes, 0);
    let partial = apply(&plan, &cancel, &|_, _| {}).unwrap();
    assert_eq!(partial.added, 1);
    assert_eq!(partial.errors.len(), 1);
    assert_eq!(pending(&pair).unwrap(), Some(request.clone()));
    let reopened = Store::open(store.directory()).unwrap();
    let mut engine = Engine::new(reopened, &cancel, &pair).unwrap();
    let account = &engine.accounts[0];
    store
        .save_spotify_creation(account, "form", Some(""))
        .unwrap();
    assert_eq!(
        engine
            .store
            .spotify_creation(account, "form")
            .unwrap()
            .as_deref(),
        Some("")
    );
    store
        .save_spotify_creation(account, "form", Some("allocated-id"))
        .unwrap();
    assert_eq!(
        engine
            .store
            .spotify_creation(account, "form")
            .unwrap()
            .as_deref(),
        Some("allocated-id")
    );
    store.save_spotify_creation(account, "form", None).unwrap();
    assert!(
        engine
            .store
            .spotify_creation(account, "form")
            .unwrap()
            .is_none()
    );
    let deadline = chrono::Utc::now().timestamp_millis() + 1_800_000;
    engine
        .journal
        .save(
            NATIVE_RESUME,
            [("", deadline.to_string()), ("quota", deadline.to_string())],
        )
        .unwrap();
    engine.journal.put(NATIVE_RESUME, "", &0_i64).unwrap();
    assert_eq!(
        engine.journal.get::<i64>(NATIVE_RESUME, "").unwrap(),
        Some(deadline)
    );
    let retry = engine.preview(request, &|_, _| {}).unwrap();
    let finished = engine.apply(&retry, &|_, _| {}, false).unwrap();
    assert!(finished.errors.is_empty());
    assert_eq!(finished.added, 1);
    drop(engine);
    assert!(pending(&pair).unwrap().is_none());
    set_sync(Some(Direction::Both), &pair).unwrap();
    assert_eq!(sync(&cancel, &pair, &|_, _| {}).unwrap().unwrap().added, 0);
    assert_eq!(state.lock().unwrap().writes, 3);
    assert_eq!(state.lock().unwrap().searches, 2);

    let past = history(&pair).unwrap();
    assert_eq!(past.len(), 3);
    assert!(past[0].automatic);
    assert_eq!(past[1].report.added, 1);
    assert!(past[1].report.errors.is_empty());
    assert_eq!(past[2].report.errors.len(), 1);
    assert!(past.iter().all(|entry| entry.timestamp > 0));
    assert!(
        history(&("wrong".into(), pair.1.clone()))
            .unwrap()
            .is_empty()
    );
    let mut manual = preview(past[2].request.clone(), &pair, &cancel, &|_, _| {}).unwrap();
    manual.rows[0].selected = None;
    manual.rows[0].skipped = true;
    assert!(save_choice(manual.choice(0).unwrap(), &("wrong".into(), pair.1.clone())).is_err());
    save_choice(manual.choice(0).unwrap(), &pair).unwrap();
    let mut resumed = preview(past[2].request.clone(), &pair, &cancel, &|_, _| {}).unwrap();
    assert!(resumed.rows[0].skipped);
    assert_eq!(resumed.rows[0].status, Status::Ambiguous);
    assert_eq!(resumed.rows[0].selected, None);
    resumed.rows[0].selected = Some(0);
    resumed.rows[0].skipped = false;
    save_choice(resumed.choice(0).unwrap(), &pair).unwrap();
    let selected = preview(past[2].request.clone(), &pair, &cancel, &|_, _| {}).unwrap();
    assert!(!selected.rows[0].skipped);
    assert_eq!(selected.rows[0].status, Status::Present);
    assert!(selected.rows[0].selected.is_some());
    let source_night = selected
        .groups
        .iter()
        .find(|group| group.from == 0)
        .unwrap()
        .rows
        .clone()
        .find(|&index| selected.rows[index].source.title == "Night")
        .unwrap();
    save_choice(selected.choice(source_night).unwrap(), &pair).unwrap();
    state.lock().unwrap().yandex = false;
    let restored = preview(past[2].request.clone(), &pair, &cancel, &|_, _| {}).unwrap();
    let restored = restored
        .rows
        .iter()
        .find(|row| row.status == Status::Ambiguous && row.source.title == "Night")
        .unwrap();
    assert!(restored.selected.is_some());
    let progress = std::cell::Cell::new(0);
    let report = sync(&cancel, &pair, &|done, _| {
        progress.set(progress.get().max(done))
    })
    .unwrap()
    .unwrap();
    assert_eq!(report.added, 1);
    assert!(progress.get() >= 2);
    assert!(state.lock().unwrap().yandex);

    let copy = Request {
        direction: Direction::YandexToSpotify,
        likes: false,
        playlists: vec!["42:1000".into()],
    };
    let plan = preview(copy.clone(), &pair, &cancel, &|_, _| {}).unwrap();
    assert_eq!(plan.rows.len(), 101);
    {
        let journal = settings(&pair).unwrap().unwrap();
        journal.put("creating", "1:42:1000", "staged").unwrap();
        journal.age_pending_writes();
        drop(journal);
        for _ in 0..2 {
            let blocked = apply(&plan, &cancel, &|_, _| {}).unwrap();
            assert!(
                blocked
                    .errors
                    .iter()
                    .any(|e| e.contains(crate::tr!("transfer.uncertain"))),
                "{:?}",
                blocked.errors
            );
            assert!(!state.lock().unwrap().created);
        }
        let journal = settings(&pair).unwrap().unwrap();
        assert_eq!(
            journal
                .get::<String>("creating", "1:42:1000")
                .unwrap()
                .as_deref(),
            Some("staged")
        );
        journal.remove("creating", "1:42:1000").unwrap();
    }
    let partial = apply(&plan, &cancel, &|_, _| {}).unwrap();
    assert_eq!(partial.added, 100, "{:?}", partial.errors);
    assert!(!partial.errors.is_empty());
    assert_eq!(pending(&pair).unwrap(), Some(copy.clone()));
    let retry = preview(copy.clone(), &pair, &cancel, &|_, _| {}).unwrap();
    assert_eq!(
        retry
            .rows
            .iter()
            .filter(|r| r.status == Status::Present)
            .count(),
        100
    );
    let stop = AtomicBool::new(false);
    let paused = apply(&retry, &stop, &|done, _| {
        if done == 100 {
            stop.store(true, Ordering::Release);
        }
    })
    .unwrap();
    assert!(stop.load(Ordering::Acquire));
    assert_eq!((paused.added, paused.skipped), (0, 100));
    assert!(!paused.errors.is_empty());
    assert_eq!(history(&pair).unwrap()[0].report.skipped, paused.skipped);
    assert_eq!(pending(&pair).unwrap(), Some(copy.clone()));
    let complete = apply(&retry, &cancel, &|_, _| {}).unwrap();
    assert_eq!(complete.added, 1, "{:?}", complete.errors);
    let final_plan = preview(copy, &pair, &cancel, &|_, _| {}).unwrap();
    assert!(final_plan.rows.iter().all(|r| r.status == Status::Present));
    assert_eq!(apply(&final_plan, &cancel, &|_, _| {}).unwrap().added, 0);
    let snapshot = state.lock().unwrap();
    assert_eq!(snapshot.batches, [100, 1]);
    assert!(
        snapshot
            .playlist
            .iter()
            .enumerate()
            .all(|(i, id)| id == if i % 2 == 0 { SONG } else { OTHER })
    );
    assert_eq!(snapshot.limited.len(), 2);
    drop(snapshot);
    let backwards = Request {
        direction: Direction::SpotifyToYandex,
        likes: false,
        playlists: vec!["3333333333333333333333".into()],
    };
    let reverse = preview(backwards.clone(), &pair, &cancel, &|_, _| {}).unwrap();
    let lost = apply(&reverse, &cancel, &|_, _| {}).unwrap();
    assert_eq!(lost.added, 0);
    assert!(!lost.errors.is_empty());
    assert_eq!(state.lock().unwrap().revision, 1);
    settings(&pair).unwrap().unwrap().age_pending_writes();
    let rejected = apply(&reverse, &cancel, &|_, _| {}).unwrap();
    assert_eq!(rejected.added, 50);
    assert!(!rejected.errors.is_empty());
    let last = settings(&pair)
        .unwrap()
        .unwrap()
        .get::<Value>("sending", "0:42:1001")
        .unwrap()
        .unwrap();
    assert_eq!(last["minimum_length"], 50);
    let result = apply(&reverse, &cancel, &|_, _| {}).unwrap();
    assert_eq!(result.added, 51, "{:?}", result.errors);
    let repeated = preview(backwards, &pair, &cancel, &|_, _| {}).unwrap();
    assert_eq!(apply(&repeated, &cancel, &|_, _| {}).unwrap().added, 0);
    {
        let s = state.lock().unwrap();
        assert_eq!(s.revision, 4);
        assert_eq!(s.reverse.len(), 101);
        assert!(
            s.reverse
                .iter()
                .enumerate()
                .all(|(i, id)| id == if i % 2 == 0 { "10" } else { "11" })
        );
    }
    let journal = settings(&pair).unwrap().unwrap();
    let item = "1:3333333333333333333333";
    journal
        .put("sending", item, &json!({"position":0,"ids":[OTHER]}))
        .unwrap();
    journal.age_pending_writes();
    let protected = apply(&final_plan, &cancel, &|_, _| {}).unwrap();
    assert!(
        protected
            .errors
            .iter()
            .any(|e| e.contains(crate::tr!("transfer.awaiting")))
    );
    assert_eq!(state.lock().unwrap().batches, [100, 1]);
    journal
        .put(
            "sending",
            item,
            &json!({"position":0,"ids":[SONG],"minimum_length":102}),
        )
        .unwrap();
    journal.age_pending_writes();
    let delayed = apply(&final_plan, &cancel, &|_, _| {}).unwrap();
    assert!(
        delayed
            .errors
            .iter()
            .any(|e| e.contains(crate::tr!("transfer.awaiting")))
    );
    state.lock().unwrap().playlist.push(SONG.to_owned());
    let visible = apply(&final_plan, &cancel, &|_, _| {}).unwrap();
    assert!(visible.errors.is_empty());
    assert_eq!(visible.added, 0);
    assert_eq!(state.lock().unwrap().batches, [100, 1]);
    state.lock().unwrap().quota = true;
    let refused = sync(&cancel, &pair, &|_, _| {}).unwrap_err();
    assert!(refused.contains("QUOTA_EXCEEDED"), "{refused}");
    let deadline = journal
        .get::<i64>("spotify-web-resume", "")
        .unwrap()
        .unwrap();
    assert!(deadline > chrono::Utc::now().timestamp() + 86000);
    journal
        .put("spotify-web-resume", "", &(deadline - 7200))
        .unwrap();
    assert_eq!(
        journal.get::<i64>("spotify-web-resume", "").unwrap(),
        Some(deadline)
    );
    assert_eq!(state.lock().unwrap().quota_calls, 1);
    let restored=std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact","transfer::tests::loopback::additive_union_reconciles_lost_ack_and_restarts_after_partial_failure","--nocapture"])
        .env(CHILD,"restore").output().unwrap();
    assert!(
        restored.status.success() && String::from_utf8_lossy(&restored.stdout).contains("1 passed"),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );
    let account = store.preferred_account(YA).unwrap().unwrap();
    let rotated = Session {
        provider: YA,
        profile: account.profile.clone(),
        capabilities: account.capabilities,
        credentials: Credentials::YandexMusic {
            access_token: "new-token".into(),
            refresh_token: Some("rotated".into()),
            access_expires_at: None,
        },
    };
    let db = rusqlite::Connection::open(store.directory().join("mediadeka.sqlite3")).unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let grant = GrantGuard::begin(&cancel).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(3300));
        assert!(saving_grant());
        db.execute_batch("ROLLBACK").unwrap();
    });
    let updated = save_renewal(&store, &rotated, &account).unwrap();
    release.join().unwrap();
    drop(grant);
    assert!(!saving_grant());
    cancel.store(true, Ordering::SeqCst);
    assert!(GrantGuard::begin(&cancel).is_err());
    assert!(!saving_grant());
    assert!(store.credentials(&updated).unwrap() == Some(rotated.credentials));
    drop(saved);
    assert!(store.accounts().unwrap().is_empty());
}
