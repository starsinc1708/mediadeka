use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use crate::integrations::{
    Preferences, Service,
    personalization::{Error, Listen, OUTBOX_CAPACITY, backoff},
    submission::durable::Claim,
};

use super::super::{Result, Store, StoreError, unsigned_column};

pub(super) fn installed(connection: &Connection) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='listenbrainz_dispatch' AND type='table')",
        [], |row| row.get(0),
    )?)
}

pub(super) fn purge_disallowed(connection: &Connection, preferences: &Preferences) -> Result<()> {
    if installed(connection)? {
        let consent = preferences.consent(Service::ListenBrainz);
        if !consent.remote_reads {
            connection.execute("DELETE FROM listenbrainz_remote_snapshot", [])?;
        }
        connection.execute(
            "DELETE FROM listening_outbox WHERE service='listenbrainz' AND
             ((historical=0 AND NOT ?1) OR (historical=1 AND NOT ?2))",
            params![consent.scrobble, consent.publish_history],
        )?;
    }
    Ok(())
}

pub(super) fn rebind(
    connection: &Connection,
    revision: Option<&str>,
    payload: Option<&[u8]>,
) -> Result<()> {
    if unsettled_preferences(connection)? {
        return Err(StoreError::LocalChangeRejected);
    }
    let owner = match (revision, payload) {
        (Some(reference), Some(bytes)) => {
            let value: serde_json::Value = serde_json::from_slice(bytes)?;
            Some(owner_key(
                value.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                reference,
            ))
        }
        _ => None,
    };
    let previous: Option<String> = connection
        .query_row(
            "SELECT owner FROM listenbrainz_dispatch WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if owner.is_none()
        || previous
            .as_ref()
            .is_some_and(|prior| Some(prior) != owner.as_ref())
    {
        connection.execute(
            "DELETE FROM listening_outbox WHERE service='listenbrainz'",
            [],
        )?;
        connection.execute("DELETE FROM listenbrainz_receipt", [])?;
        connection.execute("DELETE FROM listenbrainz_remote_snapshot", [])?;
        connection.execute("DELETE FROM listenbrainz_dispatch", [])?;
        let mut prefs = Store::listening_preferences_in(connection)?;
        prefs.listenbrainz_enabled = false;
        prefs.listenbrainz = Default::default();
        Store::set_listening_preferences_in(connection, &prefs)?;
    }
    if let (Some(owner), Some(reference)) = (owner, revision) {
        connection.execute(
            "INSERT INTO listenbrainz_dispatch(singleton,owner,credential_ref) VALUES(1,?1,?2)
             ON CONFLICT(singleton) DO UPDATE SET owner=excluded.owner,credential_ref=excluded.credential_ref,
                blocked=0", params![owner, reference],
        )?;
        connection.execute(
            "UPDATE listening_outbox SET state='pending',lease=0
            WHERE service='listenbrainz' AND state='blocked'",
            [],
        )?;
    }
    Ok(())
}

fn owner_key(name: &str, reference: &str) -> String {
    let normalized = name.trim().to_ascii_lowercase();
    let identity = if normalized.is_empty() {
        reference
    } else {
        &normalized
    };
    format!("{:x}", Sha256::digest(identity.as_bytes()))
}

pub(super) fn matches(connection: &Connection, revision: &str) -> Result<bool> {
    Ok(connection.query_row("SELECT EXISTS(SELECT 1 FROM listenbrainz_dispatch d
        JOIN listening_connection c ON c.service='listenbrainz' AND c.credential_ref=d.credential_ref
        WHERE d.credential_ref=?1)", [revision], |row| row.get(0))?)
}

pub(super) fn unsettled_preferences(connection: &Connection) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM local_change WHERE CASE WHEN json_valid(payload)
        THEN json_extract(payload,'$.change')='listening-preferences' ELSE 1 END)",
        [],
        |r| r.get(0),
    )?)
}

