use super::*;

use crate::{
    music::likes::{self, State, Subject},
    providers::{SpotifySessionCredentials, epoch_seconds, use_spotify_loopback_for_test},
};

const TEST: &str = "ui::likes::native::spotify::spotify_unlike_retries_after_the_server_delay";
const CHILD: &str = "MEDIADEKA_SPOTIFY_UNLIKE_CHILD";
const PROFILE: &str = "spotify-unlike-fixture";
const TRACK: &str = "4uLU6hMCjMI75M1A2tKUQC";

#[test]
#[ignore = "uses an isolated native GPUI window and a Spotify loopback server"]
fn spotify_unlike_retries_after_the_server_delay() {
    if env::var_os(CHILD).is_none() {
        let profile = tempfile::tempdir().unwrap();
        assert!(
            Command::new(env::current_exe().unwrap())
                .args(["--exact", TEST, "--ignored", "--nocapture"])
                .env(CHILD, "1")
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let spotify = ProviderId::Spotify;
    let store = Store::open_default().unwrap();
    let session = Session {
        provider: spotify,
        profile: Profile {
            id: PROFILE.into(),
            name: "Spotify fixture".into(),
        },
        credentials: Credentials::Spotify {
            client_id: "fixture-client".into(),
            access_token: "fixture-access".into(),
            refresh_token: "fixture-refresh".into(),
            access_expires_at: Some(epoch_seconds().unwrap() + 3600),
            librespot: Some(SpotifySessionCredentials {
                username: PROFILE.into(),
                auth_data: vec![1],
            }),
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        },
    };
    store.connect_account(&session, || Some(()), || {}).unwrap();
    let account = store.account(spotify, PROFILE).unwrap().unwrap();
    let accounts = store.accounts().unwrap();
    let key = PlaylistKey::Source {
        provider: spotify,
        profile: Some(PROFILE.into()),
        id: TRACK.into(),
    };
    let track = PlaylistTrack {
        id: TRACK.into(),
        title: "Проверка снятия лайка".into(),
        artist: "Mediadeka".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: None,
        album_ref: None,
        artwork: None,
        added: None,
        duration: Some(180),
        media: Some(Media::Provider {
            provider: spotify,
            id: TRACK.into(),
        }),
    };
    let subject = Subject::new(&key, &track).unwrap();
    let generation = store
        .record_remote_like_intent(&account, &track, true)
        .unwrap();
    assert!(
        store
            .confirm_pending_like(&account, TRACK, generation)
            .unwrap()
    );
    let row = likes::destinations(&store, &subject)
        .unwrap()
        .into_iter()
        .find(|row| row.provider == Some(spotify))
        .unwrap();
    let State::Ready {
        recording,
        liked: Some(true),
    } = &row.state
    else {
        panic!("the Spotify track must start liked");
    };
    let recording = recording.clone();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    use_spotify_loopback_for_test(format!("http://{}", listener.local_addr().unwrap()));
    let stopped = Arc::new(AtomicBool::new(false));
    let stop = stopped.clone();
    let server = thread::spawn(move || serve_unlike(listener, &stop));
    let outcome = Arc::new(Mutex::new(None));
    let result = outcome.clone();
    application().run(move |cx| {
        cx.spawn(async move |cx| {
            let checked: gpui::Result<()> = async {
                let main = cx.update(|cx| {
                    open_capture_window(
                        cx,
                        CaptureLayout {
                            width: 800.,
                            height: 400.,
                            reduced_motion: true,
                        },
                    )
                })?;
                let identity = subject.identity.clone();
                main.update(cx, |view, window, cx| {
                    let startup = view.state.begin(Intent::Startup);
                    assert!(view.state.finish(
                        &startup,
                        Screen::Home(HomeView {
                            session: ActiveSession::Guest,
                            content: HomeContent::Loading,
                            accounts,
                            switch_issue: None,
                        })
                    ));
                    view.sync_like_accounts(cx);
                    view.save_like(
                        subject,
                        row,
                        super::super::Mutation {
                            recording: Some(recording),
                            liked: false,
                            explicit_match: false,
                        },
                        window,
                        cx,
                    );
                })?;
                let deadline = Instant::now() + Duration::from_secs(8);
                let mut saw_wait = false;
                loop {
                    let phase = main.update(cx, |view, _, _| {
                        view.likes
                            .writes
                            .get(&(identity.clone(), Some(spotify)))
                            .map(|write| write.waiting_for_spotify)
                    })?;
                    if phase == Some(true) && !saw_wait {
                        assert_eq!(store.remote_like_override(&account, TRACK)?, None);
                        let pending = store.pending_remote_likes(&account)?;
                        assert_eq!(pending.len(), 1);
                        assert_eq!(pending[0].0, TRACK);
                        assert!(pending[0].1.is_none());
                        saw_wait = true;
                    }
                    if phase.is_none() {
                        break;
                    }
                    if Instant::now() >= deadline {
                        return Err(io::Error::other("Spotify unlike did not finish").into());
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(15))
                        .await;
                }
                assert!(saw_wait);
                assert_eq!(store.remote_like_override(&account, TRACK)?, Some(false));
                assert!(store.pending_remote_likes(&account)?.is_empty());
                Ok(())
            }
            .await;
            *outcome.lock().unwrap() = Some(checked);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    stopped.store(true, Ordering::Relaxed);
    assert_eq!(server.join().unwrap().unwrap(), 2);
    result.lock().unwrap().take().unwrap().unwrap();
}

fn serve_unlike(listener: TcpListener, stopped: &AtomicBool) -> io::Result<usize> {
    let mut requests = 0;
    let mut first_response = None;
    while !stopped.load(Ordering::Relaxed) {
        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            Err(error) => return Err(error),
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        assert!(line.starts_with("DELETE /v1/me/library?uris="), "{line}");
        assert!(line.contains(TRACK));
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
        }
        let status = if let Some(sent) = first_response {
            assert!(Instant::now().duration_since(sent) >= Duration::from_secs(2));
            "200 OK\r\n"
        } else {
            first_response = Some(Instant::now());
            "429 Too Many Requests\r\nRetry-After: 2\r\n"
        };
        write!(
            stream,
            "HTTP/1.1 {status}Content-Length: 0\r\nConnection: close\r\n\r\n"
        )?;
        requests += 1;
    }
    Ok(requests)
}
