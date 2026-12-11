use std::{
    env, fs, io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{Arc, Mutex, atomic::AtomicBool},
    thread,
    time::{Duration, Instant},
};

use gpui::{AsyncApp, QuitMode, WindowHandle};

use super::{MainView, RoomAction, RoomStatus};
use crate::{
    model::ObjectKind,
    playback::{QueueEntry, SharedRoomAudio},
    providers::{self, LoginInput, OpenSubsonicAuth, ProviderId},
    shared_listening::{EntryId, SongId, catalog::Catalog},
    storage::Store,
    ui::{CaptureLayout, application, open_capture_window, player::SharedRoomUserAction},
};

const TEST: &str = "ui::shared_room::native_tests::native_navidrome_room_synchronizes_two_players";
const CHILD: &str = "MEDIADEKA_ROOM_QA_CHILD";
const EXCHANGE: &str = "MEDIADEKA_ROOM_QA_EXCHANGE";
const HOST_USER: &str = "MEDIADEKA_ROOM_QA_HOST_USER";
const HOST_PASSWORD: &str = "MEDIADEKA_ROOM_QA_HOST_PASSWORD";
const GUEST_USER: &str = "MEDIADEKA_ROOM_QA_GUEST_USER";
const GUEST_PASSWORD: &str = "MEDIADEKA_ROOM_QA_GUEST_PASSWORD";
const SERVER: &str = "http://127.0.0.1:14533";
const PROVIDER: ProviderId = ProviderId::OpenSubsonic;
const ROOM_TRACKS: [&str; 2] = ["QA Twelve Alpha", "QA Twelve Bravo"];
const NEAR_END: Duration = Duration::from_millis(44_600);

type View = WindowHandle<MainView>;

#[test]
#[ignore = "requires Windows, bundled libmpv, and the isolated two-user Navidrome fixture"]
fn native_navidrome_room_synchronizes_two_players() -> gpui::Result<()> {
    let owner = match env::var(CHILD).as_deref() {
        Err(_) => return run_two_processes(),
        Ok("host") => true,
        Ok("guest") => false,
        Ok(_) => return Err(io::Error::other("invalid native room role").into()),
    };
    let profile = env::var_os("MEDIADEKA_PROFILE_DIR").ok_or_else(|| {
        io::Error::other("native room fixture must start with an isolated profile")
    })?;
    require(
        fs::read_dir(profile)?.next().is_none(),
        "native room fixture requires an empty profile",
    )?;
    let mut store = TestStore {
        store: Store::open_default()?,
        profile: None,
    };
    let profile = store.load()?;
    let exchange = PathBuf::from(setting(EXCHANGE)?);

    let result = Arc::new(Mutex::new(None));
    let complete = Arc::clone(&result);
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                let outcome = if owner {
                    check_owner(cx, profile, &exchange).await
                } else {
                    check_guest(cx, profile, &exchange).await
                };
                *complete.lock().unwrap() = Some(outcome);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    result
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| io::Error::other("native room did not complete"))?
}

fn setting(name: &str) -> io::Result<String> {
    env::var(name).map_err(|_| io::Error::other(format!("missing fixture setting {name}")))
}

fn run_two_processes() -> gpui::Result<()> {
    let host = setting(HOST_USER)?;
    let guest = setting(GUEST_USER)?;
    require(host != guest, "room QA requires distinct Navidrome users")?;
    let directory = tempfile::tempdir()?;
    let mut processes = Vec::new();
    let result = (|| -> gpui::Result<()> {
        for (role, user, password) in [
            ("host", host, setting(HOST_PASSWORD)?),
            ("guest", guest, setting(GUEST_PASSWORD)?),
        ] {
            let profile = directory.path().join(role);
            fs::create_dir(&profile)?;
            let child = Command::new(env::current_exe()?)
                .args([TEST, "--exact", "--ignored", "--nocapture"])
                .env_remove(HOST_USER)
                .env_remove(HOST_PASSWORD)
                .env_remove(GUEST_USER)
                .env_remove(GUEST_PASSWORD)
                .env(CHILD, role)
                .env(EXCHANGE, directory.path())
                .env("MEDIADEKA_PROFILE_DIR", profile)
                .env("MEDIADEKA_ROOM_QA_USER", user)
                .env("MEDIADEKA_ROOM_QA_PASSWORD", password)
                .spawn()?;
            processes.push((role, child));
        }
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let mut active = false;
            for (role, child) in &mut processes {
                if let Some(status) = child.try_wait()? {
                    require(
                        status.success(),
                        &format!("native room {role} process failed"),
                    )?;
                } else {
                    active = true;
                }
            }
            if !active {
                return Ok(());
            }
            require(Instant::now() < deadline, "native room subprocess timeout")?;
            thread::sleep(Duration::from_millis(100));
        }
    })();
    if result.is_err() {
        for (_, child) in &mut processes {
            stop_child(child);
        }
    }
    result
}

