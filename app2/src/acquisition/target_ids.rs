use crate::{music::identity::IdentityScheme, storage::native_metadata::NativeTrackMetadata};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) type Slot = (u32, u32);

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct TargetIds {
    #[serde(with = "pairs")]
    pub(crate) mbids: BTreeMap<(Option<Slot>, IdentityScheme), String>,
    #[serde(with = "pairs")]
    pub(crate) isrcs: BTreeMap<Option<Slot>, BTreeSet<String>>,
    pub(crate) position: Option<Slot>,
    pub(crate) album_slots: BTreeSet<Slot>,
}

mod pairs {
    use super::*;
    pub(super) fn serialize<K: Serialize, V: Serialize, S: serde::Serializer>(
        value: &BTreeMap<K, V>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(value.iter())
    }
    pub(super) fn deserialize<
        'de,
        K: Deserialize<'de> + Ord,
        V: Deserialize<'de>,
        D: serde::Deserializer<'de>,
    >(
        d: D,
    ) -> Result<BTreeMap<K, V>, D::Error> {
        let entries = Vec::<(K, V)>::deserialize(d)?;
        let count = entries.len();
        let values: BTreeMap<_, _> = entries.into_iter().collect();
        if count != values.len() {
            return Err(serde::de::Error::custom("Duplicate identity key"));
        }
        Ok(values)
    }
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect()
}

impl TargetIds {
    pub(crate) fn album_slot(&self, tags: &NativeTrackMetadata) -> Option<Slot> {
        if self.album_slots.is_empty() {
            return None;
        }
        let track = tags
            .track_number
            .or_else(|| (self.album_slots.len() == 1).then_some(1))?;
        Some((tags.disc_number.unwrap_or(1), track))
    }
    pub(crate) fn accepts_tags(
        &self,
        tags: &NativeTrackMetadata,
        year: Option<u16>,
        edition: Option<&str>,
    ) -> bool {
        use IdentityScheme::{RecordingMbid, ReleaseGroupMbid, ReleaseMbid, ReleaseTrackMbid};
        if let Some((disc, number)) = self.position
            && (tags.disc_number.is_some_and(|actual| actual != disc)
                || tags.track_number.is_some_and(|actual| actual != number))
        {
            return false;
        }
        let slot = self.album_slot(tags);
        if !self.album_slots.is_empty()
            && slot.is_none_or(|position| !self.album_slots.contains(&position))
        {
            return false;
        }
        if let (Some(expected), Some(actual)) = (self.isrcs.get(&slot), &tags.isrc)
            && !expected.contains(actual)
        {
            return false;
        }
        let mut release_confirmed = false;
        for (position, scheme, value) in [
            (None, ReleaseMbid, &tags.release_mbid),
            (None, ReleaseGroupMbid, &tags.release_group_mbid),
            (slot, RecordingMbid, &tags.recording_mbid),
            (slot, ReleaseTrackMbid, &tags.release_track_mbid),
        ] {
            if let (Some(expected), Some(actual)) = (self.mbids.get(&(position, scheme)), value) {
                if !expected.eq_ignore_ascii_case(actual) {
                    return false;
                }
                release_confirmed |= scheme == ReleaseMbid;
            }
        }

        let date = tags.release_date.as_ref().or(tags.recording_date.as_ref());
        !tags.identity_conflict
            && year
                .is_none_or(|year| date.and_then(|d| d.get(..4)) == Some(year.to_string().as_str()))
            && (release_confirmed
                || edition.is_none_or(|edition| {
                    let want = words(edition);
                    !want.is_empty()
                        && [tags.album.as_deref(), tags.title.as_deref()]
                            .into_iter()
                            .flatten()
                            .any(|tag| words(tag).windows(want.len()).any(|w| w == want.as_slice()))
                }))
    }
}
