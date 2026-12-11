use std::cmp::{Ordering, Reverse};

use crate::model::{SearchQuery, normalized_search};

use super::{TorrentSearchHit, TorrentSearchQuery};

struct FieldQuery {
    text: String,
    tokens: SearchQuery,
}

impl FieldQuery {
    fn new(raw: Option<&str>) -> Option<Self> {
        let raw = raw?;
        Some(Self {
            text: normalized_search(raw),
            tokens: SearchQuery::parse(raw)?,
        })
    }

    fn relevance(&self, value: &str) -> u8 {
        if value == self.text {
            return 3;
        }
        if self.tokens.matches_index(value) {
            return 2;
        }
        u8::from(value.contains(&self.text))
    }
}

struct Relevance {
    fields: [Option<FieldQuery>; 4],
    year: Option<u16>,
}

impl Relevance {
    fn new(query: &TorrentSearchQuery) -> Self {
        Self {
            fields: [
                FieldQuery::new(query.track.as_deref()),
                FieldQuery::new(query.album.as_deref()),
                FieldQuery::new(query.artist.as_deref()),
                FieldQuery::new(query.edition.as_deref()),
            ],
            year: query.year,
        }
    }

    fn rank(&self, names: &[String; 4], release_year: Option<u16>) -> [u8; 8] {
        let mut rank = [0; 8];
        for (index, (field, name)) in self.fields.iter().zip(names).enumerate() {
            if let Some(field) = field {
                let score = usize::from(field.relevance(name));
                if score > 0 {
                    rank[3 - score] += 1;
                }
                rank[4 + index] = score as u8;
            }
        }
        rank[3] = u8::from(self.year.is_some() && self.year == release_year);
        rank
    }
}

struct Ranked {
    hit: TorrentSearchHit,
    rank: [u8; 8],
    format_rank: u8,
    names: [String; 4],
}

impl Ranked {
    fn new(hit: TorrentSearchHit, query: &Relevance) -> Self {
        let names = [
            normalized_search(hit.track.as_deref().unwrap_or_default()),
            normalized_search(hit.album.as_deref().unwrap_or_default()),
            normalized_search(&hit.artist),
            normalized_search(hit.edition.as_deref().unwrap_or_default()),
        ];
        let rank = query.rank(&names, hit.year);
        let format_rank = hit
            .declared_formats
            .iter()
            .map(|format| match format {
                Some(format) if format.lossless_container() => 2,
                None => 1,
                Some(_) => 0,
            })
            .min()
            .unwrap_or(1);
        Self {
            hit,
            rank,
            format_rank,
            names,
        }
    }

    fn compare(&self, other: &Self) -> Ordering {
        let [track, album, artist, edition] = &self.names;
        let [other_track, other_album, other_artist, other_edition] = &other.names;
        Reverse(self.rank)
            .cmp(&Reverse(other.rank))
            .then_with(|| other.format_rank.cmp(&self.format_rank))
            .then_with(|| {
                (artist, album, self.hit.year, edition, track).cmp(&(
                    other_artist,
                    other_album,
                    other.hit.year,
                    other_edition,
                    other_track,
                ))
            })
            .then_with(|| compare_exact(&self.hit, &other.hit))
    }
}

fn compare_exact(left: &TorrentSearchHit, right: &TorrentSearchHit) -> Ordering {
    (&left.catalog_pin, &left.source_id, &left.file_indices)
        .cmp(&(&right.catalog_pin, &right.source_id, &right.file_indices))
        .then_with(|| {
            (
                &left.artist,
                &left.album,
                left.year,
                &left.edition,
                &left.track,
                &left.title,
                &left.authority,
                left.size_bytes,
                &left.declared_formats,
            )
                .cmp(&(
                    &right.artist,
                    &right.album,
                    right.year,
                    &right.edition,
                    &right.track,
                    &right.title,
                    &right.authority,
                    right.size_bytes,
                    &right.declared_formats,
                ))
        })
}

pub(super) fn rank_candidates(
    matches: Vec<TorrentSearchHit>,
    query: &TorrentSearchQuery,
) -> Vec<TorrentSearchHit> {
    let query = Relevance::new(query);
    let mut ranked: Vec<_> = matches
        .into_iter()
        .map(|hit| Ranked::new(hit, &query))
        .collect();
    ranked.sort_unstable_by(Ranked::compare);
    ranked.dedup_by(|left, right| compare_exact(&left.hit, &right.hit).is_eq());
    ranked.into_iter().map(|ranked| ranked.hit).collect()
}

pub(in crate::acquisition::sources) fn rank_network_matches<T>(
    matches: Vec<(T, TorrentSearchHit)>,
    query: &TorrentSearchQuery,
    limit: usize,
    compare_origin: impl Fn(&T, &T) -> Ordering,
) -> Vec<(T, TorrentSearchHit)> {
    let query = Relevance::new(query);
    let mut ranked: Vec<_> = matches
        .into_iter()
        .map(|(origin, hit)| (origin, Ranked::new(hit, &query)))
        .collect();
    ranked.sort_unstable_by(|(left_origin, left), (right_origin, right)| {
        left.compare(right)
            .then_with(|| compare_origin(left_origin, right_origin))
    });
    ranked
        .into_iter()
        .take(limit)
        .map(|(origin, ranked)| (origin, ranked.hit))
        .collect()
}

#[cfg(test)]
mod tests;
