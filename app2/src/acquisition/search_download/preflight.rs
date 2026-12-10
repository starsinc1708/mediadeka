use std::{collections::BTreeSet, path::Path};

use super::{ReleasePicker, checked_release_picker};
use crate::acquisition::{
    PreviewFile, PreviewSource, TorrentSearchHit,
    preferences::QualityPreference,
    quality::{
        ContentVersion,
        selection::{
            AudioEvidence, QualityPolicy, SelectionFile, SelectionSource, SelectionTarget,
            VersionPolicy, rank_options,
        },
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReleaseSelection {
    Track,
    WholeRelease,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DeclaredReleaseQuality {
    AllDeclaredLossless,
    IncludesDeclaredLossy,
    FormatUnreported,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReleaseRecommendation {
    pub(crate) file_indices: Vec<u32>,
    pub(crate) estimated_bytes: u64,
    pub(crate) version_fallback: bool,
    pub(crate) quality_evidence: DeclaredReleaseQuality,
}

pub(crate) struct AcquisitionPreflight {
    pub(crate) picker: ReleasePicker,
    pub(crate) recommendation: Option<ReleaseRecommendation>,
}

pub(crate) fn preflight_search_hit(
    profile_dir: &Path,
    hit: &TorrentSearchHit,
    selection: ReleaseSelection,
    version: VersionPolicy,
    quality: QualityPreference,
) -> Result<AcquisitionPreflight, String> {
    let (picker, complete) = checked_release_picker(profile_dir, hit)?;
    let recommendation = if selection == ReleaseSelection::WholeRelease && !complete {
        None
    } else {
        picker
            .preview
            .sources
            .first()
            .and_then(|source| recommend_release(source, selection, version, quality))
    };
    Ok(AcquisitionPreflight {
        picker,
        recommendation,
    })
}

pub(crate) fn recommend_release(
    source: &PreviewSource,
    selection: ReleaseSelection,
    version: VersionPolicy,
    quality: QualityPreference,
) -> Option<ReleaseRecommendation> {
    if !source.allows_participation
        || quality == QualityPreference::Ask
        || source.files.is_empty()
        || source.files.len() > 256
        || source
            .files
            .iter()
            .any(|file| file.index >= 256 || file.bytes == 0)
        || source
            .files
            .iter()
            .map(|file| file.index)
            .collect::<BTreeSet<_>>()
            .len()
            != source.files.len()
    {
        return None;
    }
    let (selected, fallback) = match selection {
        ReleaseSelection::Track => {
            let [file] = source.files.as_slice() else {
                return None;
            };
            if !eligible_quality(file, quality) {
                return None;
            }
            let fallback = version_fallback(source, &[file], version)?;
            (vec![file], fallback)
        }
        ReleaseSelection::WholeRelease => {
            if source
                .files
                .iter()
                .any(|file| !eligible_quality(file, quality))
            {
                return None;
            }
            let mut selected = source.files.iter().collect::<Vec<_>>();
            selected.sort_unstable_by_key(|file| file.index);
            let fallback = version_fallback(source, &selected, version)?;
            (selected, fallback)
        }
    };
    let estimated_bytes = selected
        .iter()
        .try_fold(0_u64, |total, file| total.checked_add(file.bytes))?;
    Some(ReleaseRecommendation {
        file_indices: selected.iter().map(|file| file.index).collect(),
        estimated_bytes,
        version_fallback: fallback,
        quality_evidence: quality_evidence(&selected),
    })
}

fn version_fallback(
    source: &PreviewSource,
    selected: &[&PreviewFile],
    version: VersionPolicy,
) -> Option<bool> {
    let files = selected
        .iter()
        .map(|file| SelectionFile {
            track: file.index,
            index: file.index,
            version: ContentVersion::from_manifest(file.version.as_deref()),
            audio: AudioEvidence::default(),
        })
        .collect::<Vec<_>>();
    let tracks = files.iter().map(|file| file.index).collect::<Vec<_>>();
    let target = if let [track] = *tracks {
        SelectionTarget::Track(track)
    } else {
        SelectionTarget::Album(&tracks)
    };
    rank_options(
        &[SelectionSource {
            id: &source.id,
            files: &files,
        }],
        target,
        version,
        QualityPolicy::PreferLossless,
    )
    .first()
    .map(|option| option.version_fallback)
}

fn eligible_quality(file: &PreviewFile, policy: QualityPreference) -> bool {
    policy != QualityPreference::Lossless
        || file
            .declared_format
            .is_some_and(|format| format.lossless_container())
}

fn quality_evidence(selected: &[&PreviewFile]) -> DeclaredReleaseQuality {
    if selected.iter().any(|file| {
        file.declared_format
            .is_some_and(|format| !format.lossless_container())
    }) {
        DeclaredReleaseQuality::IncludesDeclaredLossy
    } else if selected.iter().any(|file| file.declared_format.is_none()) {
        DeclaredReleaseQuality::FormatUnreported
    } else {
        DeclaredReleaseQuality::AllDeclaredLossless
    }
}

#[cfg(test)]
mod tests;
