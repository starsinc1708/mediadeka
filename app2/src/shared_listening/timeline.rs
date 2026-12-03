use super::EntryId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Timeline {
    Idle,
    Paused {
        entry: EntryId,
        position_ms: u64,
    },
    Playing {
        entry: EntryId,
        position_ms: u64,
        effective_at_ms: u64,
    },
}

impl Timeline {
    pub(crate) fn entry(self) -> Option<EntryId> {
        match self {
            Self::Idle => None,
            Self::Paused { entry, .. } | Self::Playing { entry, .. } => Some(entry),
        }
    }

    pub(crate) fn position_at(self, host_now_ms: u64) -> Option<u64> {
        match self {
            Self::Idle => None,
            Self::Paused { position_ms, .. } => Some(position_ms),
            Self::Playing {
                position_ms,
                effective_at_ms,
                ..
            } => Some(position_ms.saturating_add(host_now_ms.saturating_sub(effective_at_ms))),
        }
    }
}

pub(crate) struct ClockSample {
    round_trip_ms: u64,
    host_offset_ms: i128,
}

impl ClockSample {
    pub(crate) fn measure(
        local_sent_ms: u64,
        host_received_ms: u64,
        host_sent_ms: u64,
        local_received_ms: u64,
    ) -> Option<Self> {
        let local_elapsed = local_received_ms.checked_sub(local_sent_ms)?;
        let host_elapsed = host_sent_ms.checked_sub(host_received_ms)?;
        let round_trip_ms = local_elapsed.checked_sub(host_elapsed)?;
        let outbound = i128::from(host_received_ms) - i128::from(local_sent_ms);
        let inbound = i128::from(host_sent_ms) - i128::from(local_received_ms);
        Some(Self {
            round_trip_ms,
            host_offset_ms: (outbound + inbound) / 2,
        })
    }

    pub(crate) fn round_trip_ms(&self) -> u64 {
        self.round_trip_ms
    }

    pub(crate) fn host_tick(&self, local_tick_ms: u64) -> Option<u64> {
        u64::try_from(i128::from(local_tick_ms) + self.host_offset_ms).ok()
    }
}
