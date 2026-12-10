use std::{collections::HashSet, time::Duration};

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::integrations::{
    Service,
    personalization::{Listen, ListenKey, RemoteListen},
    scrobble::earned_listen,
};

use super::{super::unsigned_column, Result, Store, outbox};

impl Store {
    pub(crate) fn enqueue_listenbrainz_history(&self, revision: &str) -> Result<usize> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !outbox::transfer_allowed(&tx, revision)?
            || !Self::listening_preferences_in(&tx)?
                .consent(Service::ListenBrainz)
                .publish_history
        {
            return Ok(0);
        }
        let existing: Option<String> = tx
            .query_row(
                "SELECT payload FROM listenbrainz_remote_snapshot WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let remote: HashSet<_> = existing
            .as_deref()
            .map(serde_json::from_str::<Vec<RemoteListen>>)
            .transpose()?
            .unwrap_or_default()
            .into_iter()
            .map(|r| outbox::event_key(&r.artist, &r.title, r.listened_at))
            .collect();
        let history = Self::read_listening_history(&tx, 0)?;
        let cutoff: i64 = tx.query_row("SELECT unixepoch()-86400", [], |r| r.get(0))?;
        let mut added = 0;
        {
            let mut measure = tx.prepare(
                "SELECT p.play_id, SUM(d.listened_ms)
                 FROM listening_stats_play p JOIN visible_listening_stats_day d USING(play_id)
                 WHERE p.play_id >= ?1 AND p.play_id < ?2
                   AND p.title=?3 AND p.artist=?4 AND p.metadata_provider=?5 AND p.metadata_profile=?6
                 GROUP BY p.play_id LIMIT 2",
            )?;
            for entry in &history {
                if entry.started > cutoff {
                    continue;
                }
                if (-2..=2).any(|s| {
                    remote.contains(&outbox::event_key(
                        &entry.track.artist,
                        &entry.track.title,
                        entry.started.saturating_add(s),
                    ))
                }) {
                    continue;
                }
                let Some(seconds) = entry.track.duration else {
                    continue;
                };
                let duration = Duration::from_secs(u64::from(seconds));
                if history.iter().any(|other| {
                    other.id != entry.id
                        && other.started.abs_diff(entry.started) <= 4
                        && other.track.title == entry.track.title
                        && other.track.artist == entry.track.artist
                }) {
                    continue;
                }
                let first = format!(
                    "{:019}",
                    i128::from(entry.started.saturating_sub(2)) * 1_000_000_000
                );
                let last = format!(
                    "{:019}",
                    i128::from(entry.started.saturating_add(3)) * 1_000_000_000
                );
                let scope = super::super::listening_stats::listening_metadata_scope(
                    &entry.key,
                    &entry.track,
                );
                let (provider, profile) = scope.as_ref().map_or(("", ""), |(provider, profile)| {
                    (provider.as_str(), profile.as_ref())
                });
                let matches = measure
                    .query_map(
                        params![
                            first,
                            last,
                            entry.track.title,
                            entry.track.artist,
                            provider,
                            profile
                        ],
                        |row| Ok((row.get::<_, String>(0)?, unsigned_column::<u64>(row, 1)?)),
                    )?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                let [(play_id, millis)] = matches.as_slice() else {
                    continue;
                };
                let Some((timestamp, suffix)) = play_id.split_once('-') else {
                    continue;
                };
                if suffix.is_empty()
                    || timestamp.len() != 19
                    || timestamp.parse::<u64>().is_err()
                    || !earned_listen(duration, Duration::from_millis(*millis))
                {
                    continue;
                }
                let listen = Listen {
                    key: ListenKey {
                        generation: 0,
                        started_at: entry.started,
                    },
                    artist: entry.track.artist.trim().to_owned(),
                    title: entry.track.title.trim().to_owned(),
                    album: entry.track.album.clone(),
                    duration,
                    listened_at: entry.started,
                    recording_mbid: None,
                    music_service: None,
                };
                if !listen.artist.is_empty() && !listen.title.is_empty() {
                    added += usize::from(outbox::enqueue(&tx, &listen, true)?);
                }
            }
        }
        tx.commit()?;
        Ok(added)
    }
}
