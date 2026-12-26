use std::{
    env, fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{AsyncApp, QuitMode, WindowHandle, px, size};
use serde_json::{Value, json};

use crate::{
    model::{PublicLink, public_link, region},
    music::{ObjectKind, independent::CatalogDetail},
    storage::Store,
    telemetry::diagnostics,
    ui::{
        CaptureLayout, MainView, application, components::artwork::cover_revision,
        open_capture_window_for_native_resize,
    },
};

use super::{
    draw_evidence, enable_accessibility,
    unified_artist::{focus_control, named, node, nodes, press, snapshot},
};

const RELATED_ID: &str = "public-music-related-";
const ARTIST_ID: &str = "1285818";
const EDITION_ID: &str = "1567147188";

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
        open_capture_window_for_native_resize(
            cx,
            CaptureLayout {
                width: 1200.0,
                height: 1200.0,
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

    let storefront = region().to_ascii_lowercase();
    let artist_url = format!("https://music.apple.com/{storefront}/artist/{ARTIST_ID}");
    let artist_link = public_link(&artist_url)
        .ok_or_else(|| io::Error::other(format!("Invalid artist address {artist_url}")))?;
    window.update(cx, |view, native, cx| {
        view.submit_catalog(ObjectKind::Artist, artist_url, native, cx);
    })?;
    let (artist, artist_tree, artist_artwork) =
        wait_card(window, &artist_link, evidence, "artist", cx).await?;
    verify_controls(&artist_tree, &artist)?;
    let albums = artist
        .related
        .iter()
        .filter(|hit| hit.link.kind == ObjectKind::Album)
        .count();
    println!(
        "Artist: {} {}, albums={albums}, partial={}",
        artist.item.title, artist.item.link.url, artist.partial
    );
    let edition_url = format!("https://music.apple.com/{storefront}/album/{EDITION_ID}");
    let (index, edition) = artist
        .related
        .iter()
        .enumerate()
        .find(|(_, hit)| hit.link.kind == ObjectKind::Album && hit.link.url == edition_url)
        .ok_or_else(|| io::Error::other(format!("No discography row for {edition_url}")))?;
    let target = format!(r#"NamedInteger("public-release-card", {index})"#);
    if !nodes(&artist_tree).any(|row| {
        row["element_id"] == target
            && row["aria"]["label"]
                .as_str()
                .is_some_and(|label| label.starts_with(&edition.title))
    }) {
        return Err(
            io::Error::other(format!("Missing accessible discography row {target}")).into(),
        );
    }
    println!("Opening native discography row {target}");
    press(window, &target, cx)?;
    let (release, edition_tree, edition_artwork) =
        wait_card(window, &edition.link, evidence, "edition-tracklist", cx).await?;
    verify_controls(&edition_tree, &release)?;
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
    let caa_url = release
        .item
        .artwork
        .as_deref()
        .filter(|url| url.starts_with("https://coverartarchive.org/"));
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
    window.update(cx, |_, native, _| {
        native.resize(size(px(800.), px(620.)));
        native.refresh();
    })?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let viewport = window.update(cx, |_, native, _| native.viewport_size())?;
        if (f32::from(viewport.width) - 800.).abs() <= 2.
            && (f32::from(viewport.height) - 620.).abs() <= 2.
        {
            break;
        }
        delay_until(deadline, "Resizing guest edition to 800 × 620 DIP", cx).await?;
    }
    let narrow_tree = capture(window, evidence, "edition-tracklist-800", cx)?;
    verify_controls(&narrow_tree, &release)?;
    focus_control(window, &expected_ids[0], cx)?;
    window.update(cx, |_, native, _| native.remove_window())?;
    Ok(json!({
        "accounts": 0,
        "artist": {"title": artist.item.title, "url": artist.item.link.url, "album_count": albums,
                   "partial": artist.partial, "artwork": artist_artwork},
        "edition": {"title": release.item.title, "url": release.item.link.url, "edition": release.item.edition, "year": release.item.year,
                    "selected_row_id": target, "track_count": tracks.len(), "native_track_ids": native_tracks,
                    "narrow_keyboard_track": expected_ids[0], "artwork": edition_artwork,
                    "tracks": tracks.iter().map(|(_, hit)| json!({"title": hit.title, "position": hit.disc_track, "url": hit.link.url})).collect::<Vec<_>>()},
        "caa": {"advertised_url": caa_url}
    }))
}

async fn wait_card(
    window: WindowHandle<MainView>,
    selected: &PublicLink,
    evidence: &Path,
    frame: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<(CatalogDetail, Value, &'static str)> {
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        snapshot(window, cx)?;
        if let Some(detail) = window.update(cx, |view, _, _| view.music.public_detail.clone())? {
            let url = detail
                .as_ref()
                .ok()
                .and_then(|detail| detail.item.artwork.as_deref());
            let artwork = artwork_source_state(window, url, cx).await?;
            let tree = capture(window, evidence, frame, cx)?;
            let detail = detail.map_err(|error| {
                io::Error::other(format!("Opening {}: {error:?}", selected.url))
            })?;
            if &detail.item.link != selected || node(&tree, "public-music-title").is_none() {
                return Err(io::Error::other(format!(
                    "Native detail selected {} but opened {}",
                    selected.url, detail.item.link.url
                ))
                .into());
            }
            return Ok((detail, tree, artwork));
        }
        if Instant::now() >= deadline {
            capture(window, evidence, frame, cx)?;
        }
        delay_until(deadline, &selected.url, cx).await?;
    }
}

async fn artwork_source_state(
    window: WindowHandle<MainView>,
    url: Option<&str>,
    cx: &mut AsyncApp,
) -> gpui::Result<&'static str> {
    let Some(url) = url else {
        return Ok("no_catalog_url");
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        snapshot(window, cx)?;
        if window.update(cx, |_, _, cx| cover_revision(url, cx).is_some())? {
            return Ok("source_ready");
        }
        if Instant::now() >= deadline {
            return Ok("source_unresolved_after_wait");
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
}

fn verify_controls(tree: &Value, page: &CatalogDetail) -> gpui::Result<()> {
    let apple = crate::tr!("independent.apple-link");
    let header = format!("public-origin-{}-1", usize::MAX);
    if node(tree, &header).is_none_or(|node| node["aria"]["label"] != apple)
        || nodes(tree)
            .filter(|node| node["aria"]["label"] == apple)
            .count()
            != 1
    {
        return Err(io::Error::other("Expected one Apple Music link in the card header").into());
    }
    let play = node(tree, "public-music-listen");
    if page.item.link.kind == ObjectKind::Album {
        let label = crate::trf!("acq.listen-named", name = page.item.title.clone());
        if play.is_none_or(|n| n["aria"]["label"] != label) {
            return Err(io::Error::other("Missing edition search and play action").into());
        }
    } else if play.is_some() {
        return Err(io::Error::other("Unexpected artist playback action").into());
    }
    let notice = if play.is_some()
        || nodes(tree).any(|n| {
            n["element_id"]
                .as_str()
                .is_some_and(|id| id.contains("public-track-listen-"))
        }) {
        crate::tr!("independent.auto-download")
    } else {
        crate::tr!("independent.download-only")
    };
    if node(tree, "public-music-rights").is_none_or(|node| node["aria"]["label"] != notice) {
        return Err(io::Error::other("Missing the short catalog notice").into());
    }
    let idle = crate::tr!("player.nothing-playing");
    let hint = crate::tr!("player.pick-track");
    if node(tree, "player-track").is_none_or(|node| {
        node["aria"]["label"] != idle
            || node["aria"]["value"] != idle
            || node["aria"]["description"] != hint
    }) {
        return Err(io::Error::other("Missing accessible idle player information").into());
    }
    let scope = crate::tr!("space.all-sources");
    if node(tree, "library-source-select")
        .and_then(|node| node["aria"]["label"].as_str())
        .is_none_or(|label| !label.contains(scope))
    {
        return Err(io::Error::other("Missing unified music scope").into());
    }
    Ok(())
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

fn collect_track_ids<'a>(tree: &'a Value, key: &Value, ids: &mut Vec<&'a str>) {
    let node = &tree["nodes"][key.as_str().unwrap_or_default()];
    if let Some(id) = node["element_id"].as_str()
        && id.contains(RELATED_ID)
        && id.contains("/song/")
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
