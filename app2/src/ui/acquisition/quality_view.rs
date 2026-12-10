use gpui::{Context, Div, prelude::*};
use guise::{Chip, Size};

use crate::{
    acquisition::{
        PreviewSource, QualityView,
        quality::{
            ContentVersion,
            selection::{
                AudioEvidence, Encoding, KnownVersion, QualityPolicy, SelectionFile,
                SelectionSource, SelectionTarget, VersionPolicy, rank_options,
            },
        },
    },
    ui::MainView,
};

use super::presentation;

fn candidate_files(source: &PreviewSource) -> Vec<SelectionFile<u32>> {
    source
        .files
        .iter()
        .map(|file| SelectionFile {
            track: file.index,
            index: file.index,
            version: ContentVersion::from_manifest(file.version.as_deref()),
            audio: AudioEvidence::default(),
        })
        .collect()
}

pub(super) fn catalog_options(source: &PreviewSource, version: VersionPolicy) -> Vec<(u32, bool)> {
    let files = candidate_files(source);
    if !source.allows_participation {
        return files.iter().map(|file| (file.index, false)).collect();
    }
    let mut options = files
        .iter()
        .filter_map(|file| {
            let single_file = SelectionSource {
                id: &source.id,
                files: std::slice::from_ref(file),
            };
            let choice = rank_options(
                &[single_file],
                SelectionTarget::Track(file.track),
                version,
                QualityPolicy::PreferLossless,
            )
            .into_iter()
            .next()?;
            (choice.source_id == source.id).then_some((file.index, choice.version_fallback))
        })
        .collect::<Vec<_>>();
    options.sort_by_key(|(_, fallback)| *fallback);
    options
}

pub(super) fn whole_release(source: &PreviewSource, version: VersionPolicy) -> Option<Vec<u32>> {
    if !source.allows_participation {
        return None;
    }
    let files = candidate_files(source);
    let tracks: Vec<_> = files.iter().map(|file| file.track).collect();
    let source = SelectionSource {
        id: &source.id,
        files: &files,
    };
    let choice = rank_options(
        std::slice::from_ref(&source),
        SelectionTarget::Album(&tracks),
        version,
        QualityPolicy::PreferLossless,
    )
    .into_iter()
    .next()?;
    (choice.source_id == source.id).then_some(choice.file_indices)
}

impl MainView {
    pub(super) fn acquisition_version_policy(&self, editable: bool, cx: &Context<Self>) -> Div {
        use KnownVersion::{Clean, Explicit};
        use VersionPolicy::{Any, Prefer, Require};

        let options = [
            (Any, crate::tr!("acq.any-version")),
            (Prefer(Explicit), crate::tr!("acq.prefer-explicit")),
            (Prefer(Clean), crate::tr!("acq.prefer-clean")),
            (Require(Explicit), crate::tr!("acq.require-explicit")),
            (Require(Clean), crate::tr!("acq.require-clean")),
        ];
        presentation::actions().children(options.into_iter().enumerate().map(
            |(index, (policy, label))| {
                Chip::new(format!("acq-version-policy-{index}"), label)
                    .size(Size::Xs)
                    .checked(self.acquisition.version_policy == policy)
                    .tab_order(739 + index as isize)
                    .when(editable, |chip| {
                        chip.on_change(cx.listener(move |view, _, _, cx| {
                            if view.acquisition.version_policy != policy {
                                let pane = &mut view.acquisition;
                                pane.version_policy = policy;
                                pane.file_page = 0;
                                pane.selected.clear();
                                pane.consent = false;
                                cx.notify();
                            }
                        }))
                    })
            },
        ))
    }
}

pub(super) fn version(label: Option<&str>) -> &'static str {
    match label {
        Some("explicit") => "Explicit",
        Some("clean") => "Clean",
        _ => crate::tr!("acq.unknown"),
    }
}

pub(super) fn quality_line(audio: &QualityView) -> String {
    let locale = crate::localization::active();
    let mut fields = vec![
        audio.codec.to_ascii_uppercase(),
        crate::trf!(
            "acq.hertz",
            value = locale.integer(u64::from(audio.sample_rate_hz))
        ),
    ];
    if let Some(depth) = audio.bit_depth {
        fields.push(crate::trf!("acq.bits", value = depth));
    }
    if let Some(bitrate) = audio.bitrate_bps {
        fields.push(crate::trf!(
            "units.kilobits-per-second",
            value = locale.integer((u64::from(bitrate) + 500) / 1000)
        ));
    }
    fields.push(crate::ui::components::music::time_label(
        audio.duration_ms as f64 / 1000.,
    ));
    fields.push(version(audio.version.as_deref()).into());
    let evidence = AudioEvidence::from_decode(&audio.codec, audio.suspected_lossy_source);
    fields.push(
        match evidence.format.encoding() {
            Encoding::Lossless if evidence.lossless_candidate() => {
                crate::tr!("acq.lossless-origin-unknown")
            }
            Encoding::Lossy => crate::tr!("acq.lossy-encoding"),
            Encoding::Lossless | Encoding::Unknown => crate::tr!("acq.origin-unknown"),
        }
        .into(),
    );
    fields.join(" · ")
}

#[cfg(test)]
mod tests {
    use crate::acquisition::PreviewFile;

    use super::*;

    #[test]
    fn version_constraint_never_offers_a_partial_album_or_matches_across_catalog_entries() {
        let source = PreviewSource {
            id: "approved".into(),
            label: "Approved release".into(),
            authority: "Holder".into(),
            artist: String::new(),
            album: None,
            edition: None,
            year: None,
            allows_participation: true,
            files: [None, Some("clean"), Some("explicit")]
                .into_iter()
                .enumerate()
                .map(|(index, version)| PreviewFile {
                    index: index as u32,
                    name: "same displayed name".into(),
                    bytes: 42,
                    version: version.map(str::to_owned),
                    declared_format: None,
                })
                .collect(),
        };
        let explicit = VersionPolicy::Require(KnownVersion::Explicit);
        assert_eq!(catalog_options(&source, explicit), [(2, false)]);
        assert!(whole_release(&source, explicit).is_none());
        let optional = VersionPolicy::Prefer(KnownVersion::Explicit);
        assert_eq!(
            catalog_options(&source, optional),
            [(2, false), (0, true), (1, true)]
        );
        assert_eq!(whole_release(&source, optional), Some(vec![0, 1, 2]));
        let denied = PreviewSource {
            allows_participation: false,
            ..source
        };
        assert!(whole_release(&denied, VersionPolicy::Any).is_none());
    }
}
