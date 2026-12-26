#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TrackCoverage {
    Unknown,
    Shown(usize),
    Partial { loaded: usize, total: usize },
    Complete(usize),
}

impl TrackCoverage {
    pub(super) fn from_rows(loaded: usize, reported: Option<usize>) -> Self {
        match reported {
            Some(total) if loaded == total => Self::Complete(total),
            Some(total) if loaded < total => Self::Partial { loaded, total },
            _ if loaded > 0 => Self::Shown(loaded),
            _ => Self::Unknown,
        }
    }

    pub(super) fn caption(self) -> Option<String> {
        match self {
            Self::Unknown => None,
            Self::Complete(total) => Some(crate::ui::labels::track_count(total)),
            Self::Shown(loaded) => Some(crate::trf!("catalog.release-track-shown", loaded)),
            Self::Partial { loaded, total } => {
                Some(crate::trf!("catalog.release-track-progress", loaded, total))
            }
        }
    }

    pub(super) fn duration(
        self,
        milliseconds: Option<u32>,
        rows: impl Iterator<Item = Option<u32>>,
    ) -> Option<u64> {
        milliseconds
            .map(|ms| u64::from(ms) / 1000)
            .filter(|&seconds| seconds > 0)
            .or_else(|| {
                if !matches!(self, Self::Complete(n) if n > 0) {
                    return None;
                }
                rows.map(|s| s.filter(|&s| s > 0).map(u64::from)).sum()
            })
    }
}

pub(super) fn disc_ranges(
    lengths: &[usize],
    loaded: usize,
) -> Vec<(usize, std::ops::Range<usize>)> {
    if lengths.len() < 2
        || lengths
            .iter()
            .try_fold(0usize, |n, &len| n.checked_add(len))
            != Some(loaded)
    {
        return Vec::new();
    }
    let mut offset = 0;
    lengths
        .iter()
        .enumerate()
        .filter_map(|(disc, &len)| {
            let start = offset;
            offset += len;
            (len > 0).then_some((disc + 1, start..offset))
        })
        .collect()
}

pub(super) fn disc_starts(
    positions: impl Iterator<Item = Option<(u32, u32)>>,
) -> Vec<(usize, u32)> {
    let mut starts = Vec::new();
    let mut last = None;
    for (row, position) in positions.enumerate() {
        let Some((disc, track)) = position else {
            return Vec::new();
        };
        if disc == 0 || track == 0 || last.is_some_and(|p| p >= (disc, track)) {
            return Vec::new();
        }
        if last.is_none_or(|(previous, _)| previous != disc) {
            starts.push((row, disc));
        }
        last = Some((disc, track));
    }
    if starts.len() > 1 || starts.first().is_some_and(|&(_, disc)| disc > 1) {
        starts
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_facts_distinguish_loaded_rows_from_edition_totals() {
        let rows = [Some(71), Some(83)];
        for (total, expected, seconds) in [
            (None, TrackCoverage::Shown(2), None),
            (Some(1), TrackCoverage::Shown(2), None),
            (
                Some(4),
                TrackCoverage::Partial {
                    loaded: 2,
                    total: 4,
                },
                None,
            ),
            (Some(2), TrackCoverage::Complete(2), Some(154)),
        ] {
            let coverage = TrackCoverage::from_rows(rows.len(), total);
            assert_eq!(coverage, expected);
            assert_eq!(coverage.duration(None, rows.into_iter()), seconds);
            assert_eq!(
                coverage.duration(Some(482_999), rows.into_iter()),
                Some(482)
            );
        }
        assert_eq!(TrackCoverage::from_rows(0, None), TrackCoverage::Unknown);
        assert_eq!(
            TrackCoverage::from_rows(0, Some(0)),
            TrackCoverage::Complete(0)
        );
        assert_eq!(
            TrackCoverage::Complete(2).duration(None, [None, Some(83)].into_iter()),
            None
        );
    }

    #[test]
    fn disc_headings_only_follow_verified_order_and_keep_source_indices() {
        assert_eq!(disc_ranges(&[3, 0, 4], 7), [(1, 0..3), (3, 3..7)]);
        assert!(disc_ranges(&[3, 4], 6).is_empty());
        assert!(disc_ranges(&[usize::MAX, 1], 0).is_empty());
        let starts = |rows: &[_]| disc_starts(rows.iter().copied());
        assert_eq!(
            starts(&[Some((1, 1)), Some((1, 2)), Some((2, 1))]),
            [(0, 1), (2, 2)]
        );
        assert_eq!(starts(&[Some((3, 5)), Some((3, 8))]), [(0, 3)]);
        for rows in [
            [Some((1, 1)), None],
            [Some((1, 2)), Some((1, 1))],
            [Some((2, 1)), Some((1, 1))],
            [Some((1, 1)), Some((1, 1))],
            [Some((0, 1)), Some((2, 0))],
            [Some((1, 1)), Some((1, 2))],
        ] {
            assert!(starts(&rows).is_empty());
        }
    }
}
