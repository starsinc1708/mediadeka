mod ranking;

use std::path::Path;

use crate::model::{SearchQuery, normalized_search};

use super::{SourceCandidate, manifest::DeclaredAudioFormat, registry::visit_searchable_catalogs};

const MAX_QUERY_BYTES: usize = 512;
const MAX_RESULTS: usize = 64;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct TorrentSearchQuery {
    pub(crate) artist: Option<String>,
    pub(crate) album: Option<String>,
    pub(crate) track: Option<String>,
    pub(crate) edition: Option<String>,
    pub(crate) year: Option<u16>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TorrentSearchHit {
    pub(crate) direct_recording: Option<String>,
    pub(crate) catalog_pin: String,
    pub(crate) source_id: String,
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) authority: String,
    pub(crate) album: Option<String>,
    pub(crate) track: Option<String>,
    pub(crate) year: Option<u16>,
    pub(crate) edition: Option<String>,
    pub(crate) file_indices: Vec<u32>,
    pub(crate) size_bytes: u64,
    pub(crate) declared_formats: Vec<Option<DeclaredAudioFormat>>,
}

pub(crate) fn search_authorized_torrents(
    profile_dir: &Path,
    query: &TorrentSearchQuery,
) -> Result<Vec<TorrentSearchHit>, String> {
    search_adapters(profile_dir, query, &[&RegisteredCatalogs])
}

pub(crate) fn search_authorized_tracks(
    profile_dir: &Path,
    query: &TorrentSearchQuery,
) -> Result<Vec<TorrentSearchHit>, String> {
    search_adapters(
        profile_dir,
        query,
        &[&RegisteredCatalogs, &DirectOriginals(query)],
    )
}

fn search_adapters(
    profile_dir: &Path,
    query: &TorrentSearchQuery,
    adapters: &[&dyn TorrentSearchAdapter],
) -> Result<Vec<TorrentSearchHit>, String> {
    let prepared = PreparedSearch::parse(query)?;
    if prepared.empty() {
        return Ok(Vec::new());
    }
    let mut candidates = Vec::new();
    for adapter in adapters {
        candidates.extend(adapter.search(profile_dir, &prepared)?);
    }
    let mut ranked = ranking::rank_candidates(candidates, query);
    ranked.truncate(MAX_RESULTS);
    Ok(ranked)
}

trait TorrentSearchAdapter {
    fn search(
        &self,
        profile_dir: &Path,
        query: &PreparedSearch,
    ) -> Result<Vec<TorrentSearchHit>, String>;
}

struct RegisteredCatalogs;

impl TorrentSearchAdapter for RegisteredCatalogs {
    fn search(
        &self,
        profile_dir: &Path,
        query: &PreparedSearch,
    ) -> Result<Vec<TorrentSearchHit>, String> {
        let mut results = Vec::new();
        visit_searchable_catalogs(profile_dir, |catalog| {
            results.extend(catalog.entries().iter().filter_map(|source| {
                query.match_source(source, catalog.digest(), catalog.catalog_id())
            }));
        })?;
        Ok(results)
    }
}

struct DirectOriginals<'a>(&'a TorrentSearchQuery);

impl TorrentSearchAdapter for DirectOriginals<'_> {
    fn search(
        &self,
        profile_dir: &Path,
        query: &PreparedSearch,
    ) -> Result<Vec<TorrentSearchHit>, String> {
        let mut results = Vec::new();
        if query.track.is_none() {
            return Ok(results);
        }
        super::owned_http::visit_searchable(profile_dir, |reviewed| {
            let grant = &reviewed.grant;
            if exact_field(&self.0.track, Some(&grant.title))
                && exact_field(&self.0.artist, Some(&grant.artist))
                && exact_field(&self.0.album, grant.album.as_deref())
                && exact_field(&self.0.edition, Some(&grant.edition))
                && query.year.is_none_or(|year| grant.year == Some(year))
            {
                results.push(reviewed.search_hit());
            }
        })?;
        Ok(results)
    }
}

fn exact_field(query: &Option<String>, candidate: Option<&str>) -> bool {
    query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none_or(|value| {
            candidate.is_some_and(|text| value.to_lowercase() == text.trim().to_lowercase())
        })
}

