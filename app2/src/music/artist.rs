mod load;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::{providers::HomeItem, providers::ProviderId};

use super::{
    MusicPage, ObjectKind, ObjectRef, ScopedPage, barcode, normalized, qualified_track_title,
};

pub(super) use load::load;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ReleaseKind {
    Album,
    Single,
    Ep,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ArtistReleaseMetadata {
    pub kind: Option<ReleaseKind>,
    pub date: Option<String>,
    pub barcode: Option<String>,
    pub musicbrainz_release_id: Option<String>,
    pub version: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ArtistProfile {
    pub sources: Vec<ScopedPage>,
    pub releases: Vec<ArtistRelease>,
}

#[derive(Clone, Debug)]
pub(crate) struct ArtistRelease {
    pub variants: Vec<ArtistReleaseSource>,
    pub kind: Option<ReleaseKind>,
    pub date: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ArtistReleaseSource {
    pub object: ObjectRef,
    pub profile: Option<String>,
    pub item: HomeItem,
    metadata: ArtistReleaseMetadata,
}

impl ArtistReleaseSource {
    pub(crate) fn display_title(&self) -> String {
        qualified_track_title(&self.item.title, self.metadata.version.as_deref())
    }
}

impl ArtistProfile {
    pub(crate) fn from_source(source: ScopedPage) -> Self {
        Self::new(vec![source])
    }

    pub(crate) fn new(sources: Vec<ScopedPage>) -> Self {
        Self::with_editions(sources, &[])
    }

    fn with_editions(mut sources: Vec<ScopedPage>, editions: &[(ObjectRef, ObjectRef)]) -> Self {
        let mut seen_sources = HashSet::new();
        sources.retain(|source| {
            artist_reference(&source.page.reference)
                && seen_sources.insert((source.page.reference.clone(), source.profile.clone()))
        });
        let Some((origin, others)) = sources.split_first_mut() else {
            return Self {
                sources,
                releases: Vec::new(),
            };
        };
        let origin_provider = origin.page.reference.provider;
        others.sort_by(|a, b| object_order(&a.page.reference, &b.page.reference));

        let mut seen_releases = HashSet::new();
        let mut by_title = BTreeMap::<String, BTreeSet<usize>>::new();
        let mut by_release_id = BTreeMap::<String, BTreeSet<usize>>::new();
        let mut releases = Vec::<ArtistRelease>::new();
        let mut variants: Vec<_> = sources.iter().flat_map(release_sources).collect();
        variants.sort_by(|a, b| object_order(&a.object, &b.object));
        for variant in variants {
            if !seen_releases.insert((variant.object.clone(), variant.profile.clone())) {
                continue;
            }
            let title = edition_title(&variant);
            let mbid = release_id(&variant).map(str::to_ascii_lowercase);
            let named = by_title.get(&title).into_iter().flatten().copied();
            let identified = mbid
                .as_ref()
                .and_then(|id| by_release_id.get(id))
                .into_iter()
                .flatten()
                .copied();
            let possible: BTreeSet<_> = named.chain(identified).collect();
            let mut candidates = possible.into_iter().filter(|&index| {
                let group = &releases[index];
                group
                    .variants
                    .iter()
                    .all(|member| compatible(member, &variant))
                    && group
                        .variants
                        .iter()
                        .any(|member| edition_match(member, &variant, editions))
            });
            let index = if let Some(index) = candidates.next()
                && candidates.next().is_none()
            {
                releases[index].add(variant);
                index
            } else {
                let index = releases.len();
                releases.push(ArtistRelease {
                    kind: variant.metadata.kind,
                    date: variant.metadata.date.clone(),
                    variants: vec![variant],
                });
                index
            };
            by_title.entry(title).or_default().insert(index);
            if let Some(id) = mbid {
                by_release_id.entry(id).or_default().insert(index);
            }
        }

        for release in &mut releases {
            release
                .variants
                .sort_by_key(|variant| variant.object.provider != origin_provider);
        }
        releases.sort_by(|a, b| b.date.cmp(&a.date));
        Self { sources, releases }
    }
}

impl ArtistRelease {
    fn add(&mut self, variant: ArtistReleaseSource) {
        self.kind = self.kind.or(variant.metadata.kind);
        if variant.metadata.date > self.date {
            self.date.clone_from(&variant.metadata.date);
        }
        self.variants.push(variant);
    }
}

fn release_sources(source: &ScopedPage) -> impl Iterator<Item = ArtistReleaseSource> {
    let page = &source.page;
    page.releases.iter().filter_map(|item| {
        let object = ObjectRef::from_item(page.reference.provider, item)?;
        if object.kind != ObjectKind::Album || object.provider != page.reference.provider {
            return None;
        }
        let details = page.artist_details.as_ref();
        let mut metadata = details
            .and_then(|details| details.release_metadata.get(&item.id))
            .cloned()
            .unwrap_or_default();
        metadata.date = metadata.date.as_deref().and_then(release_date).or_else(|| {
            let (year, _) = item.subtitle.split_once(" · ")?;
            (year.len() == 4).then(|| release_date(year)).flatten()
        });
        metadata.kind = metadata.kind.or_else(|| {
            details
                .and_then(|details| details.release_is_single.get(&item.id))
                .map(|single| {
                    if *single {
                        ReleaseKind::Single
                    } else {
                        ReleaseKind::Album
                    }
                })
        });
        Some(ArtistReleaseSource {
            object,
            profile: source.profile.clone(),
            item: item.clone(),
            metadata,
        })
    })
}

pub(super) fn release_date(raw: &str) -> Option<String> {
    let date = raw
        .trim()
        .split_once('T')
        .map_or(raw.trim(), |(date, _)| date);
    let mut fields = date.split('-');
    let year = fields.next()?;
    if year.len() != 4 || !year.bytes().all(|byte| byte.is_ascii_digit()) || year == "0000" {
        return None;
    }
    if let Some(month) = fields.next() {
        let month_number: u8 = month.parse().ok()?;
        if month.len() != 2 || !(1..=12).contains(&month_number) {
            return None;
        }
        if let Some(day) = fields.next() {
            let day_number: u8 = day.parse().ok()?;
            if day.len() != 2 || !(1..=31).contains(&day_number) || fields.next().is_some() {
                return None;
            }
        }
    }
    Some(date.to_owned())
}

fn edition_title(source: &ArtistReleaseSource) -> String {
    normalized(&source.display_title())
}

fn compatible(a: &ArtistReleaseSource, b: &ArtistReleaseSource) -> bool {
    let editions = a.metadata.kind.zip(b.metadata.kind);
    let barcodes =
        barcode(a.metadata.barcode.as_deref()).zip(barcode(b.metadata.barcode.as_deref()));
    let release_ids = release_id(a).zip(release_id(b));
    let years = a.metadata.date.as_deref().zip(b.metadata.date.as_deref());
    a.object.provider != b.object.provider
        && editions.is_none_or(|(a, b)| a == b)
        && barcodes.is_none_or(|(a, b)| a == b)
        && release_ids.is_none_or(|(a, b)| a.eq_ignore_ascii_case(b))
        && years.is_none_or(|(a, b)| a[..4] == b[..4])
        && compatible_edition_labels(
            &edition_title(a),
            a.metadata.version.as_deref(),
            &edition_title(b),
            b.metadata.version.as_deref(),
        )
}

pub(super) fn compatible_edition_labels(
    left: &str,
    left_version: Option<&str>,
    right: &str,
    right_version: Option<&str>,
) -> bool {
    if left == right {
        return true;
    }
    let declared =
        |version: Option<&str>| version.map(normalized).filter(|value| !value.is_empty());
    let labels_match = match (declared(left_version), declared(right_version)) {
        (Some(a), Some(b)) => a == b,
        (Some(version), None) => right.ends_with(&format!(" {version}")),
        (None, Some(version)) => left.ends_with(&format!(" {version}")),
        (None, None) => true,
    };
    labels_match && edition_qualifiers(left) == edition_qualifiers(right)
}

fn edition_qualifiers(title: &str) -> [bool; 3] {
    let words = || title.split_whitespace();
    [
        words().any(|word| matches!(word, "deluxe" | "делюкс")),
        words().any(|word| matches!(word, "live" | "концерт" | "концертная" | "концертный")),
        words().any(|word| matches!(word, "remaster" | "remastered" | "ремастер")),
    ]
}

fn edition_match(
    a: &ArtistReleaseSource,
    b: &ArtistReleaseSource,
    editions: &[(ObjectRef, ObjectRef)],
) -> bool {
    if release_id(a)
        .zip(release_id(b))
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    {
        return true;
    }
    edition_title(a) == edition_title(b)
        && (barcode(a.metadata.barcode.as_deref())
            .zip(barcode(b.metadata.barcode.as_deref()))
            .is_some_and(|(a, b)| a == b)
            || (a.object.provider != ProviderId::Jellyfin
                && b.object.provider != ProviderId::Jellyfin
                && editions.iter().any(|(left, right)| {
                    (left == &a.object && right == &b.object)
                        || (left == &b.object && right == &a.object)
                })))
}

fn release_id(source: &ArtistReleaseSource) -> Option<&str> {
    source
        .metadata
        .musicbrainz_release_id
        .as_deref()
        .map(str::trim)
        .filter(|value| valid_mbid(value))
}

fn object_order(a: &ObjectRef, b: &ObjectRef) -> std::cmp::Ordering {
    (a.provider, &a.id).cmp(&(b.provider, &b.id))
}

fn artist_reference(reference: &ObjectRef) -> bool {
    reference.kind == ObjectKind::Artist && reference.is_valid()
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) enum IdentityEvidence {
    ProviderLink,
    MusicBrainz,
    EditionCredits,
    KnownCatalog,
}

impl IdentityEvidence {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::ProviderLink => "Ссылка в профиле артиста",
            Self::MusicBrainz => "MusicBrainz Artist ID",
            Self::EditionCredits => "Подтверждённые издания и ID артиста в кредитах",
            Self::KnownCatalog => "Подтверждённая привязка Mediadeka",
        }
    }
}

fn identity_ids(page: &MusicPage) -> Vec<&str> {
    let mut ids = Vec::<&str>::new();
    if let Some(details) = &page.artist_details {
        for id in details
            .identity_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| valid_mbid(id))
        {
            if !ids.iter().any(|value| value.eq_ignore_ascii_case(id)) {
                ids.push(id);
            }
        }
    }
    ids
}

