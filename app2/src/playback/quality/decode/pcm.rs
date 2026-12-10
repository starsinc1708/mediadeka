use std::{fs::File, sync::atomic::AtomicBool};

use super::{FRAME_BYTES, SAMPLE_RATE, check_cancelled, pcm_error};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Observation {
    pub(super) frames: u64,
}

impl Observation {
    pub(super) fn read(file: &File, cancelled: &AtomicBool) -> Result<Self, String> {
        check_cancelled(cancelled)?;
        let metadata = file.metadata().map_err(pcm_error)?;
        let bytes = metadata.len();
        if !metadata.is_file() || bytes == 0 || bytes % FRAME_BYTES as u64 != 0 {
            return Err("Декодированные отсчёты не подтверждают длительность записи.".into());
        }
        check_cancelled(cancelled)?;
        Ok(Self {
            frames: bytes / FRAME_BYTES as u64,
        })
    }

    pub(super) fn duration_seconds(self) -> f64 {
        self.frames as f64 / f64::from(SAMPLE_RATE)
    }
}
