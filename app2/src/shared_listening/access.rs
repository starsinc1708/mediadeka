use std::collections::BTreeMap;

use super::{LibraryId, RoomError, Snapshot};

const INVITE_LIFETIME_MS: u64 = 5 * 60 * 1_000;
const MAX_PENDING_INVITES: usize = 16;

pub(crate) struct InviteDigest(pub(crate) [u8; 32]);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct InviteId(pub(crate) u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct MemberId(pub(crate) u64);

pub(crate) struct IssuedInvite {
    pub(crate) id: InviteId,
    pub(crate) expires_at_ms: u64,
}

pub(crate) struct Welcome {
    pub(crate) library: LibraryId,
    pub(crate) snapshot: Snapshot,
}

struct Invite {
    digest: InviteDigest,
    expires_at_ms: u64,
}

#[derive(Default)]
pub(super) struct Invites {
    pending: BTreeMap<InviteId, Invite>,
    last_id: u64,
}

impl Invites {
    pub(super) fn issue(
        &mut self,
        now_ms: u64,
        digest: InviteDigest,
    ) -> Result<IssuedInvite, RoomError> {
        self.pending
            .retain(|_, invite| now_ms < invite.expires_at_ms);
        if self.pending.len() >= MAX_PENDING_INVITES {
            return Err(RoomError::InviteLimit);
        }
        let expires_at_ms = now_ms
            .checked_add(INVITE_LIFETIME_MS)
            .ok_or(RoomError::CounterExhausted)?;
        self.last_id = self
            .last_id
            .checked_add(1)
            .ok_or(RoomError::CounterExhausted)?;
        let id = InviteId(self.last_id);
        self.pending.insert(
            id,
            Invite {
                digest,
                expires_at_ms,
            },
        );
        Ok(IssuedInvite { id, expires_at_ms })
    }

    pub(super) fn redeem(
        &mut self,
        id: InviteId,
        now_ms: u64,
        verify: impl FnOnce(&InviteDigest) -> bool,
    ) -> bool {
        let Some(invite) = self.pending.get(&id) else {
            return false;
        };
        if now_ms >= invite.expires_at_ms {
            self.pending.remove(&id);
            return false;
        }
        if !verify(&invite.digest) {
            return false;
        }
        self.pending.remove(&id);
        true
    }

    pub(super) fn revoke(&mut self, invite: InviteId) -> bool {
        self.pending.remove(&invite).is_some()
    }

    pub(super) fn pending(&self, id: InviteId, now_ms: u64) -> bool {
        self.pending
            .get(&id)
            .is_some_and(|invite| now_ms < invite.expires_at_ms)
    }

    pub(super) fn clear(&mut self) {
        self.pending.clear();
    }
}
