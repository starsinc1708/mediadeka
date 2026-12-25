use gpui::{Div, Stateful, div, prelude::*};

use crate::providers::ProviderId;

use super::super::release_layout::TrackCoverage;
use super::{Detail, detail_style};

pub(super) struct ReleaseFacts {
    pub(super) provider: ProviderId,
    date: Option<String>,
    tracks: TrackCoverage,
    seconds: Option<u64>,
}

impl ReleaseFacts {
    pub(super) fn from_detail(detail: &Detail) -> Self {
        let data = detail.data.as_ref();
        let page = data.map(|data| data.page.as_ref());
        let provider = data.map_or(detail.target.object.provider, |data| {
            data.page.reference.provider
        });
        let details = page.and_then(|page| page.release_details.as_ref());
        let date = details
            .and_then(|details| details.date.as_deref())
            .filter(|date| !date.trim().is_empty())
            .map(crate::ui::labels::readable_date)
            .or_else(|| {
                page.and_then(|page| page.year)
                    .or_else(|| detail.release_year())
                    .map(|year| year.to_string())
            });
        let tracks = TrackCoverage::from_rows(
            page.map_or(0, |page| page.tracks.len()),
            details.and_then(|details| details.track_count),
        );
        let seconds = page.and_then(|page| {
            tracks.duration(
                page.duration,
                page.tracks.iter().map(|track| track.duration),
            )
        });
        Self {
            provider,
            date,
            tracks,
            seconds,
        }
    }

    pub(super) fn source(&self) -> Stateful<Div> {
        detail_style::source_mark("music-release-source", self.provider)
    }

    pub(super) fn metadata(&self, ink: detail_style::Ink, compact: bool) -> Option<Div> {
        let count = match self.tracks {
            TrackCoverage::Unknown => None,
            TrackCoverage::Complete(total) => Some(crate::ui::labels::track_count(total)),
            TrackCoverage::Shown(loaded) => {
                Some(crate::trf!("catalog.release-track-shown", loaded))
            }
            TrackCoverage::Partial { loaded, total } => {
                Some(crate::trf!("catalog.release-track-progress", loaded, total))
            }
        };
        let caption = self
            .date
            .clone()
            .into_iter()
            .chain(count)
            .chain(self.seconds.map(detail_style::catalog_duration_label))
            .collect::<Vec<_>>()
            .join(" · ");
        if caption.is_empty() {
            return None;
        }
        Some(div().min_w_0().child(detail_style::catalog_fact(
            "music-release-facts",
            caption,
            ink,
            compact,
        )))
    }
}
