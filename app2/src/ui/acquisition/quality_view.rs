use gpui::{Context, Div, prelude::*};
use guise::{Chip, Size};

use crate::{
    acquisition::{
        DeclaredReleaseQuality, PreviewFile, PreviewSource, QualityView, ReleaseSelection,
        quality::{
            ContentVersion,
            selection::{
                AudioEvidence, Encoding, KnownVersion, QualityPolicy, SelectionFile,
                SelectionSource, SelectionTarget, VersionPolicy, rank_options,
            },
        },
        recommend_release,
    },
    ui::MainView,
};

use super::super::SelectionScope;
use super::{action, presentation};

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

pub(super) fn size(bytes: u64) -> String {
    crate::ui::settings::offline_storage::bytes(bytes)
}

fn music_filename(path: &str) -> (&str, Option<u16>) {
    let mut parts = path.rsplit(['/', '\\']);
    let file = parts.next().unwrap_or(path);
    let name = file
        .rsplit_once('.')
        .filter(|(name, ext)| {
            !name.is_empty()
                && matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "aac"
                        | "aif"
                        | "aiff"
                        | "alac"
                        | "flac"
                        | "m4a"
                        | "mka"
                        | "mp3"
                        | "oga"
                        | "ogg"
                        | "opus"
                        | "wav"
                        | "wma"
                )
        })
        .map_or(file, |(name, _)| name);
    let disc = parts.find_map(|folder| {
        let lower = folder.trim().to_lowercase();
        let number = ["disc", "disk", "cd", "диск"]
            .iter()
            .find_map(|prefix| lower.strip_prefix(prefix))?;
        let number = number
            .trim_start_matches([' ', '-', '_'])
            .parse::<u16>()
            .ok()?;
        (number != 0).then_some(number)
    });
    (name, disc)
}

pub(super) fn file_label(file: &PreviewFile, technical_details: bool) -> String {
    let name = if technical_details {
        file.name.clone()
    } else {
        match music_filename(&file.name) {
            (name, Some(disc)) => crate::trf!("acq.music-disc-file", disc, name),
            (name, None) => name.to_owned(),
        }
    };
    [
        name,
        file.declared_format.map_or_else(
            || crate::tr!("acq.music-format-unknown").to_owned(),
            |format| crate::trf!("acq.music-format-declared", format = format.label()),
        ),
        size(file.bytes),
        catalog_version_label(file.version.as_deref()),
    ]
    .join(" · ")
}

impl MainView {
    pub(super) fn acquisition_recommendation(
        &self,
        source: &PreviewSource,
        editable: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let pane = &self.acquisition;
        pane.selected_hit.as_ref()?;
        let selection = match pane.selection_scope() {
            SelectionScope::SingleTrack => ReleaseSelection::Track,
            SelectionScope::ReleaseFiles => ReleaseSelection::WholeRelease,
        };
        if selection == ReleaseSelection::WholeRelease
            && !pane
                .picker_summary
                .as_ref()
                .is_some_and(|summary| summary.complete)
        {
            return None;
        }
        let version_policy = pane.version_policy;
        let quality = pane.quality_preference.quality();
        let recommendation = recommend_release(source, selection, version_policy, quality)?;
        if recommendation.version_fallback {
            return None;
        }
        let indices = recommendation.file_indices.into_iter().collect();
        let same = pane.selected == indices;
        let evidence = match recommendation.quality_evidence {
            DeclaredReleaseQuality::AllDeclaredLossless => {
                crate::tr!("acq.music-declared-lossless")
            }
            DeclaredReleaseQuality::IncludesDeclaredLossy => crate::tr!("acq.music-declared-lossy"),
            DeclaredReleaseQuality::FormatUnreported => crate::tr!("acq.music-format-unknown"),
        };
        let summary = crate::trf!(
            "acq.music-recommendation",
            quality = evidence,
            size = size(recommendation.estimated_bytes)
        );
        let preview = pane.preview.clone()?;
        let source_index = pane.source;
        Some(
            presentation::stack()
                .child(presentation::note(summary, cx))
                .when(!same, |row| {
                    row.child(
                        action(
                            self.glass_controls(cx),
                            "acq-apply-recommendation".into(),
                            crate::tr!("acq.music-use-recommendation"),
                            738,
                            editable,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let pane = &mut view.acquisition;
                            if pane.task.is_none()
                                && !pane.network.approving
                                && pane.source == source_index
                                && pane.version_policy == version_policy
                                && pane.quality_preference.quality() == quality
                                && pane
                                    .preview
                                    .as_ref()
                                    .is_some_and(|active| std::sync::Arc::ptr_eq(active, &preview))
                            {
                                pane.selected = indices.clone();
                                pane.consent = false;
                                cx.notify();
                            }
                        })),
                    )
                }),
        )
    }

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
        presentation::stack()
            .child(presentation::intro(
                crate::tr!("acq.version-choice-title"),
                crate::tr!("acq.version-choice-evidence"),
                cx,
            ))
            .child(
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
                )),
            )
    }
}

fn catalog_version_label(label: Option<&str>) -> String {
    let version = match ContentVersion::from_manifest(label) {
        ContentVersion::Explicit => "Explicit",
        ContentVersion::Clean => "Clean",
        ContentVersion::Unknown => return crate::tr!("acq.unknown").into(),
    };
    crate::trf!("acq.catalog-version", version)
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
    fields.push(catalog_version_label(audio.version.as_deref()));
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
    use super::*;

    #[test]
    fn file_options_state_unconfirmed_versions_and_localize_sizes() {
        use crate::localization::{Locale, activate};

        let mut file = PreviewFile {
            index: 0,
            name: "CD2/01. Intro.flac".into(),
            bytes: 1536,
            version: None,
            declared_format: None,
        };
        for (locale, unknown, explicit) in [
            (
                Locale::Russian,
                "Диск 2 · 01. Intro · Формат не указан · 1,5 КиБ · Версия не подтверждена",
                "Версия по каталогу: Explicit",
            ),
            (
                Locale::English,
                "Disc 2 · 01. Intro · Format not listed · 1.5 KiB · Unconfirmed version",
                "Catalog version: Explicit",
            ),
        ] {
            activate(locale);
            file.version = None;
            assert_eq!(file_label(&file, false), unknown);
            file.version = Some("explicit".into());
            assert!(file_label(&file, false).ends_with(explicit));
        }
    }

    #[test]
    fn music_labels_keep_disc_and_track_identity_without_full_paths() {
        assert_eq!(
            music_filename("Album/Disc 1/01. Intro.flac"),
            ("01. Intro", Some(1))
        );
        assert_eq!(
            music_filename("Album\\CD2\\01. Intro.FLAC"),
            ("01. Intro", Some(2))
        );
        assert_eq!(
            music_filename("Альбом/Диск_03/01. Вступление"),
            ("01. Вступление", Some(3))
        );
        assert_eq!(music_filename("Album/02. A track"), ("02. A track", None));
        assert_eq!(music_filename("Vol. 2"), ("Vol. 2", None));
        assert_eq!(
            music_filename("Album/CD Gallery/01. Intro.mp3"),
            ("01. Intro", None)
        );
    }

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