impl super::owned_http::Reviewed {
    pub(in crate::acquisition) fn search_hit(&self) -> TorrentSearchHit {
        let grant = &self.grant;
        TorrentSearchHit {
            direct_recording: Some(grant.recording.clone()),
            catalog_pin: self.pin.clone(),
            source_id: grant.grant_id.clone(),
            title: grant.title.clone(),
            artist: grant.artist.clone(),
            authority: format!("{} · {}", grant.owner, grant.reference),
            album: grant.album.clone(),
            track: Some(grant.title.clone()),
            edition: Some(grant.edition.clone()),
            year: grant.year,
            file_indices: vec![0],
            size_bytes: grant.bytes,
            declared_formats: vec![grant.format],
        }
    }
}

pub(super) use ranking::rank_network_matches;

pub(super) struct PreparedSearch {
    artist: Option<SearchQuery>,
    album: Option<SearchQuery>,
    track: Option<SearchQuery>,
    edition: Option<SearchQuery>,
    year: Option<u16>,
}

impl PreparedSearch {
    pub(super) fn parse(query: &TorrentSearchQuery) -> Result<Self, String> {
        if query.year.is_some_and(|year| !(1..=9999).contains(&year)) {
            return Err("Enter a year from 1 to 9999".into());
        }
        Ok(Self {
            artist: text_query(query.artist.as_deref())?,
            album: text_query(query.album.as_deref())?,
            track: text_query(query.track.as_deref())?,
            edition: text_query(query.edition.as_deref())?,
            year: query.year,
        })
    }

    pub(super) fn empty(&self) -> bool {
        self.artist.is_none()
            && self.album.is_none()
            && self.track.is_none()
            && self.edition.is_none()
            && self.year.is_none()
    }

    pub(super) fn match_source(
        &self,
        source: &SourceCandidate,
        catalog_pin: &str,
        label: &str,
    ) -> Option<TorrentSearchHit> {
        if self.year.is_some_and(|year| source.year != Some(year))
            || !matches(&self.artist, Some(&source.artist))
            || !matches(
                &self.album,
                source.album.as_deref().or(Some(source.title.as_str())),
            )
            || !matches(&self.edition, source.edition.as_deref())
            || source.rights.check_current().is_err()
        {
            return None;
        }
        let mut files = source
            .files
            .iter()
            .filter(|file| matches(&self.track, file.title.as_deref()));
        let first = files.next()?;
        let first_title = first.title.as_deref();
        let mut distinct_titles = false;
        let mut file_indices = vec![first.index as u32];
        let mut size_bytes = first.bytes;
        let mut declared_formats = vec![first.audio_format];
        for file in files {
            distinct_titles |= file.title.as_deref() != first_title;
            file_indices.push(file.index as u32);
            size_bytes = size_bytes.saturating_add(file.bytes);
            declared_formats.push(file.audio_format);
        }
        file_indices.sort_unstable();
        declared_formats.sort_unstable();
        declared_formats.dedup();
        Some(TorrentSearchHit {
            direct_recording: None,
            catalog_pin: catalog_pin.to_owned(),
            source_id: source.source_id.clone(),
            title: source.title.clone(),
            artist: source.artist.clone(),
            authority: format!(
                "{label} · {} · {}",
                source.rights.holder, source.rights.reference
            ),
            album: source.album.clone(),
            track: (!distinct_titles)
                .then_some(first_title)
                .flatten()
                .map(str::to_owned),
            year: source.year,
            edition: source.edition.clone(),
            file_indices,
            size_bytes,
            declared_formats,
        })
    }
}

fn text_query(value: Option<&str>) -> Result<Option<SearchQuery>, String> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.len() > MAX_QUERY_BYTES || value.chars().any(char::is_control) {
        return Err("This search field is too long or contains unsupported characters".into());
    }
    SearchQuery::parse(value)
        .map(Some)
        .ok_or_else(|| "Enter letters or numbers for the search".into())
}

fn matches(query: &Option<SearchQuery>, candidate: Option<&str>) -> bool {
    query.as_ref().is_none_or(|query| {
        candidate.is_some_and(|candidate| query.matches_index(&normalized_search(candidate)))
    })
}

#[cfg(test)]
mod tests;