fn stop_child(child: &mut Child) {
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

struct TestStore {
    store: Store,
    profile: Option<String>,
}

struct TestProfile {
    id: String,
    tracks: Vec<QueueEntry>,
}

impl TestStore {
    fn load(&mut self) -> gpui::Result<TestProfile> {
        let cancelled = AtomicBool::new(false);
        let session = providers::sign_in(
            PROVIDER,
            LoginInput::OpenSubsonic {
                server: SERVER.into(),
                username: setting("MEDIADEKA_ROOM_QA_USER")?,
                auth: OpenSubsonicAuth::Password {
                    password: setting("MEDIADEKA_ROOM_QA_PASSWORD")?,
                },
            },
            &cancelled,
            |_| {},
        )?;
        require(
            self.store
                .connect_account(&session, || Some(()), || {})?
                .is_some(),
            "fixture account could not be stored",
        )?;
        let id = session.profile.id.clone();
        self.profile = Some(id.clone());
        let catalog = Catalog::open(&self.store, &id)?;
        let pages = providers::catalog::search(
            PROVIDER,
            &session.credentials,
            &session.profile,
            ObjectKind::Track,
            "QA Twelve",
            &cancelled,
        )?;
        let mut tracks = Vec::new();
        for title in ROOM_TRACKS {
            let page = pages
                .iter()
                .find(|page| page.title == title)
                .ok_or_else(|| io::Error::other(format!("missing fixture track {title}")))?;
            let song = SongId::new(page.reference.id.clone())
                .map_err(|_| io::Error::other("fixture song ID is invalid"))?;
            tracks.push(catalog.queue_entry(&self.store, &song, &cancelled)?);
        }
        Ok(TestProfile { id, tracks })
    }
}

impl Drop for TestStore {
    fn drop(&mut self) {
        if let Some(profile) = &self.profile {
            let _ = self
                .store
                .disconnect_account(PROVIDER, profile, || Some(()));
        }
    }
}

async fn check_owner(cx: &mut AsyncApp, host: TestProfile, exchange: &Path) -> gpui::Result<()> {
    let owner = window(cx)?;
    let deadline = Instant::now() + Duration::from_secs(90);
    let personal = &host.tracks[1];
    let before_room = start_personal(cx, owner, personal, deadline).await?;
    let joining = Instant::now();
    room_action(
        cx,
        owner,
        RoomAction::Host {
            profile_id: host.id.clone(),
            address: Ipv4Addr::LOCALHOST,
        },
    )?;
    wait(cx, deadline, "bound host room", |cx| {
        Ok(room_status(cx, owner)? == RoomStatus::Host)
    })
    .await?;
    let personal_position = parked_position(cx, owner, before_room, joining)?;
    require(
        owner.update(cx, |view, _, cx| {
            view.shared_room_accept_entries(&host.tracks, None, false, cx)
        })?,
        "host did not accept the queue",
    )?;
    let entries = room_entries(cx, owner, deadline).await?;
    player_action(cx, owner, SharedRoomUserAction::Toggle)?;
    wait(cx, deadline, "playing before late join", |cx| {
        Ok(track_matches(cx, owner, entries[0], &host.id, false)? && position(cx, owner)? >= 3.)
    })
    .await?;
    println!("Room host playing; inviting late guest.");
    let revision = room_revision(cx, owner)?;
    publish(exchange, "invite", &invitation(cx, owner)?)?;
    send_samples(cx, owner, exchange, "joined", deadline).await?;
    require(
        room_revision(cx, owner)? == revision,
        "guest changed room state",
    )?;

    player_action(cx, owner, SharedRoomUserAction::SetPaused(true))?;
    wait(cx, deadline, "host pause", |cx| {
        track_matches(cx, owner, entries[0], &host.id, true)
    })
    .await?;
    wait_for(exchange, "paused", cx, deadline).await?;
    player_action(
        cx,
        owner,
        SharedRoomUserAction::Seek(Duration::from_secs(14)),
    )?;
    wait(cx, deadline, "host paused seek", |cx| {
        Ok(track_matches(cx, owner, entries[0], &host.id, true)?
            && (position(cx, owner)? - 14.).abs() <= 0.5)
    })
    .await?;
    wait_for(exchange, "sought", cx, deadline).await?;
    player_action(cx, owner, SharedRoomUserAction::SetPaused(false))?;
    wait(cx, deadline, "host resume from seek", |cx| {
        Ok(track_matches(cx, owner, entries[0], &host.id, false)? && position(cx, owner)? >= 14.5)
    })
    .await?;
    send_samples(cx, owner, exchange, "resumed", deadline).await?;

    player_action(cx, owner, SharedRoomUserAction::SetPaused(true))?;
    wait(cx, deadline, "host paused before EOF probe", |cx| {
        track_matches(cx, owner, entries[0], &host.id, true)
    })
    .await?;
    player_action(cx, owner, SharedRoomUserAction::Seek(NEAR_END))?;
    wait(cx, deadline, "host paused near EOF", |cx| {
        paused_near_end(cx, owner, entries[0], &host.id)
    })
    .await?;
    wait_for(exchange, "near-end", cx, deadline).await?;
    player_action(cx, owner, SharedRoomUserAction::SetPaused(false))?;
    wait(cx, deadline, "host started near EOF", |cx| {
        Ok(track_matches(cx, owner, entries[0], &host.id, false)?
            && position(cx, owner)? >= NEAR_END.as_secs_f64() - 0.1)
    })
    .await?;
    let tail = playing_audio(cx, owner)?;
    let remaining = tail
        .duration
        .ok_or_else(|| io::Error::other("EOF fixture has no confirmed duration"))?
        .saturating_sub(tail.position);
    require(
        !remaining.is_zero() && remaining < Duration::from_millis(500),
        "backward seek was not scheduled in the EOF window",
    )?;
    player_action(
        cx,
        owner,
        SharedRoomUserAction::Seek(Duration::from_secs(10)),
    )?;
    wait(
        cx,
        deadline,
        "host retained the track after the former EOF",
        |cx| playing_after_eof_seek(cx, owner, entries[0], &host.id),
    )
    .await?;
    send_samples(cx, owner, exchange, "eof-seek", deadline).await?;

    player_action(cx, owner, SharedRoomUserAction::Next)?;
    wait(cx, deadline, "host changed track", |cx| {
        Ok(track_matches(cx, owner, entries[1], &host.id, false)? && position(cx, owner)? >= 0.5)
    })
    .await?;
    send_samples(cx, owner, exchange, "next", deadline).await?;

    let removed = owner
        .update(cx, |view, _, _| {
            view.shared_room_panel_state().members.first().copied()
        })?
        .ok_or_else(|| io::Error::other("host did not observe the guest"))?;
    room_action(cx, owner, RoomAction::RemoveMember(removed))?;
    wait_for(exchange, "ejected", cx, deadline).await?;
    require(
        track_matches(cx, owner, entries[1], &host.id, false)?,
        "ejecting the guest stopped the host",
    )?;
    room_action(cx, owner, RoomAction::Leave)?;
    wait(cx, deadline, "host personal queue restoration", |cx| {
        restored(cx, owner, personal, personal_position)
    })
    .await?;
    println!("Room host restored the parked queue.");
    Ok(())
}

async fn check_guest(cx: &mut AsyncApp, guest: TestProfile, exchange: &Path) -> gpui::Result<()> {
    let member = window(cx)?;
    let deadline = Instant::now() + Duration::from_secs(90);
    let personal = &guest.tracks[0];
    start_personal(cx, member, personal, deadline).await?;
    let path = wait_for(exchange, "invite", cx, deadline).await?;
    let code = fs::read_to_string(&path)?;
    fs::remove_file(path)?;
    let before_room = position(cx, member)?;
    let joining = Instant::now();
    room_action(
        cx,
        member,
        RoomAction::Join {
            profile_id: guest.id.clone(),
            code,
        },
    )?;
    wait(cx, deadline, "late guest joined", |cx| {
        Ok(room_status(cx, member)? == RoomStatus::Guest)
    })
    .await?;
    let personal_position = parked_position(cx, member, before_room, joining)?;
    let entries = room_entries(cx, member, deadline).await?;
    wait(cx, deadline, "late guest synchronized", |cx| {
        Ok(
            track_matches(cx, member, entries[0], &guest.id, false)?
                && position(cx, member)? >= 2.5,
        )
    })
    .await?;
    check_read_only(cx, member, &entries)?;
    println!("Room guest caught up and confirmed read-only controls.");
    let mut drifts = Vec::new();
    receive_samples(cx, member, exchange, "joined", deadline, &mut drifts).await?;

    wait(cx, deadline, "guest observed host pause", |cx| {
        track_matches(cx, member, entries[0], &guest.id, true)
    })
    .await?;
    publish(exchange, "paused", "")?;
    wait(cx, deadline, "guest observed paused seek", |cx| {
        Ok(track_matches(cx, member, entries[0], &guest.id, true)?
            && (position(cx, member)? - 14.).abs() <= 0.5)
    })
    .await?;
    publish(exchange, "sought", "")?;
    wait(cx, deadline, "guest resumed from seek", |cx| {
        Ok(track_matches(cx, member, entries[0], &guest.id, false)?
            && position(cx, member)? >= 14.5)
    })
    .await?;
    receive_samples(cx, member, exchange, "resumed", deadline, &mut drifts).await?;
    wait(cx, deadline, "guest paused near EOF", |cx| {
        paused_near_end(cx, member, entries[0], &guest.id)
    })
    .await?;
    publish(exchange, "near-end", "")?;
    wait(
        cx,
        deadline,
        "guest retained the track after the former EOF",
        |cx| playing_after_eof_seek(cx, member, entries[0], &guest.id),
    )
    .await?;
    receive_samples(cx, member, exchange, "eof-seek", deadline, &mut drifts).await?;
    println!("Both players retained the entry through the late backward seek.");

    wait(cx, deadline, "guest advanced to next track", |cx| {
        Ok(
            track_matches(cx, member, entries[1], &guest.id, false)?
                && position(cx, member)? >= 0.5,
        )
    })
    .await?;
    receive_samples(cx, member, exchange, "next", deadline, &mut drifts).await?;
    wait(
        cx,
        deadline,
        "ejection and guest personal queue restoration",
        |cx| restored(cx, member, personal, personal_position),
    )
    .await?;
    publish(exchange, "ejected", "")?;

    drifts.sort_unstable();
    let p95 = drifts[(drifts.len() * 95).div_ceil(100) - 1];
    println!(
        "Navidrome room measured {} native position samples; p95={} ms; max={} ms.",
        drifts.len(),
        p95.as_millis(),
        drifts.last().unwrap().as_millis()
    );
    require(
        p95 <= Duration::from_millis(500),
        "room drift exceeded 500 ms at p95",
    )
}

async fn start_personal(
    cx: &mut AsyncApp,
    window: View,
    personal: &QueueEntry,
    deadline: Instant,
) -> gpui::Result<f64> {
    wait(cx, deadline, "personal queue restore", |cx| {
        ready_to_join(window, cx)
    })
    .await?;
    play_personal(cx, window, personal.clone())?;
    wait(cx, deadline, "native personal stream", |cx| {
        personal_playing(cx, window)
    })
    .await?;
    position(cx, window)
}

async fn room_entries(
    cx: &mut AsyncApp,
    window: View,
    deadline: Instant,
) -> gpui::Result<Vec<EntryId>> {
    wait(cx, deadline, "room queue metadata", |cx| {
        window.update(cx, |view, _, _| {
            view.shared_room_queue().is_some_and(|queue| {
                queue.rows.len() == ROOM_TRACKS.len()
                    && queue
                        .rows
                        .iter()
                        .zip(ROOM_TRACKS)
                        .all(|(row, title)| row.title.as_deref() == Some(title))
            })
        })
    })
    .await?;
    window.update(cx, |view, _, _| {
        view.shared_room_queue()
            .unwrap()
            .rows
            .into_iter()
            .map(|row| row.id)
            .collect()
    })
}

fn publish(exchange: &Path, name: &str, content: &str) -> io::Result<()> {
    let temp = exchange.join(format!(".{name}.partial"));
    fs::write(&temp, content)?;
    fs::rename(temp, exchange.join(name))
}

async fn wait_for(
    exchange: &Path,
    name: &str,
    cx: &mut AsyncApp,
    deadline: Instant,
) -> gpui::Result<PathBuf> {
    let path = exchange.join(name);
    wait(cx, deadline, name, |_| Ok(path.is_file())).await?;
    Ok(path)
}

async fn send_samples(
    cx: &mut AsyncApp,
    owner: View,
    exchange: &Path,
    phase: &str,
    deadline: Instant,
) -> gpui::Result<()> {
    wait_for(exchange, &format!("{phase}-ready"), cx, deadline).await?;
    for index in 0..10 {
        let audio = playing_audio(cx, owner)?;
        publish(
            exchange,
            &format!("{phase}-{index}"),
            &audio.position.as_micros().to_string(),
        )?;
        wait_for(exchange, &format!("{phase}-{index}-read"), cx, deadline).await?;
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    Ok(())
}

async fn receive_samples(
    cx: &mut AsyncApp,
    member: View,
    exchange: &Path,
    phase: &str,
    deadline: Instant,
    drifts: &mut Vec<Duration>,
) -> gpui::Result<()> {
    publish(exchange, &format!("{phase}-ready"), "")?;
    for index in 0..10 {
        let path = wait_for(exchange, &format!("{phase}-{index}"), cx, deadline).await?;
        let owner_micros = fs::read_to_string(path)?.parse::<u64>()?;
        let member = playing_audio(cx, member)?;
        drifts.push(Duration::from_micros(owner_micros).abs_diff(member.position));
        publish(exchange, &format!("{phase}-{index}-read"), "")?;
    }
    Ok(())
}

fn window(cx: &mut AsyncApp) -> gpui::Result<View> {
    cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: 900.,
                height: 600.,
                reduced_motion: true,
            },
        )
    })
}

