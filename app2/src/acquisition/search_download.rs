mod preflight;
pub(crate) use preflight::{
    DeclaredReleaseQuality, ReleaseSelection, preflight_search_hit, recommend_release,
};

use std::{collections::BTreeSet, path::Path};

use super::{
    Preview, PreviewOrigin, TorrentSearchHit, accept, catalog_preview, reviewed_file_size, sources,
    torrent::TorrentManifest,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReleaseAvailability {
    NotChecked,
}

pub(crate) struct ReleasePicker {
    pub(crate) preview: Preview,
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) album: Option<String>,
    pub(crate) edition: Option<String>,
    pub(crate) year: Option<u16>,
    pub(crate) availability: ReleaseAvailability,
    pub(crate) complete: bool,
}

pub(crate) fn release_picker(
    profile_dir: &Path,
    hit: &TorrentSearchHit,
) -> Result<ReleasePicker, String> {
    checked_release_picker(profile_dir, hit).map(|(picker, _)| picker)
}

fn checked_release_picker(
    profile_dir: &Path,
    hit: &TorrentSearchHit,
) -> Result<(ReleasePicker, bool), String> {
    let (preview, complete) = checked_preview(profile_dir, hit, true)?;
    let source = &preview.sources[0];
    let picker = ReleasePicker {
        title: source.label.clone(),
        artist: source.artist.clone(),
        album: source.album.clone(),
        edition: source.edition.clone(),
        year: source.year,
        availability: ReleaseAvailability::NotChecked,
        complete,
        preview,
    };
    Ok((picker, complete))
}

#[cfg(test)]
pub(crate) fn preview_search_hit(
    profile_dir: &Path,
    hit: &TorrentSearchHit,
) -> Result<Preview, String> {
    checked_preview(profile_dir, hit, true).map(|(preview, _)| preview)
}

fn checked_preview(
    profile_dir: &Path,
    hit: &TorrentSearchHit,
    verify_metainfo: bool,
) -> Result<(Preview, bool), String> {
    let offered = file_indices(&hit.file_indices)?;
    if hit.direct_recording.is_some() {
        let reviewed = sources::owned_http::load(profile_dir, &hit.catalog_pin)?
            .ok_or("The HTTP original is no longer registered")?;
        reviewed.check_current(profile_dir)?;
        if reviewed.search_hit() != *hit {
            return Err("The selected original no longer matches the saved grant".into());
        }
        return Ok((
            super::owned_http_preview(&reviewed, PreviewOrigin::Registered),
            false,
        ));
    }
    let (catalog, _) = sources::load_catalog(profile_dir, &hit.catalog_pin)?;
    if catalog.digest() != hit.catalog_pin {
        return Err("The search result no longer matches the saved catalog".into());
    }
    let mut preview = catalog_preview(&catalog, PreviewOrigin::Registered);
    preview.sources.retain(|source| source.id == hit.source_id);
    let [source] = preview.sources.as_mut_slice() else {
        return Err("The selected search source is no longer available".into());
    };
    if !source.allows_participation {
        return Err("The selected search source no longer permits participation".into());
    }
    let source_file_count = source.files.len();
    source.files.retain(|file| offered.contains(&file.index));
    if source.files.len() != offered.len() {
        return Err("The saved source does not cover every file in the search result".into());
    }
    source.files.sort_unstable_by_key(|file| file.index);
    if verify_metainfo {
        let candidate = catalog
            .entries()
            .iter()
            .find(|candidate| candidate.source_id == source.id)
            .ok_or("The selected search source is no longer available")?;
        let approved = catalog.approve(&hit.catalog_pin, &source.id, true, false)?;
        let bytes = sources::read_registered_metainfo(profile_dir, &hit.catalog_pin, &approved)?;
        let manifest = TorrentManifest::admit(&approved, &bytes, candidate.magnet.as_deref())?;
        for file in &source.files {
            reviewed_file_size(&manifest, &approved, file.index as usize)?;
        }
    }
    let complete = source_file_count == source.files.len();
    Ok((preview, complete))
}