pub(super) fn transfer_allowed(connection: &Connection, revision: &str) -> Result<bool> {
    Ok(matches(connection, revision)? && !unsettled_preferences(connection)?)
}

pub(super) fn event_key(artist: &str, title: &str, at: i64) -> String {
    let artist = artist.trim().to_lowercase();
    let title = title.trim().to_lowercase();
    let mut hash = Sha256::new();
    for field in [artist.as_bytes(), title.as_bytes()] {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field);
    }
    hash.update(at.to_le_bytes());
    format!("{:x}", hash.finalize())
}

pub(super) fn enqueue(connection: &Connection, listen: &Listen, historical: bool) -> Result<bool> {
    if listen.artist.trim().is_empty() || listen.title.trim().is_empty() || listen.listened_at <= 0
    {
        return Err(StoreError::InvalidData);
    }
    let payload = serde_json::to_string(&crate::integrations::listenbrainz::listen_json(
        listen, true,
    ))?;
    if payload.len() > 10_240 {
        return Err(StoreError::InvalidData);
    }
    let key = event_key(&listen.artist, &listen.title, listen.listened_at);
    let radius = if historical { 2 } else { 0 };
    for delta in -radius..=radius {
        let candidate = event_key(
            &listen.artist,
            &listen.title,
            listen.listened_at.saturating_add(delta),
        );
        let known: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM listenbrainz_receipt WHERE dedupe_key=?1
             UNION ALL SELECT 1 FROM listening_outbox WHERE service='listenbrainz'
             AND kind='scrobble' AND dedupe_key=?1)",
            [&candidate],
            |row| row.get(0),
        )?;
        if known {
            return Ok(false);
        }
    }
    let count: usize =
        connection.query_row("SELECT COUNT(*) FROM listening_outbox", [], |row| {
            unsigned_column(row, 0)
        })?;
    if count >= OUTBOX_CAPACITY {
        return Err(StoreError::PlaylistInput(
            crate::tr!("account.listenbrainz-outbox-full").into(),
        ));
    }
    connection.execute(
        "INSERT INTO listening_outbox
        (service,kind,dedupe_key,payload,historical,state,created_at)
        SELECT 'listenbrainz','scrobble',?1,?2,?3,
        CASE WHEN blocked THEN 'blocked' ELSE 'pending' END,unixepoch()
        FROM listenbrainz_dispatch WHERE singleton=1",
        params![key, payload, historical],
    )?;
    Ok(true)
}

