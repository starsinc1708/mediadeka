use gpui::{Div, Role, Stateful, div, prelude::*, px};

use crate::{
    providers::ProviderId,
    ui::{
        assets::provider_mark,
        fluid_glass::tokens::{space, text},
    },
};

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
        let year = page.and_then(|page| page.year).or_else(|| detail.release_year());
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
                        .map(|track| track.duration.filter(|duration| *duration > 0).map(u64::from))
                        .sum()
                })
        });
        Self { provider, year, count, seconds }
    }

    pub(super) fn source(&self) -> Stateful<Div> {
        let name = crate::trf!("catalog.current-source", name = self.provider.display_name());
        div()
            .id("music-release-source")
            .accessibility_id("music-release-source")
            .role(Role::Label)
            .aria_label(name.clone())
            .flex()
            .items_center()
            .min_w_0()
            .flex_none()
            .gap(px(space::XS))
            .tooltip(guise::tooltip(name))
            .child(provider_mark(self.provider, 15.))
    }

    pub(super) fn metadata(&self, ink: detail_style::Ink, compact: bool) -> Option<Div> {
        let caption = self.year.map(|year| year.to_string()).into_iter()
            .chain(self.count.map(crate::ui::labels::track_count))
            .chain(self.seconds.map(|seconds| super::time_label(seconds as f64)))
            .collect::<Vec<_>>()
            .join(" · ");
        if caption.is_empty() {
            return None;
        }
        Some(div().min_w_0().child(
            div()
                .id("music-release-facts")
                .accessibility_id("music-release-facts")
                .role(Role::Label)
                .aria_label(caption.clone())
                .text_size(px(if compact { text::CAPTION } else { text::BODY }))
                .text_color(ink.secondary)
                .truncate()
                .tooltip(guise::tooltip(caption.clone()))
                .child(caption),
        ))
    }
}
