use std::{
    collections::HashSet,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use super::*;

pub(super) fn apply(
    store: &Store,
    source: &SourceId,
    register: Option<&Source>,
    scan: &FolderScan,
    cancelled: &AtomicBool,
) -> Result<VideoScanOutcome> {
    let check = || {
        if cancelled.load(Ordering::Acquire) {
            Err(StoreError::ImportCancelled)
        } else {
            Ok(())
        }
    };
    check()?;
    let mut connection = store.connect()?;
    let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if let Some(register) = register
        && register_source(&tx, register)? != *source
    {
        return Err(StoreError::InvalidData);
    }
    let mut existing = existing_items(&tx, source)?;
    let mut by_id: HashMap<VideoId, String> = existing
        .iter()
        .map(|(path, row)| (row.id.clone(), path.clone()))
        .collect();
    let mut candidates: HashMap<VideoId, &ScannedVideo> = HashMap::new();
    for file in &scan.files {
        check()?;
        let path_id = VideoId::for_video(source, &file.locator);
        let row = existing.get(&file.locator);
        let id = if file.id == path_id {
            row.filter(|row| row.resume_key.as_slice() == file.resume_key.as_bytes())
                .map(|row| row.id.clone())
                .unwrap_or(path_id)
        } else {
            file.id.clone()
        };
        let chosen = candidates.entry(id.clone()).or_insert(file);
        if by_id.get(&id) == Some(&file.locator) {
            *chosen = file;
        }
    }

    let mut outcome = VideoScanOutcome::default();
    let touched: HashSet<_> = candidates
        .values()
        .map(|file| file.locator.as_str())
        .collect();
    for (id, file) in &candidates {
        check()?;
        let Some(row) = existing.get_mut(&file.locator) else {
            continue;
        };
        if row.id == *id {
            continue;
        }
        if row.id == VideoId::for_video(source, &file.locator)
            && row.resume_key.as_slice() == file.resume_key.as_bytes()
            && !by_id.contains_key(id)
        {
            tx.pragma_update(None, "defer_foreign_keys", 1)?;
            promote(&tx, &row.id, id)?;
            by_id.remove(&row.id);
            by_id.insert(id.clone(), file.locator.clone());
            row.id = id.clone();
        } else {
            tx.execute(
                "UPDATE video_item SET locator = 'missing-video:' || id, availability = 'missing'
                 WHERE id = ?1",
                [row.id.as_str()],
            )?;
        }
    }
    for (locator, row) in &existing {
        check()?;
        if touched.contains(locator.as_str())
            || row.availability == VideoAvailability::Missing
            || scan.coverage.as_ref().is_some_and(|paths| {
                !paths
                    .iter()
                    .any(|path| Path::new(locator).starts_with(path))
            })
        {
            continue;
        }
        outcome.missing += 1;
        if !candidates.contains_key(&row.id) {
            tx.execute(
                "UPDATE video_item SET availability = 'missing' WHERE id = ?1",
                [row.id.as_str()],
            )?;
        }
    }
    let mut titles = HashMap::new();
    for file in &scan.files {
        check()?;
        let id = if candidates
            .get(&file.id)
            .is_some_and(|chosen| chosen.locator == file.locator)
        {
            &file.id
        } else if let Some(row) = existing.get(&file.locator)
            && candidates
                .get(&row.id)
                .is_some_and(|chosen| chosen.locator == file.locator)
        {
            &row.id
        } else {
            continue;
        };
        let row = existing.get(&file.locator);
        if row.is_some_and(|row| {
            row.id == *id
                && row.size_bytes == file.size_bytes
                && row.modified_at_ms == file.modified_at_ms
                && row.resume_key.as_slice() == file.resume_key.as_bytes()
                && row.availability == VideoAvailability::Available
                && row.title_id.as_deref() == Some(file.title_id.as_str())
                && row.season_id.as_deref() == file.season_id.as_ref().map(SeasonId::as_str)
                && row.episode_id.as_deref() == file.episode_id.as_ref().map(EpisodeId::as_str)
        }) {
            if file.poster_uri.is_some() {
                upsert_title(&tx, file, &mut titles)?;
            }
            outcome.unchanged += 1;
            continue;
        }
        if row.is_some() {
            outcome.updated += 1;
        } else {
            outcome.added += 1;
        }
        if let Some(old) = by_id.get(id).filter(|path| **path != file.locator)
            && let Some(previous) = existing.get(old)
        {
            tx.execute(
                "INSERT OR IGNORE INTO local_video_resume(file_key, position_ms, saved_at_ms)
                 SELECT ?1, position_ms, saved_at_ms FROM local_video_resume WHERE file_key=?2",
                params![file.resume_key.as_bytes().as_slice(), previous.resume_key],
            )?;
        }
        if *id == file.id {
            upsert_video(&tx, source, file, &mut titles)?;
        } else {
            let mut observed = file.clone();
            observed.id = id.clone();
            upsert_video(&tx, source, &observed, &mut titles)?;
        }
    }
    if outcome.added + outcome.updated + outcome.missing > 0 {
        sync_denormalized_links(&tx, source)?;
        migrate_missing_progress(&tx, source)?;
    }
    tx.execute(
        "UPDATE video_source SET indexed_at_ms=?2 WHERE id=?1",
        params![source.as_str(), now_ms() as i64],
    )?;
    check()?;
    tx.commit()?;
    Ok(outcome)
}

fn promote(tx: &Transaction<'_>, old: &VideoId, new: &VideoId) -> Result<()> {
    for sql in [
        "UPDATE video_item SET id=?2 WHERE id=?1",
        "UPDATE video_playback_state SET video_id=?2 WHERE video_id=?1",
        "UPDATE video_match SET video_id=?2 WHERE video_id=?1",
        "UPDATE video_watch_event SET video_id=?2 WHERE video_id=?1",
    ] {
        tx.execute(sql, params![old.as_str(), new.as_str()])?;
    }
    Ok(())
}