fn require(condition: bool, message: &str) -> gpui::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(io::Error::other(message.to_owned()).into())
    }
}

async fn wait(
    cx: &mut AsyncApp,
    deadline: Instant,
    stage: &str,
    mut ready: impl FnMut(&mut AsyncApp) -> gpui::Result<bool>,
) -> gpui::Result<()> {
    while !ready(cx)? {
        require(
            Instant::now() < deadline,
            &format!("timed out during {stage}"),
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(30))
            .await;
    }
    Ok(())
}

fn ready_to_join(window: View, cx: &mut AsyncApp) -> gpui::Result<bool> {
    window.update(cx, |view, _, cx| {
        view.player.read(cx).can_start_shared_room()
    })
}

fn play_personal(cx: &mut AsyncApp, window: View, entry: QueueEntry) -> gpui::Result<()> {
    window.update(cx, |view, _, cx| {
        view.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| playback.play(vec![entry], 0))
        });
    })
}

fn personal_playing(cx: &mut AsyncApp, window: View) -> gpui::Result<bool> {
    window.update(cx, |view, _, cx| {
        let player = view.player.read(cx);
        player.is_playing() && player.position() > 0.2
    })
}

fn room_action(cx: &mut AsyncApp, window: View, action: RoomAction) -> gpui::Result<()> {
    window.update(cx, |view, window, cx| {
        view.dispatch_shared_room_action(action, window, cx)
    })
}

