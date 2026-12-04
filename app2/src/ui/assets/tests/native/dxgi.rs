use std::{
    io,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

use serde::Serialize;
use windows::{
    Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND,
        DXGI_MEMORY_SEGMENT_GROUP, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
        DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3,
        IDXGIFactory1,
    },
    core::Interface,
};

pub(super) struct Adapter(IDXGIAdapter3);

#[derive(Clone, Copy, Default, Serialize)]
pub(super) struct Usage {
    local_bytes: u64,
    nonlocal_bytes: u64,
}

impl Usage {
    pub(super) fn max(self, other: Self) -> Self {
        Self {
            local_bytes: self.local_bytes.max(other.local_bytes),
            nonlocal_bytes: self.nonlocal_bytes.max(other.nonlocal_bytes),
        }
    }

    pub(super) fn decreased_from(self, peak: Self) -> bool {
        (self.local_bytes < peak.local_bytes && self.nonlocal_bytes <= peak.nonlocal_bytes)
            || (self.local_bytes <= peak.local_bytes && self.nonlocal_bytes < peak.nonlocal_bytes)
    }

    pub(super) fn within(self, baseline: Self) -> bool {
        const TOLERANCE: u64 = 4 * 1024 * 1024;
        self.local_bytes <= baseline.local_bytes + TOLERANCE
            && self.nonlocal_bytes <= baseline.nonlocal_bytes + TOLERANCE
    }
}

impl Adapter {
    pub(super) fn find(name: &str) -> gpui::Result<Self> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
        let mut matched = None;
        for index in 0.. {
            let adapter = match unsafe { factory.EnumAdapters1(index) } {
                Ok(adapter) => adapter,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(error) => return Err(error.into()),
            };
            let desc = unsafe { adapter.GetDesc1()? };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
                && String::from_utf16_lossy(&desc.Description).trim_end_matches('\0') == name
            {
                if matched.is_some() {
                    return Err(io::Error::other(format!(
                        "Multiple hardware adapters named {name}"
                    ))
                    .into());
                }
                matched = Some(Self(adapter.cast()?));
            }
        }
        matched.ok_or_else(|| io::Error::other(format!("DXGI adapter {name} not found")).into())
    }

    pub(super) fn query(&self) -> gpui::Result<Usage> {
        Ok(Usage {
            local_bytes: self.segment(DXGI_MEMORY_SEGMENT_GROUP_LOCAL)?,
            nonlocal_bytes: self.segment(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)?,
        })
    }

    fn segment(&self, group: DXGI_MEMORY_SEGMENT_GROUP) -> gpui::Result<u64> {
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe { self.0.QueryVideoMemoryInfo(0, group, &mut info)? };
        Ok(info.CurrentUsage)
    }

    pub(super) fn measure(&self, render: impl FnOnce() -> gpui::Result<()>) -> gpui::Result<Usage> {
        let before = self.query()?;
        let (finished, pending) = mpsc::channel::<()>();
        let peak = thread::scope(|scope| -> gpui::Result<Usage> {
            let sampler = scope.spawn(move || -> gpui::Result<Usage> {
                let mut peak = before;
                loop {
                    peak = peak.max(self.query()?);
                    if pending.recv_timeout(Duration::from_millis(5))
                        != Err(RecvTimeoutError::Timeout)
                    {
                        return Ok(peak);
                    }
                }
            });
            let finished = finished;
            let result = render();
            drop(finished);
            let peak = sampler.join().expect("DXGI sampler panicked")?;
            result?;
            Ok(peak)
        })?;
        Ok(peak.max(self.query()?))
    }
}
