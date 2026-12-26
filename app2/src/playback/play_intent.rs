use super::Playback;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(crate) struct PlayIntent {
    pub(crate) cancelled: Arc<AtomicBool>,
    generation: u64,
    queue: u64,
    source: u64,
}

impl Playback {
    pub(crate) fn begin_play_intent(&mut self) -> PlayIntent {
        self.cancel_play_intent();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.intent_cancel = Some(Arc::clone(&cancelled));
        PlayIntent {
            cancelled,
            generation: self.generation,
            queue: self.queue_revision(),
            source: self.source_revision,
        }
    }

    pub(super) fn cancel_play_intent(&mut self) {
        if let Some(cancelled) = self.intent_cancel.take() {
            cancelled.store(true, Ordering::Release);
        }
    }

    pub(crate) fn accepts_play_intent(&self, intent: &PlayIntent) -> bool {
        !self.video_holds_audio
            && self.shared_room.is_none()
            && self.generation == intent.generation
            && self.queue_revision() == intent.queue
            && self.source_revision == intent.source
            && self
                .intent_cancel
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &intent.cancelled))
    }

    pub(crate) fn consume_play_intent(&mut self, intent: &PlayIntent) -> bool {
        if !self.accepts_play_intent(intent) {
            return false;
        }
        self.cancel_play_intent();
        true
    }

    pub(crate) fn sound_confirmed(&self, generation: u64) -> bool {
        self.generation == generation && self.reported_generation == Some(generation)
    }
}

#[cfg(test)]
mod tests {
    use super::Playback;
    use crate::{playback::tests::entry, playlist::Media};

    #[test]
    fn late_import_never_replaces_newer_play_or_queue_edits() {
        let mut player = Playback::without_audio_worker();
        let track = entry(0, Some(Media::File("fixture.wav".into())));
        let first = player.begin_play_intent();
        let second = player.begin_play_intent();
        assert!(!player.consume_play_intent(&first));
        assert!(player.consume_play_intent(&second));
        assert!(!player.consume_play_intent(&second));
        let pending = player.begin_play_intent();
        player.play(vec![track.clone()], 0);
        assert!(!player.consume_play_intent(&pending));
        let pending = player.begin_play_intent();
        player.append(vec![track]);
        assert!(!player.consume_play_intent(&pending));
        for action in [
            Playback::toggle_pause,
            Playback::next,
            Playback::invalidate_preparation,
        ] {
            let pending = player.begin_play_intent();
            action(&mut player);
            assert!(!player.consume_play_intent(&pending));
        }
    }
}