fn player_action(
    cx: &mut AsyncApp,
    window: View,
    action: SharedRoomUserAction,
) -> gpui::Result<()> {
    window.update(cx, |view, _, cx| {
        view.player
            .update(cx, |player, cx| player.transport(action, cx))
    })
}

fn room_status(cx: &mut AsyncApp, window: View) -> gpui::Result<RoomStatus> {
    window.update(cx, |view, _, _| view.shared_room_panel_state().status)
}

fn invitation(cx: &mut AsyncApp, window: View) -> gpui::Result<String> {
    window.update(cx, |view, _, _| {
        let host = view
            .shared_room
            .active
            .as_ref()
            .and_then(|room| room.connection.host())
            .ok_or_else(|| io::Error::other("host connection missing"))?;
        let (invite, _) = host
            .issue_invite()
            .map_err(|_| io::Error::other("fixture invitation failed"))?;
        invite
            .encode()
            .map_err(|_| io::Error::other("fixture invitation encoding failed").into())
    })?
}

fn room_revision(cx: &mut AsyncApp, window: View) -> gpui::Result<u64> {
    window
        .update(cx, |view, _, _| {
            view.shared_room
                .active
                .as_ref()
                .and_then(|room| room.connection.host())
                .and_then(|host| host.snapshot())
                .map(|snapshot| snapshot.revision)
        })?
        .ok_or_else(|| io::Error::other("host room snapshot missing").into())
}

