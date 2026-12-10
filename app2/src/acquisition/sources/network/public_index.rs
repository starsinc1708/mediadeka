use super::TorrentSearchQuery;
use crate::model::{SearchQuery, normalized_search};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PublicIndexHit {
    pub(crate) title: String,
    pub(crate) origin: Option<String>,
    pub(crate) seeders: Option<u32>,
    pub(crate) exact_title_match: bool,
}

pub(super) fn clean_label(value: &str, max_chars: usize) -> Option<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > max_chars
        || value.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        || value.contains("://")
        || value.to_ascii_lowercase().contains("magnet:?")
    {
        return None;
    }
    Some(value.to_owned())
}

pub(super) fn match_public_title(title: &str, query: &TorrentSearchQuery) -> Option<bool> {
    let indexed = normalized_search(title);
    for value in [
        query.artist.as_deref(),
        query.album.as_deref(),
        query.track.as_deref(),
        query.edition.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|value| !value.is_empty())
    {
        if !SearchQuery::parse(value)?.matches_index(&indexed) {
            return None;
        }
    }
    if let Some(year) = query.year
        && !indexed
            .split_whitespace()
            .any(|term| term == year.to_string())
    {
        return None;
    }
    Some(
        query
            .track
            .as_deref()
            .or(query.album.as_deref())
            .or(query.artist.as_deref())
            .is_some_and(|subject| {
                let needle = normalized_search(subject);
                !needle.is_empty() && indexed == needle
            }),
    )
}