pub(crate) fn accept_search_hit(
    profile_dir: &Path,
    hit: &TorrentSearchHit,
    files: &[u32],
    consent: bool,
) -> Result<Vec<i64>, String> {
    if !consent {
        return Err("The download has not been approved".into());
    }
    let selected = file_indices(files)?;
    let (preview, _) = checked_preview(profile_dir, hit, false)?;
    let offered = &preview.sources[0].files;
    if selected
        .iter()
        .any(|index| !offered.iter().any(|file| &file.index == index))
    {
        return Err("Selected files must be part of the approved search result".into());
    }
    accept(
        profile_dir,
        &preview,
        &hit.source_id,
        &hit.catalog_pin,
        files,
        consent,
    )
}

fn file_indices(files: &[u32]) -> Result<BTreeSet<u32>, String> {
    if files.is_empty() || files.len() > 256 {
        return Err("Select between one and 256 files".into());
    }
    let unique = files.iter().copied().collect::<BTreeSet<_>>();
    if unique.len() != files.len() {
        return Err("The file selection contains duplicates".into());
    }
    Ok(unique)
}

#[cfg(test)]
mod tests {
    use std::{fs, net::TcpListener};

    use serde_json::json;
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::acquisition::{
        TorrentSearchQuery, acceptance::catalog, install_catalog, preview, revoke_catalog,
        search_authorized_torrents,
    };

    #[test]
    fn release_picker_reloads_declared_metadata_and_lists_only_selected_tracks() {
        let profile = tempfile::tempdir().unwrap();
        let package = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let (path, _) = catalog(package.path(), &listener);
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let source = &mut document["entries"][0];
        source["album"] = json!("Independent release");
        source["edition"] = json!("2020 remaster");
        source["year"] = json!(2020);
        let files = source["files"].as_array_mut().unwrap();
        files[0]["version"] = json!("clean");
        files[0]["audio_format"] = json!("flac");
        files[1]["version"] = json!("explicit");
        files.reverse();
        let bytes = serde_json::to_vec(&document).unwrap();
        fs::write(&path, &bytes).unwrap();
        let pin = format!("{:x}", Sha256::digest(&bytes));
        install_catalog(profile.path(), &preview(&path).unwrap(), &pin).unwrap();

        let mut query = TorrentSearchQuery {
            album: Some("Independent release".into()),
            ..Default::default()
        };
        let mut track_hit = search_authorized_torrents(profile.path(), &query)
            .unwrap()
            .pop()
            .unwrap();
        track_hit.edition = Some("incorrect stale UI metadata".into());
        track_hit.year = Some(1970);
        track_hit.artist = "not the declared artist".into();
        let release = release_picker(profile.path(), &track_hit).unwrap();
        assert_eq!(release.title, "Generated tones");
        assert_eq!(release.artist, "Mediadeka fixture");
        assert_eq!(release.album.as_deref(), Some("Independent release"));
        assert_eq!(release.edition.as_deref(), Some("2020 remaster"));
        assert_eq!(release.year, Some(2020));
        assert_eq!(release.availability, ReleaseAvailability::NotChecked);
        let files = &release.preview.sources[0].files;
        assert_eq!(
            files.iter().map(|file| file.index).collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(files[0].version.as_deref(), Some("clean"));
        assert_eq!(files[0].declared_format.unwrap().label(), "FLAC");
        assert_eq!(files[1].version.as_deref(), Some("explicit"));
        assert_eq!(files[1].declared_format, None);

        query.track = Some("Fixture two".into());
        let hit = search_authorized_torrents(profile.path(), &query)
            .unwrap()
            .pop()
            .unwrap();
        let chosen = release_picker(profile.path(), &hit).unwrap();
        let [file] = chosen.preview.sources[0].files.as_slice() else {
            panic!("track selection widened to album");
        };
        assert_eq!(file.index, 1);
        assert!(accept_search_hit(profile.path(), &hit, &[0], true).is_err());
        assert!(accept_search_hit(profile.path(), &hit, &[1], false).is_err());
        revoke_catalog(profile.path(), &pin).unwrap();
        assert!(release_picker(profile.path(), &hit).is_err());
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}