fn check_read_only(cx: &mut AsyncApp, window: View, entries: &[EntryId]) -> gpui::Result<()> {
    let actions = [
        SharedRoomUserAction::Toggle,
        SharedRoomUserAction::SetPaused(true),
        SharedRoomUserAction::Previous,
        SharedRoomUserAction::Next,
        SharedRoomUserAction::Seek(Duration::from_secs(1)),
    ];
    window.update(cx, |view, _, cx| -> gpui::Result<()> {
        let queue = view
            .shared_room_queue()
            .ok_or_else(|| io::Error::other("guest queue missing"))?;
        require(
            !queue.owner
                && queue
                    .rows
                    .iter()
                    .map(|row| row.id)
                    .eq(entries.iter().copied())
                && queue
                    .rows
                    .iter()
                    .all(|row| !row.movable && !row.removable && row.title.is_some()),
            "guest queue did not expose read-only room entries",
        )?;
        view.player.update(cx, |player, cx| -> gpui::Result<()> {
            require(
                player.media_snapshot().is_none(),
                "guest published a Windows media session",
            )?;
            for action in actions {
                require(
                    !player.transport_available(action),
                    "guest transport was enabled",
                )?;
                player.transport(action, cx);
            }
            Ok(())
        })?;
        view.shared_room_queue_remove(entries[1], cx);
        view.shared_room_queue_select(entries[1], cx);
        Ok(())
    })?
}

