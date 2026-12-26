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
    #[serde(default, deserialize_with = "unique_slots")]
    pub(crate) album_slots: BTreeSet<Slot>,
}

fn unique_slots<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeSet<Slot>, D::Error> {
    let mut slots = BTreeSet::new();
    for slot in Vec::<Slot>::deserialize(d)? {
        if !slots.insert(slot) {
            return Err(serde::de::Error::custom("Duplicate album position"));
        }
    }
    Ok(slots)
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
        self.check_tags(tags, year, edition, false)
    }

    pub(crate) fn valid_download_target(&self) -> bool {
        use IdentityScheme::{RecordingMbid, ReleaseGroupMbid, ReleaseMbid, ReleaseTrackMbid};
        let valid_slot = |slot: &Option<Slot>| match slot {
            None => self.album_slots.is_empty(),
            Some(slot) => self.album_slots.contains(slot),
        };
        self.mbids.iter().all(|((slot, scheme), id)| {
            !id.is_empty()
                && match scheme {
                    ReleaseMbid | ReleaseGroupMbid => slot.is_none(),
                    RecordingMbid | ReleaseTrackMbid => valid_slot(slot),
                    _ => false,
                }
        }) && self
            .isrcs
            .iter()
            .all(|(slot, ids)| valid_slot(slot) && !ids.is_empty())
    }

    pub(crate) fn accepts_download(
        &self,
        tags: &NativeTrackMetadata,
        year: Option<u16>,
        edition: Option<&str>,
    ) -> bool {
        if self.position.is_some() || !self.album_slots.is_empty() {
            let multi_disc = self
                .position
                .or_else(|| self.album_slots.last().copied())
                .is_some_and(|(disc, _)| disc > 1);
            if tags.track_number.is_none_or(|n| n == 0)
                || tags.disc_number.map_or(multi_disc, |disc| disc == 0)
            {
                return false;
            }
        }
        self.check_tags(tags, year, edition, true)
    }

    fn check_tags(
        &self,
        tags: &NativeTrackMetadata,
        year: Option<u16>,
        edition: Option<&str>,
        strict: bool,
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
        if let Some(expected) = self.isrcs.get(&slot)
            && tags
                .isrc
                .as_ref()
                .map_or(strict, |actual| !expected.contains(actual))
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
            if let Some(expected) = self.mbids.get(&(position, scheme)) {
                let Some(actual) = value else {
                    if strict {
                        return false;
                    }
                    continue;
                };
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
                        && [
                            tags.album.as_deref(),
                            tags.title.as_deref().filter(|_| !strict),
                        ]
                        .into_iter()
                        .flatten()
                        .any(|tag| words(tag).windows(want.len()).any(|w| w == want.as_slice()))
                }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use IdentityScheme::{RecordingMbid, ReleaseGroupMbid, ReleaseMbid, ReleaseTrackMbid};

    #[test]
    fn download_requires_each_bound_id_but_local_search_allows_missing_tags() {
        let mut ids = TargetIds::default();
        let tags = NativeTrackMetadata::default();
        for scheme in [
            RecordingMbid,
            ReleaseGroupMbid,
            ReleaseMbid,
            ReleaseTrackMbid,
        ] {
            ids.mbids.insert((None, scheme), "abc".into());
            assert!(ids.accepts_tags(&tags, None, None));
            assert!(!ids.accepts_download(&tags, None, None));
            ids.mbids.clear();
        }
        ids.isrcs
            .insert(None, ["USABC2600001".into(), "USABC2600002".into()].into());
        assert!(ids.accepts_tags(&tags, None, None));
        assert!(!ids.accepts_download(&tags, None, None));
        let tags = NativeTrackMetadata {
            isrc: Some("USABC2600002".into()),
            ..tags
        };
        assert!(ids.accepts_download(&tags, None, None));
    }

    #[test]
    fn track_title_cannot_confirm_download_edition() {
        let ids = TargetIds::default();
        let mut tags = NativeTrackMetadata {
            title: Some("Live".into()),
            album: Some("Orbit".into()),
            ..Default::default()
        };
        assert!(ids.accepts_tags(&tags, None, Some("Live")));
        assert!(!ids.accepts_download(&tags, None, Some("Live")));
        tags.album = Some("Orbit (Live)".into());
        assert!(ids.accepts_download(&tags, None, Some("Live")));
    }

    #[test]
    fn album_requires_scoped_ids_and_unambiguous_positions() {
        let mut ids = TargetIds {
            album_slots: [(1, 1), (2, 1)].into(),
            ..Default::default()
        };
        ids.mbids
            .insert((Some((1, 1)), RecordingMbid), "abc".into());
        let mut tags = NativeTrackMetadata {
            track_number: Some(1),
            recording_mbid: Some("ABC".into()),
            ..Default::default()
        };
        assert!(!ids.accepts_download(&tags, None, None));
        tags.disc_number = Some(1);
        assert!(ids.accepts_download(&tags, None, None));
        tags.recording_mbid = None;
        assert!(!ids.accepts_download(&tags, None, None));
        assert!(ids.valid_download_target());
        ids.mbids
            .insert((Some((3, 1)), RecordingMbid), "def".into());
        assert!(!ids.valid_download_target());
    }

    #[test]
    fn legacy_ids_decode_but_duplicate_album_positions_fail() {
        let legacy = r#"{"mbids":[],"isrcs":[],"position":null}"#;
        assert_eq!(
            serde_json::from_str::<TargetIds>(legacy).unwrap(),
            TargetIds::default()
        );
        let duplicate = r#"{"mbids":[],"isrcs":[],"position":null,"album_slots":[[1,1],[1,1]]}"#;
        assert!(serde_json::from_str::<TargetIds>(duplicate).is_err());
    }
}
