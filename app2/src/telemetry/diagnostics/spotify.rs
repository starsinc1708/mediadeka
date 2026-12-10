use super::{Instant, Trace, endpoint};

#[derive(Clone, Copy)]
pub(crate) struct SpotifyPhases {
    generation: u64,
    correlation: u64,
    action: Option<u64>,
    priority: Option<&'static str>,
}

impl Trace {
    pub(crate) fn spotify_phases(&self) -> SpotifyPhases {
        SpotifyPhases {
            generation: self.generation,
            correlation: self.event.correlation_id,
            action: self.event.action_id,
            priority: self.event.priority,
        }
    }
}

pub(crate) struct SpotifyPhase(Option<Trace>);

impl SpotifyPhase {
    pub(crate) fn start(parent: Option<SpotifyPhases>, name: &'static str) -> Self {
        Self(parent.map(|parent| {
            let mut t = Trace::new(
                parent.generation,
                endpoint("spotify", "librespot", name, "redacted"),
                None,
                Instant::now(),
            );
            t.event.correlation_id = parent.correlation;
            t.event.action_id = parent.action;
            t.event.priority = parent.priority;
            t.event.reason = "catalog_session_lifecycle";
            t
        }))
    }

    pub(crate) fn finish(mut self, error: Option<&'static str>) {
        if let Some(mut t) = self.0.take() {
            t.event.error = error;
            t.record("spotify_session_phase");
        }
    }
}

impl Drop for SpotifyPhase {
    fn drop(&mut self) {
        if let Some(mut t) = self.0.take() {
            t.event.error = Some("interrupted");
            t.record("spotify_session_phase");
        }
    }
}
