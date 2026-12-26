use super::{
    CatalogDetail, CatalogError, CatalogHit, CatalogResult, CatalogSource, ObjectKind, PublicLink,
    cache, norm_title, rank,
};
use crate::music::links::{deezer_catalog, itunes_catalog};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Shelf {
    Top,
    Similar,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Discovery {
    pub(crate) top: Option<(String, i64)>,
    pub(crate) similar: Option<&'static str>,
    pub(crate) top_error: Option<CatalogError>,
    pub(crate) similar_error: Option<CatalogError>,
}

fn address(item: &CatalogHit, source: CatalogSource) -> Option<&PublicLink> {
    let mut links = std::iter::once(&item.link)
        .chain(&item.sources)
        .filter(|link| {
            link.kind == item.link.kind && CatalogSource::from_link(link) == Some(source)
        });
    let first = links.next()?;
    links.all(|link| link.id == first.id).then_some(first)
}

pub(super) fn artist(page: &mut CatalogDetail, market: &str, stop: &AtomicBool) {
    refresh_shelf(page, Shelf::Similar, market, stop);
    if stop.load(Ordering::Acquire) {
        return;
    }
    if page.item.artwork.is_none()
        && let Some(link) = address(&page.item, CatalogSource::Deezer)
        && let Ok(rows) = cache::search(
            CatalogSource::Deezer,
            ObjectKind::Artist,
            &page.item.title,
            market,
            stop,
        )
        && let Some(found) = rows.iter().find(|row| row.link.same_address(link))
    {
        page.item.artwork = found.artwork.clone();
    }
    if let Some(link) = address(&page.item, CatalogSource::ITunes)
        && let Ok(albums) = itunes_catalog::artist_albums(&link.id, market, stop)
    {
        for album in albums {
            if let Some(row) = page
                .related
                .iter_mut()
                .find(|row| row.link.same_address(&album.link))
            {
                row.artwork = row.artwork.take().or(album.artwork);
                row.year = row.year.or(album.year);
                row.release_kind = row.release_kind.or(album.release_kind);
            } else if page.related.len() < super::pages::DETAIL_LIMIT {
                page.related.push(album);
            }
        }
    }
}

fn tracks(page: &CatalogDetail, market: &str, stop: &AtomicBool) -> CatalogResult<Vec<CatalogHit>> {
    if let Some(link) = address(&page.item, CatalogSource::ITunes) {
        return itunes_catalog::artist_tracks(&link.id, market, stop);
    }
    let seed = norm_title(&page.item.title);
    if seed.chars().count() < 3 {
        return Ok(Vec::new());
    }
    let artists = cache::search(
        CatalogSource::ITunes,
        ObjectKind::Artist,
        &page.item.title,
        market,
        stop,
    )?;
    let mut matches = artists.iter().filter(|a| norm_title(&a.title) == seed);
    let Some(artist) = matches.next() else {
        return Ok(Vec::new());
    };
    if matches.next().is_some() {
        return Ok(Vec::new());
    }
    let hits = itunes_catalog::artist_tracks(&artist.link.id, market, stop)?;
    if !hits.iter().any(|hit| {
        hit.album.as_ref().is_some_and(|album| {
            page.related.iter().any(|row| {
                row.link.kind == ObjectKind::Album
                    && !album.trim().is_empty()
                    && norm_title(album) == norm_title(&row.title)
            })
        })
    }) {
        return Ok(Vec::new());
    }
    Ok(hits)
}

fn top(page: &mut CatalogDetail, market: &str, stop: &AtomicBool) {
    if page.item.link.kind != ObjectKind::Artist {
        return;
    }
    let result = address(&page.item, CatalogSource::Deezer).map_or_else(
        || Ok(Vec::new()),
        |link| deezer_catalog::top_tracks(link, stop),
    );
    apply_top(page, market, result);
    if !stop.load(Ordering::Acquire)
        && !page
            .related
            .iter()
            .any(|r| r.link.kind == ObjectKind::Track)
    {
        let (rows, error) = unpack(tracks(page, market, stop), CatalogSource::ITunes);
        if error.is_some() {
            page.item.discovery.get_or_insert_default().top_error = error;
        }
        replace(page, ObjectKind::Track, rows);
    }
}

fn apply_top(page: &mut CatalogDetail, market: &str, result: CatalogResult<Vec<CatalogHit>>) {
    let (rows, error) = unpack(result, CatalogSource::Deezer);
    page.item.discovery.get_or_insert_default().top_error = error;
    if !rows.is_empty() {
        replace(page, ObjectKind::Track, rows);
        page.item.discovery.get_or_insert_default().top =
            Some((market.to_owned(), crate::music::likes::timestamp_ms()));
    }
}

fn unpack(
    result: CatalogResult<Vec<CatalogHit>>,
    source: CatalogSource,
) -> (Vec<CatalogHit>, Option<CatalogError>) {
    match result {
        Ok(rows) => (
            rows.into_iter()
                .filter_map(|row| rank::clean(row, source))
                .collect(),
            None,
        ),
        Err(error) => (Vec::new(), Some(error)),
    }
}

fn replace(page: &mut CatalogDetail, kind: ObjectKind, rows: Vec<CatalogHit>) {
    if !rows.is_empty() {
        page.related.retain(|row| row.link.kind != kind);
        page.related.extend(rows);
    }
}

pub(crate) fn retry_shelf(page: &mut CatalogDetail, shelf: Shelf, market: &str, stop: &AtomicBool) {
    if shelf == Shelf::Similar
        && let Some(link) = address(&page.item, CatalogSource::MusicBrainz)
    {
        cache::forget_similar(link);
    }
    let market = super::region_key(market);
    refresh_shelf(page, shelf, &market, stop);
    if !stop.load(Ordering::Acquire) && shelf == Shelf::Similar {
        super::attach_canonical(
            page.related
                .iter_mut()
                .filter(|hit| hit.link.kind == ObjectKind::Artist),
            &market,
        );
    }
}

pub(super) fn refresh_shelf(
    page: &mut CatalogDetail,
    shelf: Shelf,
    market: &str,
    stop: &AtomicBool,
) {
    if stop.load(Ordering::Acquire) {
        return;
    }
    if shelf == Shelf::Top {
        return top(page, market, stop);
    }
    let kind = page.item.link.kind;
    if !matches!(kind, ObjectKind::Artist | ObjectKind::Track) {
        return;
    }
    let mut source = "ListenBrainz";
    let (mut rows, mut error) = address(&page.item, CatalogSource::MusicBrainz)
        .map(|link| {
            unpack(
                cache::similar(link, market, stop),
                CatalogSource::MusicBrainz,
            )
        })
        .unwrap_or_default();
    if rows.is_empty()
        && kind == ObjectKind::Artist
        && !stop.load(Ordering::Acquire)
        && let Some(link) = address(&page.item, CatalogSource::Deezer)
    {
        let (mut others, other_error) = unpack(
            deezer_catalog::related_artists(&link.id, stop),
            CatalogSource::Deezer,
        );
        others.retain(|row| row.link.id != link.id);
        others.truncate(8);
        rows = others;
        source = "Deezer";
        error = other_error.or(error);
    }
    if !rows.is_empty() {
        replace(page, kind, rows);
        page.item.discovery.get_or_insert_default().similar = Some(source);
        error = None;
    }
    page.item.discovery.get_or_insert_default().similar_error = error;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_denied_or_empty_top_never_promotes_search_results() {
        let hit = |url: &str| CatalogHit::new(crate::model::public_link(url).unwrap(), "V".into());
        let mut page = CatalogDetail {
            item: hit("https://www.deezer.com/artist/65"),
            related: vec![hit("https://music.apple.com/us/song/99")],
            partial: false,
        };
        for result in [
            Err(CatalogError::CredentialRequired),
            Err(CatalogError::Temporary(std::time::Duration::from_secs(60))),
            Ok(Vec::new()),
        ] {
            apply_top(&mut page, "US", result);
            assert!(page.item.discovery.as_ref().unwrap().top.is_none());
            assert_eq!(page.related[0].link.id, "99");
        }
        apply_top(
            &mut page,
            "US",
            Ok(vec![hit("https://www.deezer.com/track/1")]),
        );
        let stamp = page.item.discovery.as_ref().unwrap().top.clone().unwrap();
        assert_eq!(stamp.0, "US");
        apply_top(&mut page, "US", Err(CatalogError::Unavailable));
        assert_eq!(
            page.item.discovery.as_ref().unwrap().top.as_ref(),
            Some(&stamp)
        );
        assert_eq!(page.related[0].link.id, "1");
    }

    #[test]
    fn discovery_conflicting_artist_addresses_and_title_collisions_stay_unresolved() {
        let mut artist = CatalogHit::new(
            crate::model::public_link("https://www.deezer.com/artist/65").unwrap(),
            "V".into(),
        );
        assert_eq!(address(&artist, CatalogSource::Deezer).unwrap().id, "65");
        artist
            .sources
            .push(crate::model::public_link("https://www.deezer.com/artist/99").unwrap());
        assert!(address(&artist, CatalogSource::Deezer).is_none());
        let mut seed = CatalogHit::new(
            crate::model::public_link("https://www.deezer.com/track/1").unwrap(),
            "Aria".into(),
        );
        seed.artists.push("Glenn Gould".into());
        seed.year = Some(1955);
        let mut other = seed.clone();
        other.year = Some(1981);
        assert!(!super::super::cover_matches(&seed, &other));
        other.year = seed.year;
        other.artists = vec!["Someone else".into()];
        assert!(!super::super::cover_matches(&seed, &other));
    }
}
