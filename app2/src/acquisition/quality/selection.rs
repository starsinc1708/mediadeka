use std::{cmp::Reverse, collections::HashSet, hash::Hash};

use super::ContentVersion;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Encoding {
    #[default]
    Unknown,
    Lossless,
    Lossy,
}

impl Encoding {
    pub(crate) fn from_decode(codec: &str) -> Self {
        match codec {
            "flac" | "pcm_s8" | "pcm_u8" => Self::Lossless,
            "aac" | "mp3" | "opus" | "vorbis" | "pcm_alaw" | "pcm_mulaw" => Self::Lossy,
            pcm if linear_pcm(pcm) => Self::Lossless,
            _ => Self::Unknown,
        }
    }
}

fn linear_pcm(codec: &str) -> bool {
    let Some(variant) = codec.strip_prefix("pcm_") else {
        return false;
    };
    let variant = variant.strip_suffix("_planar").unwrap_or(variant);
    let Some(samples) = variant
        .strip_suffix("le")
        .or_else(|| variant.strip_suffix("be"))
    else {
        return matches!(variant, "s8" | "u8");
    };
    matches!(
        samples,
        "s16" | "s24" | "s32" | "s64" | "u16" | "u24" | "u32" | "f32" | "f64"
    )
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FormatEvidence {
    #[default]
    Unknown,
    #[cfg(test)]
    ApprovedCatalog(Encoding),
    Decoded(Encoding),
}

impl FormatEvidence {
    pub(crate) fn encoding(self) -> Encoding {
        match self {
            Self::Unknown => Encoding::Unknown,
            #[cfg(test)]
            Self::ApprovedCatalog(encoding) => encoding,
            Self::Decoded(encoding) => encoding,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OriginClaim {
    #[default]
    Unverified,
    #[cfg(test)]
    HolderAttested,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AudioEvidence {
    pub(crate) format: FormatEvidence,
    pub(crate) origin: OriginClaim,
    pub(crate) suspected_lossy_source: bool,
}

impl AudioEvidence {
    pub(crate) fn from_decode(codec: &str, suspected_lossy_source: bool) -> Self {
        Self {
            format: FormatEvidence::Decoded(Encoding::from_decode(codec)),
            origin: OriginClaim::Unverified,
            suspected_lossy_source,
        }
    }

    pub(crate) fn lossless_candidate(self) -> bool {
        self.format.encoding() == Encoding::Lossless && !self.suspected_lossy_source
    }

    fn rank(self) -> u8 {
        match (
            self.lossless_candidate(),
            self.format,
            self.origin,
            self.suspected_lossy_source,
        ) {
            #[cfg(test)]
            (true, FormatEvidence::Decoded(_), OriginClaim::HolderAttested, _) => 6,
            #[cfg(test)]
            (true, FormatEvidence::ApprovedCatalog(_), OriginClaim::HolderAttested, _) => 5,
            (true, FormatEvidence::Decoded(_), _, _) => 4,
            #[cfg(test)]
            (true, FormatEvidence::ApprovedCatalog(_), _, _) => 3,
            (_, _, _, true) => 0,
            (_, format, _, _) if format.encoding() == Encoding::Unknown => 2,
            _ => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KnownVersion {
    Explicit,
    Clean,
}

impl From<KnownVersion> for ContentVersion {
    fn from(version: KnownVersion) -> Self {
        match version {
            KnownVersion::Explicit => Self::Explicit,
            KnownVersion::Clean => Self::Clean,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum VersionPolicy {
    #[default]
    Any,
    Prefer(KnownVersion),
    Require(KnownVersion),
}

impl VersionPolicy {
    fn rank(self, actual: ContentVersion) -> Option<u8> {
        match self {
            Self::Any => Some(0),
            Self::Prefer(preferred) if actual == preferred.into() => Some(2),
            Self::Prefer(_) if actual == ContentVersion::Unknown => Some(1),
            Self::Prefer(_) => Some(0),
            Self::Require(required) => (actual == required.into()).then_some(0),
        }
    }

    fn requires_confirmation(self, actual: ContentVersion) -> bool {
        matches!(self, Self::Prefer(version) if actual != version.into())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum QualityPolicy {
    #[default]
    PreferLossless,
    RequireLossless,
}

#[derive(Clone, Copy)]
pub(crate) struct SelectionFile<K> {
    pub(crate) track: K,
    pub(crate) index: u32,
    pub(crate) version: ContentVersion,
    pub(crate) audio: AudioEvidence,
}

pub(crate) struct SelectionSource<'a, K> {
    pub(crate) id: &'a str,
    pub(crate) files: &'a [SelectionFile<K>],
}

pub(crate) enum SelectionTarget<'a, K> {
    Track(K),
    Album(&'a [K]),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SelectionChoice<'a> {
    pub(crate) source_id: &'a str,
    pub(crate) file_indices: Vec<u32>,
    pub(crate) version_fallback: bool,
    pub(crate) quality_fallback: bool,
}

pub(crate) fn rank_options<'a, K: Copy + Eq + Hash>(
    sources: &[SelectionSource<'a, K>],
    target: SelectionTarget<'_, K>,
    version: VersionPolicy,
    quality: QualityPolicy,
) -> Vec<SelectionChoice<'a>> {
    let tracks = match &target {
        SelectionTarget::Track(track) => std::slice::from_ref(track),
        SelectionTarget::Album(tracks) => tracks,
    };
    if tracks.is_empty()
        || tracks.len() > 256
        || sources.len() > 512
        || tracks.iter().collect::<HashSet<_>>().len() != tracks.len()
    {
        return Vec::new();
    }

    let mut ranked = Vec::new();
    let mut seen_sources = HashSet::new();
    if sources.iter().any(|source| !seen_sources.insert(source.id)) {
        return Vec::new();
    }
    for source in sources {
        let mut seen_indices = HashSet::new();
        if source.files.len() > 256
            || source
                .files
                .iter()
                .any(|file| file.index >= 256 || !seen_indices.insert(file.index))
        {
            continue;
        }
        let mut choice = SelectionChoice {
            source_id: source.id,
            file_indices: Vec::with_capacity(tracks.len()),
            version_fallback: false,
            quality_fallback: false,
        };
        let mut ranks = Vec::with_capacity(tracks.len());
        for track in tracks {
            let selected = source
                .files
                .iter()
                .filter(|f| f.track == *track)
                .filter(|f| {
                    quality != QualityPolicy::RequireLossless || f.audio.lossless_candidate()
                })
                .filter_map(|f| {
                    version
                        .rank(f.version)
                        .map(|v| ((v, f.audio.rank(), Reverse(f.index)), f))
                })
                .max_by_key(|(score, _)| *score);
            let Some(((v, audio, _), file)) = selected else {
                break;
            };
            ranks.push((v, audio));
            choice.file_indices.push(file.index);
            choice.version_fallback |= version.requires_confirmation(file.version);
            choice.quality_fallback |= !file.audio.lossless_candidate();
        }
        if choice.file_indices.len() == tracks.len() {
            ranks.sort_unstable();
            ranked.push((ranks, choice));
        }
    }
    ranked.sort_unstable_by(|(left_rank, left), (right_rank, right)| {
        right_rank
            .cmp(left_rank)
            .then_with(|| left.source_id.cmp(right.source_id))
            .then_with(|| left.file_indices.cmp(&right.file_indices))
    });
    ranked.into_iter().map(|(_, choice)| choice).collect()
}

#[cfg(test)]
mod tests;
