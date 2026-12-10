use std::{collections::BTreeSet, path::Path};

use super::{Preview, TorrentSearchHit, accept, load_catalog};

pub(crate) fn preview_search_hit(
    profile_dir: &Path,
    hit: &TorrentSearchHit,
) -> Result<Preview, String> {
    let offered = file_indices(&hit.file_indices)?;
    let mut preview = load_catalog(profile_dir, &hit.catalog_pin)?;
    if preview.catalog_digest != hit.catalog_pin {
        return Err("The search result no longer matches the saved catalog".into());
    }
    preview.sources.retain(|source| source.id == hit.source_id);
    let [source] = preview.sources.as_mut_slice() else {
        return Err("The selected search source is no longer available".into());
    };
    if !source.allows_participation {
        return Err("The selected search source no longer permits participation".into());
    }
    source.files.retain(|file| offered.contains(&file.index));
    if source.files.len() != offered.len() {
        return Err("The saved source does not cover every file in the search result".into());
    }
    Ok(preview)
}

pub(crate) fn accept_search_hit(
    profile_dir: &Path,
    hit: &TorrentSearchHit,
    files: &[u32],
    consent: bool,
) -> Result<Vec<i64>, String> {
    if !consent {
        return Err("BitTorrent participation has not been approved".into());
    }
    let selected = file_indices(files)?;
    let preview = preview_search_hit(profile_dir, hit)?;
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
