use crate::music::recommendations::{
    Mode,
    daily::{DailyMix, Key, Space},
};

#[derive(Default)]
pub(super) struct Snapshots([Slot; 4]);

#[derive(Default)]
struct Slot {
    visible: Option<DailyMix>,
    deferred: Option<DailyMix>,
}

fn index(key: Key) -> usize {
    match (key.space, key.mode) {
        (Space::All, Mode::Familiar) => 0,
        (Space::All, Mode::Discoveries) => 1,
        (Space::Local, Mode::Familiar) => 2,
        (Space::Local, Mode::Discoveries) => 3,
    }
}

impl Snapshots {
    pub(super) fn visible(&self, key: Key, day: i64) -> Option<&DailyMix> {
        self.0[index(key)]
            .visible
            .as_ref()
            .filter(|mix| mix.day <= day)
    }

    pub(super) fn accept(&mut self, key: Key, mix: DailyMix, scrolling: bool) {
        let slot = &mut self.0[index(key)];
        if scrolling
            && slot
                .visible
                .as_ref()
                .is_some_and(|visible| visible.day <= mix.day)
        {
            slot.deferred = Some(mix);
        } else {
            slot.visible = Some(mix);
            slot.deferred = None;
        }
    }

    pub(super) fn publish(&mut self, key: Key, day: i64) -> bool {
        let slot = &mut self.0[index(key)];
        let Some(mix) = slot.deferred.take().filter(|mix| mix.day <= day) else {
            return false;
        };
        slot.visible = Some(mix);
        true
    }

    pub(super) fn remove_hidden_local_recording(&mut self, id: &str) {
        for slot in &mut self.0 {
            for snapshot in [&mut slot.visible, &mut slot.deferred] {
                if let Some(mix) = snapshot {
                    mix.tracks
                        .retain(|track| track.local_recommendation_id().as_deref() != Some(id));
                    if mix.tracks.is_empty() {
                        *snapshot = None;
                    }
                }
            }
        }
    }

    pub(super) fn clear(&mut self, key: Key) {
        self.0[index(key)] = Slot::default();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::music::recommendations::daily::Category;

    fn mix(day: i64, generated_at: u64) -> DailyMix {
        serde_json::from_value(json!({
            "version": 1,
            "slot": "local-familiar",
            "day": day,
            "generated_at": generated_at,
            "tracks": [],
        }))
        .unwrap()
    }

    #[test]
    fn hidden_recording_cannot_reappear_from_a_deferred_snapshot() {
        let local = Key {
            category: Category::Daily,
            space: Space::Local,
            mode: Mode::Familiar,
        };
        let all = Key {
            space: Space::All,
            ..local
        };
        let day = 42;
        let track = |id: &str| {
            use crate::{
                music::recommendations::daily::DailyTrack,
                playback::QueueEntry,
                playlist::{Media, PlaylistKey, PlaylistTrack},
            };

            DailyTrack {
                entry: QueueEntry {
                    playlist: PlaylistKey::Local(1),
                    playlist_revision: None,
                    index: 0,
                    track: PlaylistTrack {
                        id: id.into(),
                        title: id.into(),
                        artist: "Fixture".into(),
                        artists: Vec::new(),
                        artist_credits: Vec::new(),
                        album: None,
                        album_ref: None,
                        artwork: None,
                        added: None,
                        duration: None,
                        media: Some(Media::File(id.into())),
                    },
                    recommendations: Vec::new(),
                },
                reasons: Vec::new(),
                repeat_plays: None,
                last_played: None,
                favorite_artist: None,
            }
        };
        let mix_with = |generation, ids: &[&str]| {
            let mut snapshot = mix(day, generation);
            snapshot.tracks = ids.iter().map(|id| track(id)).collect();
            snapshot
        };
        let mut snapshots = Snapshots::default();
        for key in [local, all] {
            snapshots.accept(key, mix_with(1, &["first", "hidden", "last"]), false);
            snapshots.accept(key, mix_with(2, &["hidden", "last", "first"]), true);
        }
        snapshots.remove_hidden_local_recording("hidden");
        let summarize = |snapshots: &Snapshots, key| {
            let mix = snapshots.visible(key, day).unwrap();
            (
                mix.generated_at,
                mix.tracks
                    .iter()
                    .map(|row| row.entry.track.id.clone())
                    .collect::<Vec<_>>(),
            )
        };
        for key in [local, all] {
            assert_eq!(
                summarize(&snapshots, key),
                (1, vec!["first".to_owned(), "last".to_owned()])
            );
            assert!(snapshots.publish(key, day));
            assert_eq!(
                summarize(&snapshots, key),
                (2, vec!["last".to_owned(), "first".to_owned()])
            );
        }
    }

    #[test]
    fn revisiting_each_scope_and_mode_keeps_its_verified_snapshot_during_refresh() {
        let mut snapshots = Snapshots::default();
        let local = Key {
            category: Category::Daily,
            space: Space::Local,
            mode: Mode::Familiar,
        };
        let all = Key {
            space: Space::All,
            ..local
        };
        let discoveries = Key {
            mode: Mode::Discoveries,
            ..local
        };
        let all_discoveries = Key {
            space: Space::All,
            ..discoveries
        };
        let day = 42;
        let version =
            |snapshots: &Snapshots, key| snapshots.visible(key, day).map(|mix| mix.generated_at);

        snapshots.accept(local, mix(day, 1), false);
        assert!(snapshots.visible(all, day).is_none());
        snapshots.accept(all, mix(day, 2), false);
        assert_eq!(version(&snapshots, local), Some(1));
        snapshots.accept(discoveries, mix(day, 3), false);
        snapshots.accept(all_discoveries, mix(day, 4), false);
        snapshots.accept(local, mix(day, 5), true);

        assert_eq!(version(&snapshots, local), Some(1));
        assert_eq!(version(&snapshots, all), Some(2));
        assert_eq!(version(&snapshots, discoveries), Some(3));
        assert_eq!(version(&snapshots, all_discoveries), Some(4));
        assert!(!snapshots.publish(all, day));
        assert!(snapshots.publish(local, day));
        assert_eq!(version(&snapshots, local), Some(5));

        snapshots.clear(all);
        assert_eq!(version(&snapshots, all), None);
        assert_eq!(version(&snapshots, local), Some(5));
        snapshots.accept(local, mix(day + 1, 6), true);
        assert!(!snapshots.publish(local, day));
        assert_eq!(version(&snapshots, local), Some(5));
        assert!(snapshots.visible(local, day - 1).is_none());
    }

    #[test]
    fn empty_play_check_requires_a_new_accept_before_publishing_a_replacement() {
        let local = Key {
            category: Category::RecentlyAdded,
            space: Space::Local,
            mode: Mode::Familiar,
        };
        let all = Key {
            space: Space::All,
            ..local
        };
        let day = 42;
        let mut snapshots = Snapshots::default();
        snapshots.accept(local, mix(day - 1, 1), false);
        snapshots.accept(local, mix(day, 2), true);
        snapshots.accept(all, mix(day, 3), false);
        snapshots.accept(all, mix(day, 4), true);

        snapshots.clear(local);
        assert!(snapshots.visible(local, day).is_none());
        assert!(!snapshots.publish(local, day));
        assert!(snapshots.publish(all, day));
        assert_eq!(snapshots.visible(all, day).unwrap().generated_at, 4);

        snapshots.accept(local, mix(day, 2), true);
        assert_eq!(snapshots.visible(local, day).unwrap().generated_at, 2);
    }
}
