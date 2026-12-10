use gpui::{Div, Stateful, div, prelude::*};

use crate::providers::ProviderId;

use super::{Detail, detail_style};

pub(super) struct ReleaseFacts {
    pub(super) provider: ProviderId,
    year: Option<u32>,
    count: Option<usize>,
    seconds: Option<u64>,
}

impl ReleaseFacts {
    pub(super) fn from_detail(detail: &Detail) -> Self {
        let data = detail.data.as_ref();
        let page = data.map(|data| data.page.as_ref());
        let provider = data.map_or(detail.target.object.provider, |data| {
            data.page.reference.provider
        });
        let year = page
            .and_then(|page| page.year)
            .or_else(|| detail.release_year());
        let count = page.and_then(|page| {
            page.release_details
                .as_ref()
                .and_then(|details| details.track_count)
                .filter(|count| *count > 0)
                .or_else(|| (!page.tracks.is_empty()).then_some(page.tracks.len()))
        });
        let seconds = page.and_then(|page| {
            page.duration
                .map(|milliseconds| u64::from(milliseconds) / 1000)
                .filter(|seconds| *seconds > 0)
                .or_else(|| {
                    if count != Some(page.tracks.len()) || page.tracks.is_empty() {
                        return None;
                    }
                    page.tracks
                        .iter()
                        .map(|track| {
                            track
                                .duration
                                .filter(|duration| *duration > 0)
                                .map(u64::from)
                        })
                        .sum()
                })
        });
        Self {
            provider,
            year,
            count,
            seconds,
        }
    }

    pub(super) fn source(&self) -> Stateful<Div> {
        detail_style::source_mark("music-release-source", self.provider)
    }

    pub(super) fn metadata(&self, ink: detail_style::Ink, compact: bool) -> Option<Div> {
        let caption = self
            .year
            .map(|year| year.to_string())
            .into_iter()
            .chain(self.count.map(crate::ui::labels::track_count))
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
