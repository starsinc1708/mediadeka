use std::{num::NonZeroU32, path::PathBuf};

const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_SAMPLE_SECS: u16 = 30;

#[derive(Clone, Debug, Eq, PartialEq)]
struct LocalFile {
    canonical_path: PathBuf,
    bytes: u64,
    modified_ns: i128,
    sha256: [u8; 32],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct View<'a> {
    profile: &'a str,
    epoch: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Version<'a> {
    analyzer: &'a str,
    implementation: NonZeroU32,
    descriptors: NonZeroU32,
    window_policy: NonZeroU32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Coverage {
    WholeRecording { seconds: u16 },
    Excerpt { seconds: u16 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Measurement<T> {
    value: T,
    confidence: f32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scale {
    Major,
    Minor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Key {
    pitch_class: u8,
    scale: Scale,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Descriptors {
    bpm: Option<Measurement<f32>>,
    key: Option<Measurement<Key>>,
    loudness_lufs: Option<Measurement<f32>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    Decode,
    SourceChanged,
}

#[derive(Debug)]
enum StoredPhase {
    Queued,
    Running,
    Paused,
    Cancelled,
    Failed {
        reason: Failure,
        attempts: NonZeroU32,
    },
    Measured {
        coverage: Coverage,
        values: Descriptors,
    },
}

struct Sample<'a> {
    file: LocalFile,
    profile: &'a str,
    version: Version<'a>,
    phase: StoredPhase,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Unknown {
    NoEligibleFile,
    NoCurrentSample,
    Cancelled,
    NoValidMeasurement,
}

#[derive(Debug, PartialEq)]
enum Read<'a> {
    Unknown(Unknown),
    Queued,
    Running,
    Paused,
    Failed {
        reason: Failure,
        attempts: NonZeroU32,
    },
    Measured {
        version: Version<'a>,
        coverage: Coverage,
        values: Descriptors,
    },
}

fn evidence<T>(
    sample: Option<Measurement<T>>,
    valid: impl FnOnce(&T) -> bool,
) -> Option<Measurement<T>> {
    sample.filter(|m| (0.0..=1.0).contains(&m.confidence) && valid(&m.value))
}

fn project<'a>(
    active: View<'a>,
    started: View<'a>,
    local: Option<&LocalFile>,
    expected: Version<'a>,
    sample: Option<&Sample<'a>>,
) -> Option<Read<'a>> {
    if active != started {
        return None;
    }
    let Some(local) = local.filter(|file| {
        file.canonical_path.is_absolute() && (1..=MAX_FILE_BYTES).contains(&file.bytes)
    }) else {
        return Some(Read::Unknown(Unknown::NoEligibleFile));
    };
    let Some(row) = sample.filter(|row| {
        row.profile == active.profile && &row.file == local && row.version == expected
    }) else {
        return Some(Read::Unknown(Unknown::NoCurrentSample));
    };
    Some(match row.phase {
        StoredPhase::Queued => Read::Queued,
        StoredPhase::Running => Read::Running,
        StoredPhase::Paused => Read::Paused,
        StoredPhase::Cancelled => Read::Unknown(Unknown::Cancelled),
        StoredPhase::Failed { reason, attempts } => Read::Failed { reason, attempts },
        StoredPhase::Measured { coverage, values } => {
            let seconds = match coverage {
                Coverage::WholeRecording { seconds } | Coverage::Excerpt { seconds } => seconds,
            };
            if !(1..=MAX_SAMPLE_SECS).contains(&seconds) {
                return Some(Read::Unknown(Unknown::NoValidMeasurement));
            }
            let values = Descriptors {
                bpm: evidence(values.bpm, |bpm| bpm.is_finite() && *bpm > 0.0),
                key: evidence(values.key, |key| key.pitch_class < 12),
                loudness_lufs: evidence(values.loudness_lufs, |value| {
                    value.is_finite() && matches!(coverage, Coverage::WholeRecording { .. })
                }),
            };
            if values == Descriptors::default() {
                Read::Unknown(Unknown::NoValidMeasurement)
            } else {
                Read::Measured {
                    version: row.version,
                    coverage,
                    values,
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (View<'static>, LocalFile, Sample<'static>) {
        let local = LocalFile {
            canonical_path: std::env::temp_dir().join("TIM-56-synthetic.flac"),
            bytes: 42,
            modified_ns: 7,
            sha256: [22; 32],
        };
        let view = View {
            profile: "alpha",
            epoch: 5,
        };
        let sample = Sample {
            file: local.clone(),
            profile: view.profile,
            version: Version {
                analyzer: "test-vector",
                implementation: NonZeroU32::new(1).unwrap(),
                descriptors: NonZeroU32::new(1).unwrap(),
                window_policy: NonZeroU32::new(1).unwrap(),
            },
            phase: StoredPhase::Measured {
                coverage: Coverage::WholeRecording { seconds: 20 },
                values: Descriptors {
                    bpm: Some(Measurement {
                        value: 120.0,
                        confidence: 0.8,
                    }),
                    key: Some(Measurement {
                        value: Key {
                            pitch_class: 9,
                            scale: Scale::Minor,
                        },
                        confidence: 0.7,
                    }),
                    loudness_lufs: Some(Measurement {
                        value: -12.0,
                        confidence: 1.0,
                    }),
                },
            },
        };
        (view, local, sample)
    }

    #[test]
    fn ignores_previous_view_profile_file_digest_and_schema() {
        let (view, local, row) = fixture();
        let read =
            |active, started, file, version| project(active, started, file, version, Some(&row));
        assert!(matches!(
            read(view, view, Some(&local), row.version),
            Some(Read::Measured { .. })
        ));
        assert_eq!(
            read(View { epoch: 6, ..view }, view, Some(&local), row.version),
            None
        );
        let other_profile = View {
            profile: "beta",
            ..view
        };
        assert_eq!(read(other_profile, view, Some(&local), row.version), None);
        assert_eq!(
            read(other_profile, other_profile, Some(&local), row.version),
            Some(Read::Unknown(Unknown::NoCurrentSample))
        );
        let replacement = LocalFile {
            sha256: [27; 32],
            ..local.clone()
        };
        let changed_window = Version {
            window_policy: NonZeroU32::new(2).unwrap(),
            ..row.version
        };
        for (file, version) in [(&replacement, row.version), (&local, changed_window)] {
            assert_eq!(
                read(view, view, Some(file), version),
                Some(Read::Unknown(Unknown::NoCurrentSample))
            );
        }
        let oversized = LocalFile {
            bytes: MAX_FILE_BYTES + 1,
            ..local.clone()
        };
        for unsupported in [None, Some(&oversized)] {
            assert_eq!(
                read(view, view, unsupported, row.version),
                Some(Read::Unknown(Unknown::NoEligibleFile))
            );
        }
    }

    #[test]
    fn only_observed_fields_are_visible_and_excerpt_is_not_track_integrated_lufs() {
        let (view, local, mut row) = fixture();
        row.phase = StoredPhase::Measured {
            coverage: Coverage::Excerpt { seconds: 30 },
            values: Descriptors {
                bpm: Some(Measurement {
                    value: 123.0,
                    confidence: 0.75,
                }),
                key: Some(Measurement {
                    value: Key {
                        pitch_class: 12,
                        scale: Scale::Major,
                    },
                    confidence: 1.0,
                }),
                loudness_lufs: Some(Measurement {
                    value: -15.0,
                    confidence: 1.0,
                }),
            },
        };
        let Some(Read::Measured { values, .. }) =
            project(view, view, Some(&local), row.version, Some(&row))
        else {
            panic!("expected one real value")
        };
        assert_eq!(
            values,
            Descriptors {
                bpm: Some(Measurement {
                    value: 123.0,
                    confidence: 0.75
                }),
                ..Default::default()
            }
        );
        row.phase = StoredPhase::Measured {
            coverage: Coverage::WholeRecording { seconds: 2 },
            values: Descriptors {
                bpm: Some(Measurement {
                    value: f32::NAN,
                    confidence: 1.0,
                }),
                loudness_lufs: Some(Measurement {
                    value: 0.0,
                    confidence: f32::NAN,
                }),
                ..Default::default()
            },
        };
        assert_eq!(
            project(view, view, Some(&local), row.version, Some(&row)),
            Some(Read::Unknown(Unknown::NoValidMeasurement))
        );
    }

    #[test]
    fn read_states_report_observed_work_not_estimated_progress() {
        let (view, local, mut row) = fixture();
        let attempts = NonZeroU32::new(2).unwrap();
        for (phase, expected) in [
            (StoredPhase::Queued, Read::Queued),
            (StoredPhase::Running, Read::Running),
            (StoredPhase::Paused, Read::Paused),
            (StoredPhase::Cancelled, Read::Unknown(Unknown::Cancelled)),
            (
                StoredPhase::Failed {
                    reason: Failure::Decode,
                    attempts,
                },
                Read::Failed {
                    reason: Failure::Decode,
                    attempts,
                },
            ),
            (
                StoredPhase::Failed {
                    reason: Failure::SourceChanged,
                    attempts,
                },
                Read::Failed {
                    reason: Failure::SourceChanged,
                    attempts,
                },
            ),
        ] {
            row.phase = phase;
            assert_eq!(
                project(view, view, Some(&local), row.version, Some(&row)),
                Some(expected)
            );
        }
        assert_eq!(
            project(view, view, Some(&local), row.version, None),
            Some(Read::Unknown(Unknown::NoCurrentSample))
        );
    }
}