fn profile_links(page: &MusicPage, provider: ProviderId) -> impl Iterator<Item = &ObjectRef> {
    page.artist_details
        .iter()
        .flat_map(|details| details.profile_links.iter())
        .filter(move |link| link.provider == provider && artist_reference(link))
}

pub(super) fn has_address(page: &MusicPage, address: &ObjectRef) -> bool {
    address == &page.reference
        || address.provider == page.reference.provider
            && page.url.as_deref().and_then(ObjectRef::from_url).as_ref() == Some(address)
}

fn consistent(a: &MusicPage, b: &MusicPage) -> bool {
    let a_ids = identity_ids(a);
    let b_ids = identity_ids(b);
    a.reference.provider != b.reference.provider
        && artist_reference(&a.reference)
        && artist_reference(&b.reference)
        && a_ids.len() <= 1
        && b_ids.len() <= 1
        && a_ids
            .first()
            .zip(b_ids.first())
            .is_none_or(|(a, b)| a.eq_ignore_ascii_case(b))
        && profile_links(a, b.reference.provider).all(|link| has_address(b, link))
        && profile_links(b, a.reference.provider).all(|link| has_address(a, link))
}

pub(super) fn identity(a: &MusicPage, b: &MusicPage) -> Option<IdentityEvidence> {
    if !consistent(a, b) {
        return None;
    }
    if profile_links(a, b.reference.provider).next().is_some()
        || profile_links(b, a.reference.provider).next().is_some()
    {
        Some(IdentityEvidence::ProviderLink)
    } else if !identity_ids(a).is_empty() && !identity_ids(b).is_empty() {
        Some(IdentityEvidence::MusicBrainz)
    } else {
        None
    }
}

pub(super) fn stable_cached_identity(a: &MusicPage, b: &MusicPage) -> bool {
    consistent(a, b)
        && ((!identity_ids(a).is_empty() && !identity_ids(b).is_empty())
            || (profile_links(a, b.reference.provider).next().is_some()
                && profile_links(b, a.reference.provider).next().is_some()))
}

pub(crate) fn musicbrainz_artist_from_url(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !matches!(
            url.host_str(),
            Some("musicbrainz.org" | "www.musicbrainz.org")
        )
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let mut parts = url.path_segments()?;
    if parts.next()? != "artist" {
        return None;
    }
    let id = parts.next()?;
    (parts.all(str::is_empty) && valid_mbid(id)).then(|| id.to_ascii_lowercase())
}

pub(super) fn valid_mbid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
        && id
            .bytes()
            .any(|byte| matches!(byte, b'1'..=b'9' | b'a'..=b'f' | b'A'..=b'F'))
}