fn track_matches(
    cx: &mut AsyncApp,
    window: View,
    entry: EntryId,
    profile: &str,
    paused: bool,
) -> gpui::Result<bool> {
    window.update(cx, |view, _, cx| {
        let player = view.player.read(cx);
        view.shared_room_queue()
            .is_some_and(|queue| queue.rows.iter().any(|row| row.id == entry && row.current))
            && player.shared_room_audio().is_some_and(|audio| {
                audio.ready
                    && audio.paused == paused
                    && !audio.buffering
                    && !audio.seeking
                    && !audio.error
            })
            && player
                .current()
                .and_then(|track| track.playlist.connected_source())
                == Some((PROVIDER, Some(profile)))
    })
}

fn position(cx: &mut AsyncApp, window: View) -> gpui::Result<f64> {
    window.update(cx, |view, _, cx| view.player.read(cx).position())
}

fn parked_position(
    cx: &mut AsyncApp,
    window: View,
    before_room: f64,
    joining: Instant,
) -> gpui::Result<f64> {
    let parked = window
        .update(cx, |view, _, cx| {
            view.player.read(cx).shared_room_parked_position()
        })?
        .ok_or_else(|| io::Error::other("room did not park a personal queue position"))?;
    require(
        parked >= (before_room - 0.15).max(0.15),
        &format!(
            "personal queue checkpoint {parked:.3}s went backwards from {before_room:.3}s during a {:.3}s connection",
            joining.elapsed().as_secs_f64()
        ),
    )?;
    Ok(parked)
}

fn paused_near_end(
    cx: &mut AsyncApp,
    window: View,
    entry: EntryId,
    profile: &str,
) -> gpui::Result<bool> {
    Ok(track_matches(cx, window, entry, profile, true)?
        && (position(cx, window)? - NEAR_END.as_secs_f64()).abs() <= 0.12)
}

fn playing_after_eof_seek(
    cx: &mut AsyncApp,
    window: View,
    entry: EntryId,
    profile: &str,
) -> gpui::Result<bool> {
    Ok(track_matches(cx, window, entry, profile, false)?
        && (9.5..=11.5).contains(&position(cx, window)?))
}

fn playing_audio(cx: &mut AsyncApp, window: View) -> gpui::Result<SharedRoomAudio> {
    let audio = window
        .update(cx, |view, _, cx| view.player.read(cx).shared_room_audio())?
        .ok_or_else(|| io::Error::other("room audio status missing"))?;
    require(
        audio.ready && !audio.paused && !audio.error,
        "room stopped during playback measurements",
    )?;
    Ok(audio)
}

fn restored(
    cx: &mut AsyncApp,
    window: View,
    entry: &QueueEntry,
    position: f64,
) -> gpui::Result<bool> {
    window.update(cx, |view, _, cx| {
        let player = view.player.read(cx);
        !player.in_shared_room()
            && player.shared_room_audio().is_none()
            && !player.is_playing()
            && player
                .current()
                .is_some_and(|current| current.same_recording(entry))
            && (player.position() - position).abs() <= 0.01
    })
}
