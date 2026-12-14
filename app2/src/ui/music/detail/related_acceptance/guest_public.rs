use std::{
    env, fs, io,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{AsyncApp, QuitMode, WindowHandle};
use serde_json::{Value, json};

use crate::{
    music::{ObjectKind, independent::CatalogDetail},
    storage::Store,
    telemetry::diagnostics,
    ui::{CaptureLayout, MainView, application, components::artwork, open_capture_window},
};

use super::{
    enable_accessibility,
    unified_artist::{Scene, capture, node, nodes, press, snapshot},
};

const SCENE: Scene = Scene {
    name: "guest-public",
    width: 1200,
    height: 900,
    scaled: false,
    contrast: false,
    reduced_motion: true,
};

#[test]
#[ignore = "opens a live public artist and edition from a fresh native profile"]
fn native_guest_search_opens_public_artist_and_edition() {
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(!profile.join("mediadeka.sqlite3").exists());
    let evidence = PathBuf::from(env::var_os(super::EVIDENCE).unwrap()).join(SCENE.name);
    fs::create_dir_all(&evidence).unwrap();
    diagnostics::start();
    let outcome = Arc::new(Mutex::new(None));
    let completed = Arc::clone(&outcome);
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                *completed.lock().unwrap() = Some(verify(cx).await);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    let accounts = crate::runtime::wait(
        crate::runtime::database().spawn(move || Store::open(&profile)?.accounts()),
    )
    .unwrap();
    assert!(accounts.is_empty());
    let report = diagnostics::report().unwrap();
    fs::write(evidence.join("transport.json"), &report).unwrap();
    let report: Value = serde_json::from_slice(&report).unwrap();
    let caa: Vec<_> = report["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["provider"] == "cover_art_archive")
        .map(|event| json!({"operation": event["operation"], "status": event["status"], "error": event["error"]}))
        .collect();
    println!("CAA transport: {}", json!(caa));
    let result = outcome.lock().unwrap().take().unwrap().unwrap();
    println!("{result}");
    fs::write(
        evidence.join("result.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
}

async fn verify(cx: &mut AsyncApp) -> gpui::Result<Value> {
    let window = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: SCENE.width as f32,
                height: SCENE.height as f32,
                reduced_motion: SCENE.reduced_motion,
            },
        )
    })?;
    enable_accessibility(window, SCENE.scaled, cx)?;
    window.update(cx, |view, native, cx| {
        view.start_desktop(Instant::now(), native, cx);
    })?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        snapshot(window, cx)?;
        if window.update(cx, |view, _, cx| {
            view.home_status_for_capture() == Some("independent")
                && view.sidebar_home_source() == (None, None)
                && view.independent_search_scope(cx)
        })? {
            break;
        }
        delay_until(deadline, "Guest workspace did not open", cx).await?;
    }

    let artist =
        search_and_open(window, ObjectKind::Artist, "Nick Drake", "Nick Drake", cx).await?;
    let albums = artist
        .related
        .iter()
        .filter(|hit| hit.link.kind == ObjectKind::Album)
        .count();
    println!(
        "Artist: {} {}, albums={albums}, partial={}",
        artist.item.title, artist.item.link.url, artist.partial
    );
    let release = search_and_open(window, ObjectKind::Album, "Pink Moon", "Pink Moon", cx).await?;
    let tracks: Vec<_> = release
        .related
        .iter()
        .filter(|hit| hit.link.kind == ObjectKind::Track)
        .collect();
    let slots: std::collections::BTreeSet<_> =
        tracks.iter().filter_map(|hit| hit.disc_track).collect();
    if release.partial || tracks.is_empty() || slots.len() != tracks.len() {
        return Err(io::Error::other(format!(
            "Incomplete edition {} (partial={}, tracks={}, positions={})",
            release.item.link.url,
            release.partial,
            tracks.len(),
            slots.len()
        ))
        .into());
    }
    if release
        .item
        .link
        .url
        .starts_with("https://musicbrainz.org/")
        && !tracks
            .iter()
            .map(|track| &track.title)
            .eq(&release.item.tracklist)
    {
        return Err(
            io::Error::other("Edition tracklist differs from the native track rows").into(),
        );
    }
    let caa_url = release
        .item
        .artwork
        .as_deref()
        .filter(|url| url.starts_with("https://coverartarchive.org/"));
    let mut caa_decoded = false;
    if let Some(url) = caa_url {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            snapshot(window, cx)?;
            caa_decoded = window.update(cx, |_, _, cx| artwork::decoded_for_capture(url, cx))?;
            if caa_decoded {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
    }
    let edition_tree = capture(window, SCENE, "edition-tracklist", cx)?;
    let native_tracks = nodes(&edition_tree)
        .filter(|item| {
            item["element_id"].as_str().is_some_and(|id| {
                id.contains("public-music-related-")
                    && (id.contains("/recording/") || id.contains("/song/"))
            })
        })
        .count();
    if native_tracks != tracks.len() {
        return Err(io::Error::other(format!(
            "Native edition card has {native_tracks}/{} track rows",
            tracks.len()
        ))
        .into());
    }
    window.update(cx, |_, native, _| native.remove_window())?;
    Ok(json!({
        "accounts": 0,
        "artist": {"title": artist.item.title, "url": artist.item.link.url, "album_count": albums, "partial": artist.partial},
        "edition": {"title": release.item.title, "url": release.item.link.url, "edition": release.item.edition, "year": release.item.year,
                    "track_count": tracks.len(), "native_track_rows": native_tracks, "tracks": tracks.iter().map(|hit| &hit.title).collect::<Vec<_>>()},
        "caa": {"advertised_url": caa_url, "decoded": caa_decoded}
    }))
}

