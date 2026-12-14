use std::{
    env, fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{AsyncApp, QuitMode, WindowHandle};
use serde_json::{Value, json};

use crate::{
    model::public_link,
    music::{ObjectKind, independent::CatalogDetail},
    storage::Store,
    telemetry::diagnostics,
    ui::{CaptureLayout, MainView, application, components::artwork, open_capture_window},
};

use super::{
    draw_evidence, enable_accessibility,
    unified_artist::{named, node, nodes, press, snapshot},
};

const RESULT_ID: &str = "public-music-result-";
const RELATED_ID: &str = "public-music-related-";

#[test]
#[ignore = "opens a live public artist and edition from a fresh native profile"]
fn native_guest_search_opens_public_artist_and_edition() {
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(!profile.join("mediadeka.sqlite3").exists());
    let evidence_root = PathBuf::from(env::var_os(super::EVIDENCE).unwrap());
    fs::create_dir_all(&evidence_root).unwrap();
    let evidence = tempfile::Builder::new()
        .prefix("guest-public-")
        .tempdir_in(evidence_root)
        .unwrap()
        .keep();
    println!("Guest search evidence: {}", evidence.display());
    diagnostics::start();
    let outcome = Arc::new(Mutex::new(None));
    let completed = Arc::clone(&outcome);
    let capture_dir = evidence.clone();
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                *completed.lock().unwrap() = Some(verify(&capture_dir, cx).await);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    let accounts = crate::runtime::wait(
        crate::runtime::database().spawn(move || Store::open(&profile)?.accounts()),
    )
    .unwrap();
    assert!(accounts.is_empty());
    let report: Value = serde_json::from_slice(&diagnostics::report().unwrap()).unwrap();
    let caa: Vec<_> = report["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["provider"] == "cover_art_archive")
        .map(|event| json!({"operation": event["operation"], "status": event["status"], "error": event["error"]}))
        .collect();
    let caa = json!(caa);
    fs::write(
        evidence.join("caa-transport.json"),
        serde_json::to_vec_pretty(&caa).unwrap(),
    )
    .unwrap();
    println!("CAA transport: {caa}");
    let result = outcome.lock().unwrap().take().unwrap().unwrap();
    println!("{result}");
    fs::write(
        evidence.join("result.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
}

async fn verify(evidence: &Path, cx: &mut AsyncApp) -> gpui::Result<Value> {
    let window = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: 1200.0,
                height: 900.0,
                reduced_motion: true,
            },
        )
    })?;
    enable_accessibility(window, false, cx)?;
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

    let artist = search_and_open(window, ObjectKind::Artist, evidence, cx).await?;
    let albums = artist
        .related
        .iter()
        .filter(|hit| hit.link.kind == ObjectKind::Album)
        .count();
    println!(
        "Artist: {} {}, albums={albums}, partial={}",
        artist.item.title, artist.item.link.url, artist.partial
    );
    let release = search_and_open(window, ObjectKind::Album, evidence, cx).await?;
    let tracks: Vec<_> = release
        .related
        .iter()
        .enumerate()
        .filter(|(_, hit)| hit.link.kind == ObjectKind::Track)
        .collect();
    let slots: std::collections::BTreeSet<_> = tracks
        .iter()
        .filter_map(|(_, hit)| hit.disc_track)
        .collect();
    if release.partial
        || tracks.is_empty()
        || slots.len() != tracks.len()
        || !slots
            .iter()
            .copied()
            .eq(tracks.iter().filter_map(|(_, hit)| hit.disc_track))
    {
        return Err(io::Error::other(format!(
            "Incomplete or unordered edition {} (partial={}, tracks={}, positions={})",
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
            .map(|(_, track)| &track.title)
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
    let edition_tree = capture(window, evidence, "edition-tracklist", cx)?;
    let mut native_tracks = Vec::new();
    collect_track_ids(&edition_tree, &edition_tree["root"], &mut native_tracks);
    let expected_ids: Vec<_> = tracks
        .iter()
        .map(|(index, hit)| named(&format!("{RELATED_ID}{index}-{}", hit.link.url)))
        .collect();
    if !native_tracks
        .iter()
        .copied()
        .eq(expected_ids.iter().map(String::as_str))
    {
        return Err(io::Error::other(format!(
            "Native track IDs or order differ for {}: {}/{}, expected ordered IDs for each position",
            release.item.link.url, native_tracks.len(), tracks.len()
        ))
        .into());
    }
    window.update(cx, |_, native, _| native.remove_window())?;
    Ok(json!({
        "accounts": 0,
        "artist": {"title": artist.item.title, "url": artist.item.link.url, "album_count": albums, "partial": artist.partial},
        "edition": {"title": release.item.title, "url": release.item.link.url, "edition": release.item.edition, "year": release.item.year,
                    "track_count": tracks.len(), "native_track_ids": native_tracks,
                    "tracks": tracks.iter().map(|(_, hit)| json!({"title": hit.title, "position": hit.disc_track, "url": hit.link.url})).collect::<Vec<_>>()},
        "caa": {"advertised_url": caa_url, "decoded": caa_decoded}
    }))
}

async fn search_and_open(
    window: WindowHandle<MainView>,
    kind: ObjectKind,
    evidence: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<CatalogDetail> {
    let (query, title, search_frame, detail_frame, mb_path, apple_path) = match kind {
        ObjectKind::Artist => (
            "Nick Drake",
            "Nick Drake",
            "artist-search",
            "artist",
            "/artist/",
            "/artist/",
        ),
        ObjectKind::Album => (
            "Pink Moon Nick Drake",
            "Pink Moon",
            "album-search",
            "edition",
            "/release/",
            "/album/",
        ),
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
            let tree = capture(window, evidence, search_frame, cx)?;
            let pick = |host, path| {
                nodes(&tree).find_map(|item| {
                    let id = item["element_id"].as_str()?;
                    let label = item["aria"]["label"].as_str()?;
                    let correct_artist = kind == ObjectKind::Artist || label.contains("Nick Drake");
                    (id.contains(&format!("{RESULT_ID}https://{host}/"))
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
    let selected = element_name(&target)
        .as_deref()
        .and_then(|id| id.strip_prefix(RESULT_ID))
        .and_then(public_link)
        .ok_or_else(|| io::Error::other(format!("Missing public link in {target}")))?;
    println!("Opening native search row {target}");
    press(window, &target, cx)?;
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        snapshot(window, cx)?;
        if let Some(detail) = window.update(cx, |view, _, _| view.music.public_detail.clone())? {
            let tree = capture(window, evidence, detail_frame, cx)?;
            let detail =
                detail.map_err(|error| io::Error::other(format!("Opening {target}: {error:?}")))?;
            if detail.item.link != selected || node(&tree, "public-music-title").is_none() {
                return Err(io::Error::other(format!(
                    "Native detail selected {} but opened {}",
                    selected.url, detail.item.link.url
                ))
                .into());
            }
            return Ok(detail);
        }
        delay_until(deadline, &target, cx).await?;
    }
}

fn capture(
    window: WindowHandle<MainView>,
    evidence: &Path,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    Ok(serde_json::from_str(&draw_evidence(
        window,
        Some(evidence),
        name,
        cx,
    )?)?)
}

fn element_name(id: &str) -> Option<String> {
    serde_json::from_str(id.strip_prefix("Name(")?.strip_suffix(')')?).ok()
}

fn collect_track_ids<'a>(tree: &'a Value, key: &Value, ids: &mut Vec<&'a str>) {
    let node = &tree["nodes"][key.as_str().unwrap_or_default()];
    if let Some(id) = node["element_id"].as_str()
        && id.contains(RELATED_ID)
        && (id.contains("/recording/") || id.contains("/song/"))
    {
        ids.push(id);
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            collect_track_ids(tree, child, ids);
        }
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
