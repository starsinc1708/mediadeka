use super::*;

pub(crate) struct Lease {
    id: i64,
    nonce: i64,
    pub(crate) kind: WatchKind,
    pub(crate) mbid: String,
}

const LEASE_MS: i64 = 120_000;

fn active(db: &Connection, lease: &Lease, now: i64) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM native_watch_target WHERE id=?1 AND nonce=?2 AND lease_until>?3)",params![lease.id,lease.nonce,now],|r|r.get(0))?)
}

fn upsert(
    db: &Connection,
    lease: &Lease,
    now: i64,
    rows: &[Observation],
    complete: bool,
) -> Result<()> {
    let mut add=db.prepare_cached("INSERT INTO native_watch_member (target_id,kind,mbid,title,release_date,seen_cycle,observed_ms,discovered)
        SELECT id,?2,?3,?4,?5,?6,?8,CASE WHEN length(?5) IN (4,7,10) AND (
          (baseline=1 AND ?5>=substr(date(created_ms/1000,'unixepoch'),1,length(?5))) OR
          ?5>substr(date(created_ms/1000,'unixepoch'),1,length(?5))) THEN 1 ELSE 0 END
        FROM native_watch_target WHERE id=?1
        ON CONFLICT(target_id,kind,mbid) DO UPDATE SET title=excluded.title,
        release_date=CASE WHEN ?7 THEN excluded.release_date ELSE coalesce(excluded.release_date,native_watch_member.release_date) END,seen_cycle=excluded.seen_cycle,observed_ms=excluded.observed_ms")?;
    for row in rows {
        if row.kind.link(&row.id).is_none() || row.kind == WatchKind::Artist {
            return Err(StoreError::InvalidData);
        }
        add.execute(params![
            lease.id,
            row.kind.tag(),
            row.id,
            row.title,
            row.date,
            lease.nonce,
            complete,
            now
        ])?;
    }
    Ok(())
}

impl Store {
    pub(crate) fn claim_native_watch(&self, now: i64) -> Result<Option<Lease>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row=tx.query_row("UPDATE native_watch_target SET nonce=nonce+1,lease_until=?2 WHERE id=(
          SELECT id FROM native_watch_target WHERE due_ms<=?1 AND lease_until<=?1 ORDER BY due_ms,id LIMIT 1)
          RETURNING id,nonce,kind,mbid",params![now,now.saturating_add(LEASE_MS)],|r|Ok((r.get(0)?,r.get(1)?,r.get::<_,String>(2)?,r.get(3)?))).optional()?;
        tx.commit()?;
        row.map(|(id, nonce, k, mbid)| {
            Ok(Lease {
                id,
                nonce,
                kind: WatchKind::parse(&k).ok_or(StoreError::InvalidData)?,
                mbid,
            })
        })
        .transpose()
    }

    pub(crate) fn cancel_native_watch(&self, lease: &Lease, now: i64) -> Result<()> {
        self.connect()?.execute("UPDATE native_watch_target SET lease_until=0,due_ms=?1 WHERE id=?2 AND nonce=?3 AND lease_until>?1",params![now,lease.id,lease.nonce])?;
        Ok(())
    }

    pub(crate) fn seed_cached_native_watch(
        &self,
        lease: &Lease,
        now: i64,
        rows: &[Observation],
    ) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if active(&tx, lease, now)? {
            let established: bool = tx.query_row(
                "SELECT baseline FROM native_watch_target WHERE id=?1",
                [lease.id],
                |r| r.get(0),
            )?;
            if !established {
                upsert(&tx, lease, now, rows, false)?
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn finish_native_watch(
        &self,
        lease: &Lease,
        now: i64,
        rows: &[Observation],
        cursor: Option<usize>,
        complete: bool,
    ) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !active(&tx, lease, now)? {
            return Ok(false);
        }
        upsert(&tx, lease, now, rows, complete)?;
        if complete {
            tx.execute(
                "DELETE FROM native_watch_member WHERE target_id=?1 AND seen_cycle<>?2",
                params![lease.id, lease.nonce],
            )?;
        }
        let delay = if complete {
            i64::from(settings(&tx)?.0) * 3_600_000
        } else if cursor.is_some() {
            1_100
        } else {
            300_000
        };
        let cursor = cursor
            .map(i64::try_from)
            .transpose()
            .map_err(|_| StoreError::InvalidData)?;
        tx.execute("UPDATE native_watch_target SET lease_until=0, failures=0, cursor=?1, due_ms=?2,baseline=max(baseline,?3) WHERE id=?4",params![cursor,now.saturating_add(delay),complete,lease.id])?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn retry_native_watch(
        &self,
        lease: &Lease,
        now: i64,
        retry_after: i64,
    ) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !active(&tx, lease, now)? {
            return Ok(false);
        }
        let failures = tx.query_row(
            "SELECT failures FROM native_watch_target WHERE id=?1",
            [lease.id],
            |r| r.get::<_, u32>(0),
        )?;
        let delay = (30_000_i64 << failures.min(10))
            .min(6 * 3_600_000)
            .max(retry_after);
        tx.execute("UPDATE native_watch_target SET lease_until=0,failures=min(failures+1,11),due_ms=?1 WHERE id=?2",params![now.saturating_add(delay),lease.id])?;
        tx.commit()?;
        Ok(true)
    }
}
