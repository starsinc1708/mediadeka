use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) enum Decision {
    Skip,
    Select(Track),
}

impl Decision {
    pub(super) fn selected(&self, candidates: &[Track]) -> Option<usize> {
        let Self::Select(saved) = self else {
            return None;
        };
        candidates.iter().position(|track| {
            track.id == saved.id
                && track.title == saved.title
                && track.artist == saved.artist
                && track.album == saved.album
                && track.duration_ms == saved.duration_ms
                && track.explicit == saved.explicit
                && track.isrc == saved.isrc
                && track.mbid == saved.mbid
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Choice {
    profiles: [String; 2],
    context: String,
    decision: Decision,
}

impl Plan {
    pub(crate) fn choice(&self, index: usize) -> Option<Choice> {
        let row = self.rows.get(index)?;
        let decision = if row.skipped {
            Decision::Skip
        } else {
            Decision::Select(row.choice()?.clone())
        };
        Some(Choice {
            profiles: self.profiles.clone(),
            context: row.context.clone(),
            decision,
        })
    }
}

pub(crate) fn save_choice(choice: Choice, expected: Expected<'_>) -> Result<()> {
    #[cfg(any(test, feature = "capture"))]
    if choice.profiles == [String::new(), String::new()] {
        return Ok(());
    }
    if choice.profiles[0] != expected.0 || choice.profiles[1] != expected.1 {
        return Err(crate::tr!("playlist-backend.account-changed").to_owned());
    }
    settings(expected)?
        .ok_or_else(|| crate::tr!("transfer.connect").to_owned())?
        .put("choice", &choice.context, &choice.decision)
        .map_err(message)
}

pub(super) fn search_key(from: usize, track: &TransferTrack) -> Result<String> {
    digest(&(
        from,
        &track.id,
        &track.title,
        &track.artists,
        &track.album,
        track.duration_ms,
        track.explicit,
        &track.isrc,
        &track.mbid,
    ))
}

pub(super) fn context(version: &str, playlist: Option<&str>, occurrence: usize) -> Result<String> {
    digest(&(version, playlist, occurrence))
}

fn digest(value: &impl Serialize) -> Result<String> {
    let payload = serde_json::to_vec(value).map_err(message)?;
    Ok(format!("{:x}", Sha256::digest(payload)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_contains_exact_recording_version_direction_playlist_and_occurrence() {
        let source = TransferTrack {
            id: Some("source".into()),
            title: "ARC Raiders".into(),
            duration_ms: Some(142_000),
            explicit: Some(false),
            ..Default::default()
        };
        let version = search_key(0, &source).unwrap();
        let base = context(&version, Some("playlist"), 0).unwrap();
        for (fingerprint, playlist, position) in [
            (search_key(1, &source).unwrap(), Some("playlist"), 0),
            (version.clone(), Some("other-list"), 0),
            (version.clone(), None, 0),
            (version.clone(), Some("playlist"), 1),
            (
                search_key(
                    0,
                    &TransferTrack {
                        title: "ARC Raiders (II)".into(),
                        ..source.clone()
                    },
                )
                .unwrap(),
                Some("playlist"),
                0,
            ),
        ] {
            assert_ne!(context(&fingerprint, playlist, position).unwrap(), base);
        }
        let large = (0..2050)
            .map(|ordinal| context(&version, Some("playlist"), ordinal).unwrap())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(large.len(), 2050);
    }

    #[test]
    fn selections_require_unchanged_target_version_and_ignore_artwork_refresh() {
        let source = TransferTrack {
            id: Some("target".into()),
            title: "ARC Raiders".into(),
            album: Some("Original Soundtrack".into()),
            duration_ms: Some(142_000),
            explicit: Some(false),
            isrc: Some("USAAA0000001".into()),
            ..Default::default()
        };
        let saved = Decision::Select(Track::from(&source));
        let artwork = Track::from(&TransferTrack {
            artwork: Some("refreshed".into()),
            ..source.clone()
        });
        assert_eq!(saved.selected(&[artwork]), Some(0));
        for changed in [
            TransferTrack {
                album: Some("Other release".into()),
                ..source.clone()
            },
            TransferTrack {
                duration_ms: Some(170_000),
                ..source.clone()
            },
            TransferTrack {
                isrc: Some("USAAA0000002".into()),
                ..source.clone()
            },
            TransferTrack {
                title: "ARC Raiders (II)".into(),
                ..source
            },
        ] {
            assert_eq!(saved.selected(&[Track::from(&changed)]), None);
        }
        assert_eq!(Decision::Skip.selected(&[]), None);
    }
}