async fn search_and_open(
    window: WindowHandle<MainView>,
    kind: ObjectKind,
    query: &str,
    title: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<CatalogDetail> {
    let (search_frame, detail_frame, mb_path, apple_path) = match kind {
        ObjectKind::Artist => ("artist-search", "artist", "/artist/", "/artist/"),
        ObjectKind::Album => ("album-search", "edition", "/release/", "/album/"),
        _ => unreachable!(),
    };
    window.update(cx, |view, native, cx| {
        view.submit_catalog(kind, query.into(), native, cx)
    })?;
    let deadline = Instant::now() + Duration::from_secs(35);
    let target = loop {
        snapshot(window, cx)?;
        if !window.update(cx, |view, _, _| view.global_search_pending())?
            || Instant::now() >= deadline
        {
            let tree = capture(window, SCENE, search_frame, cx)?;
            let pick = |host, path| {
                nodes(&tree).find_map(|item| {
                    let id = item["element_id"].as_str()?;
                    let label = item["aria"]["label"].as_str()?;
                    let correct_artist = kind == ObjectKind::Artist || label.contains("Nick Drake");
                    (id.contains(&format!("public-music-result-https://{host}/"))
                        && id.contains(path)
                        && label.starts_with(title)
                        && correct_artist)
                        .then(|| id.to_owned())
                })
            };
            break pick("musicbrainz.org", mb_path)
                .or_else(|| pick("music.apple.com", apple_path))
                .ok_or_else(|| {
                    io::Error::other(format!("No public {title} result in {search_frame}"))
                })?;
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    };
    println!("Opening native search row {target}");
    press(window, &target, cx)?;
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        snapshot(window, cx)?;
        if let Some(detail) = window.update(cx, |view, _, _| view.music.public_detail.clone())? {
            let tree = capture(window, SCENE, detail_frame, cx)?;
            let detail =
                detail.map_err(|error| io::Error::other(format!("Opening {target}: {error:?}")))?;
            if detail.item.title != title || node(&tree, "public-music-title").is_none() {
                return Err(io::Error::other(format!("Native detail did not open {title}")).into());
            }
            return Ok(detail);
        }
        delay_until(deadline, &target, cx).await?;
    }
}

async fn delay_until(deadline: Instant, context: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    if Instant::now() >= deadline {
        return Err(io::Error::other(format!("Timed out: {context}")).into());
    }
    cx.background_executor()
        .timer(Duration::from_millis(100))
        .await;
    Ok(())
}