impl Store {
    pub(crate) fn prepare_listenbrainz_outbox(&self, revision: &str, name: &str) -> Result<bool> {
        let mut db = self.connect()?;
        if !installed(&db)? {
            return Ok(false);
        }
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO listenbrainz_dispatch(singleton,owner,credential_ref)
            SELECT 1,?1,credential_ref FROM listening_connection WHERE service='listenbrainz'
            AND credential_ref=?2",
            params![owner_key(name, revision), revision],
        )?;
        let ready = matches(&tx, revision)?;
        tx.commit()?;
        if ready {
            Ok(true)
        } else {
            Err(StoreError::LocalChangeRejected)
        }
    }

    pub(crate) fn listenbrainz_now_playing_allowed(&self, revision: &str) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        if !transfer_allowed(&tx, revision)?
            || !Self::listening_preferences_in(&tx)?
                .consent(Service::ListenBrainz)
                .now_playing
        {
            return Ok(false);
        }
        Ok(tx.query_row("SELECT NOT blocked AND next_at<=unixepoch() FROM listenbrainz_dispatch WHERE singleton=1",
            [], |r| r.get(0))?)
    }

    pub(crate) fn listenbrainz_transient_failure(
        &self,
        revision: &str,
        failure: &Error,
    ) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !matches(&tx, revision)? {
            return Ok(());
        }
        match failure {
            Error::Revoked | Error::NotConnected => {
                tx.execute("UPDATE listenbrainz_dispatch SET blocked=1", [])?;
                tx.execute("UPDATE listening_outbox SET state='blocked',lease=0 WHERE service='listenbrainz'", [])?;
            }
            Error::RateLimited { retry_at } => {
                tx.execute("UPDATE listenbrainz_dispatch SET next_at=MAX(next_at,COALESCE(?1,unixepoch()+30))", [retry_at])?;
            }
            _ => {}
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn enqueue_listenbrainz(&self, revision: &str, listen: &Listen) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !transfer_allowed(&tx, revision)?
            || !Store::listening_preferences_in(&tx)?
                .consent(Service::ListenBrainz)
                .scrobble
        {
            return Err(StoreError::LocalChangeRejected);
        }
        enqueue(&tx, listen, false)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn claim_listenbrainz(&self, revision: &str, now: i64) -> Result<Option<Claim>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !transfer_allowed(&tx, revision)? {
            return Ok(None);
        }
        let consent = Store::listening_preferences_in(&tx)?.consent(Service::ListenBrainz);
        let claim = tx.query_row("SELECT q.id,q.payload,q.attempts,q.historical FROM listening_outbox q
            JOIN listenbrainz_dispatch d ON d.singleton=1
            WHERE q.service='listenbrainz' AND q.kind='scrobble' AND q.state='pending'
            AND q.next_at<=?1 AND q.lease<=?1 AND NOT d.blocked AND d.next_at<=?1
            AND NOT EXISTS(SELECT 1 FROM listening_outbox busy WHERE busy.service=q.service AND busy.lease>?1)
            AND ((q.historical=0 AND ?2) OR (q.historical=1 AND ?3))
            ORDER BY q.next_at,q.id LIMIT 1", params![now, consent.scrobble, consent.publish_history],
            |r| Ok(Claim { id: r.get(0)?, payload: r.get(1)?, attempts: r.get(2)?, historical: r.get(3)?, lease: now.saturating_add(180) })
        ).optional()?;
        if let Some(claim) = &claim {
            tx.execute(
                "UPDATE listening_outbox SET lease=?1 WHERE id=?2",
                params![claim.lease, claim.id],
            )?;
        }
        tx.commit()?;
        Ok(claim)
    }

    pub(crate) fn may_send_listenbrainz_claim(
        &self,
        revision: &str,
        claim: &Claim,
        now: i64,
    ) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        if !transfer_allowed(&tx, revision)? {
            return Ok(false);
        }
        let consent = Store::listening_preferences_in(&tx)?.consent(Service::ListenBrainz);
        if !(if claim.historical {
            consent.publish_history
        } else {
            consent.scrobble
        }) {
            return Ok(false);
        }
        Ok(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM listening_outbox q
             JOIN listenbrainz_dispatch d ON d.singleton=1
             WHERE q.id=?1 AND q.lease=?2 AND q.lease>?3 AND q.historical=?4
               AND q.service='listenbrainz' AND q.kind='scrobble' AND q.state='pending'
               AND q.next_at<=?3 AND NOT d.blocked AND d.next_at<=?3)",
            params![claim.id, claim.lease, now, claim.historical],
            |r| r.get(0),
        )?)
    }

    pub(crate) fn finish_listenbrainz(
        &self,
        revision: &str,
        claim: &Claim,
        now: i64,
        result: &std::result::Result<(), Error>,
    ) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !matches(&tx, revision)? {
            return Ok(());
        }
        let key: Option<String> = tx
            .query_row(
                "SELECT dedupe_key FROM listening_outbox
                 WHERE id=?1 AND lease=?2 AND service='listenbrainz' AND kind='scrobble'",
                params![claim.id, claim.lease],
                |r| r.get(0),
            )
            .optional()?;
        let Some(key) = key else {
            return Ok(());
        };
        match result {
            Ok(()) => {
                tx.execute("INSERT OR REPLACE INTO listenbrainz_receipt(dedupe_key,recorded_at) VALUES(?1,?2)", params![key, now])?;
                tx.execute("DELETE FROM listenbrainz_receipt WHERE rowid IN (SELECT rowid FROM listenbrainz_receipt
                    ORDER BY recorded_at DESC,rowid DESC LIMIT -1 OFFSET ?1)", [OUTBOX_CAPACITY as i64])?;
                tx.execute("DELETE FROM listening_outbox WHERE id=?1", [claim.id])?;
            }
            Err(Error::Revoked | Error::NotConnected) => {
                tx.execute("UPDATE listenbrainz_dispatch SET blocked=1", [])?;
                tx.execute("UPDATE listening_outbox SET state='blocked',lease=0 WHERE service='listenbrainz'", [])?;
            }
            Err(Error::Rejected | Error::Status(400..=407 | 409..=428 | 430..=499)) => {
                tx.execute("DELETE FROM listening_outbox WHERE id=?1", [claim.id])?;
            }
            Err(Error::Cancelled) => {
                tx.execute(
                    "UPDATE listening_outbox SET lease=0 WHERE id=?1",
                    [claim.id],
                )?;
            }
            Err(error) => {
                let attempts = claim.attempts.saturating_add(1);
                let wait = backoff(attempts);
                let jitter = claim
                    .id
                    .wrapping_mul(31)
                    .wrapping_add(i64::from(attempts))
                    .rem_euclid(1 + wait / 8);
                let mut next = now.saturating_add(wait + jitter);
                if let Error::RateLimited { retry_at: Some(at) } = error {
                    next = (*at).max(now.saturating_add(1));
                }
                tx.execute(
                    "UPDATE listening_outbox SET lease=0,attempts=?1,next_at=?2 WHERE id=?3",
                    params![attempts, next, claim.id],
                )?;
                tx.execute(
                    "UPDATE listenbrainz_dispatch SET next_at=MAX(next_at,?1)",
                    [next],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{integrations::personalization::OUTBOX_MIGRATION, storage::LocalChange};

    #[test]
    fn dormant_outbox_reuses_one_frozen_listen_after_network_loss_and_reopen() {
        use crate::integrations::personalization::ListenKey;
        use std::time::Duration;

        const NOW: i64 = 1_800_000_000;
        const BINDING: &str = "fixture-binding";
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let db = store.connect().unwrap();
        assert!(!installed(&db).unwrap());
        db.execute_batch(OUTBOX_MIGRATION).unwrap();
        db.execute(
            "INSERT INTO listening_connection VALUES('listenbrainz',?1)",
            [BINDING],
        )
        .unwrap();
        db.execute(
            "INSERT INTO listenbrainz_dispatch(singleton,owner,credential_ref)
             VALUES(1,'fixture-owner',?1)",
            [BINDING],
        )
        .unwrap();
        let listen = Listen {
            key: ListenKey {
                generation: 1,
                started_at: NOW,
            },
            artist: "Fixture artist".into(),
            title: "Fixture recording".into(),
            album: None,
            duration: Duration::from_secs(40),
            listened_at: NOW,
            recording_mbid: None,
            music_service: None,
        };
        assert!(store.enqueue_listenbrainz(BINDING, &listen).is_err());
        let mut preferences = Preferences::default();
        preferences.listenbrainz.disclosure = 1;
        preferences.listenbrainz.scrobble = true;
        Store::set_listening_preferences_in(&db, &preferences).unwrap();
        store.enqueue_listenbrainz(BINDING, &listen).unwrap();
        store.enqueue_listenbrainz(BINDING, &listen).unwrap();
        let sent = store.claim_listenbrainz(BINDING, NOW).unwrap().unwrap();
        store
            .finish_listenbrainz(BINDING, &sent, NOW, &Err(Error::Network))
            .unwrap();
        drop(db);
        drop(store);

        let reopened = Store::open(directory.path()).unwrap();
        assert!(reopened.claim_listenbrainz(BINDING, NOW).unwrap().is_none());
        let retry = reopened
            .claim_listenbrainz(BINDING, NOW + 600)
            .unwrap()
            .unwrap();
        assert_eq!(retry.id, sent.id);
        assert_eq!(retry.payload, sent.payload);
        assert_eq!(retry.attempts, sent.attempts + 1);
        assert!(
            reopened
                .claim_listenbrainz(BINDING, NOW + 600)
                .unwrap()
                .is_none()
        );
        reopened
            .finish_listenbrainz(BINDING, &retry, NOW + 600, &Ok(()))
            .unwrap();
        reopened.enqueue_listenbrainz(BINDING, &listen).unwrap();
        assert!(
            reopened
                .claim_listenbrainz(BINDING, NOW + 601)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn pre_send_rechecks_authority_and_exact_lease_without_transferring_data() {
        const NOW: i64 = 1_800_000_000;
        const FIRST: &str = "fixture-first";
        const SECOND: &str = "fixture-second";
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let db = store.connect().unwrap();
        db.execute_batch(OUTBOX_MIGRATION).unwrap();
        db.execute(
            "INSERT INTO listening_connection VALUES('listenbrainz',?1)",
            [FIRST],
        )
        .unwrap();
        db.execute(
            "INSERT INTO listenbrainz_dispatch(singleton,owner,credential_ref)
             VALUES(1,'fixture-owner',?1)",
            [FIRST],
        )
        .unwrap();
        db.execute(
            "INSERT INTO listening_outbox(service,kind,dedupe_key,payload,historical,state,created_at)
             VALUES('listenbrainz','scrobble','fixture-key','{}',1,'pending',1)",
            [],
        )
        .unwrap();
        let mut preferences = Preferences::default();
        preferences
            .consent_slot(Service::ListenBrainz)
            .publish_history = true;
        Store::set_listening_preferences_in(&db, &preferences).unwrap();

        let first = store.claim_listenbrainz(FIRST, NOW).unwrap().unwrap();
        let allowed = |binding, claim, at| {
            store
                .may_send_listenbrainz_claim(binding, claim, at)
                .unwrap()
        };
        assert!(allowed(FIRST, &first, NOW));
        assert!(!allowed(FIRST, &first, first.lease));
        assert!(store.claim_listenbrainz(FIRST, NOW + 1).unwrap().is_none());

        let mut withdrawal = preferences.clone();
        withdrawal
            .consent_slot(Service::ListenBrainz)
            .publish_history = false;
        db.execute(
            "INSERT INTO local_change(payload) VALUES(?1)",
            [
                serde_json::to_string(&LocalChange::ListeningPreferences(withdrawal.clone()))
                    .unwrap(),
            ],
        )
        .unwrap();
        assert!(!allowed(FIRST, &first, NOW + 1));
        store
            .finish_listenbrainz(FIRST, &first, NOW + 1, &Err(Error::Cancelled))
            .unwrap();
        assert!(store.claim_listenbrainz(FIRST, NOW + 2).unwrap().is_none());
        db.execute("DELETE FROM local_change", []).unwrap();

        let retry = store.claim_listenbrainz(FIRST, NOW + 3).unwrap().unwrap();
        assert!(!allowed(FIRST, &first, NOW + 3));
        assert!(allowed(FIRST, &retry, NOW + 3));
        store
            .listenbrainz_transient_failure(
                FIRST,
                &Error::RateLimited {
                    retry_at: Some(NOW + 60),
                },
            )
            .unwrap();
        assert!(!allowed(FIRST, &retry, NOW + 4));

        db.execute(
            "UPDATE listening_connection SET credential_ref=?1 WHERE service='listenbrainz'",
            [SECOND],
        )
        .unwrap();
        assert!(!allowed(FIRST, &retry, NOW + 60));
        Store::set_listening_preferences_in(&db, &withdrawal).unwrap();
        let count = db
            .query_row("SELECT COUNT(*) FROM listening_outbox", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap();
        assert_eq!(count, 0);
    }
}
