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
    Artwork,
    Albums,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Discovery {
    pub(crate) top: Option<(String, i64)>,
    pub(crate) similar: Option<&'static str>,
    pub(crate) top_error: Option<CatalogError>,
    pub(crate) similar_error: Option<CatalogError>,
    pub(crate) artwork_error: Option<CatalogError>,
    pub(crate) albums_error: Option<CatalogError>,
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

fn portrait(page: &mut CatalogDetail, market: &str, stop: &AtomicBool) -> CatalogResult<()> {
    if let Some(link) = address(&page.item, CatalogSource::Deezer) {
        let rows = cache::search(
            CatalogSource::Deezer,
            ObjectKind::Artist,
            &page.item.title,
            market,
            stop,
        )?;
        if let Some(found) = rows.iter().find(|row| row.link.same_address(link)) {
            page.item.artwork = found.artwork.clone();
        }
    }
    Ok(())
}

fn merge_albums(page: &mut CatalogDetail, albums: Vec<CatalogHit>) {
    for album in albums {
        if let Some(row) = page.related.iter_mut().find(|row| rank::same(row, &album)) {
            rank::merge(row, album);
        } else if page.related.len() < super::pages::DETAIL_LIMIT {
            page.related.push(album);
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
        let start = page.related.len();
        for row in rows {
            if let Some(existing) = page.related[start..]
                .iter_mut()
                .find(|other| rank::same(other, &row))
            {
                rank::merge(existing, row);
            } else {
                page.related.push(row);
            }
        }
    }
}

impl Shelf {
    pub(crate) fn for_page(page: &CatalogDetail) -> impl Iterator<Item = Self> + '_ {
        let kind = page.item.link.kind;
        [Self::Similar, Self::Top, Self::Artwork, Self::Albums]
            .into_iter()
            .filter(move |shelf| match shelf {
                Self::Similar => {
                    matches!(kind, ObjectKind::Artist | ObjectKind::Track)
                        && (address(&page.item, CatalogSource::MusicBrainz).is_some()
                            || kind == ObjectKind::Artist
                                && address(&page.item, CatalogSource::Deezer).is_some())
                }
                Self::Top => kind == ObjectKind::Artist,
                Self::Artwork => {
                    kind == ObjectKind::Album
                        || page.item.artwork.is_none()
                            && (kind == ObjectKind::Track
                                || kind == ObjectKind::Artist
                                    && address(&page.item, CatalogSource::Deezer).is_some())
                }
                Self::Albums => {
                    kind == ObjectKind::Artist
                        && address(&page.item, CatalogSource::ITunes).is_some()
                }
            })
    }

    pub(crate) fn input(self, page: &CatalogDetail) -> CatalogDetail {
        let related = match self {
            Self::Top => page
                .related
                .iter()
                .filter(|row| matches!(row.link.kind, ObjectKind::Album | ObjectKind::Track))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        CatalogDetail {
            item: page.item.clone(),
            related,
            partial: page.partial,
        }
    }

    pub(crate) fn load(self, page: &mut CatalogDetail, force: bool, stop: &AtomicBool) {
        if stop.load(Ordering::Acquire) {
            return;
        }
        let market = super::region_key(&crate::model::region());
        match self {
            Self::Top => top(page, &market, stop),
            Self::Similar => {
                if force && let Some(link) = address(&page.item, CatalogSource::MusicBrainz) {
                    cache::forget_similar(link);
                }
                similar(page, &market, stop);
                if !stop.load(Ordering::Acquire) {
                    super::attach_canonical(
                        page.related
                            .iter_mut()
                            .filter(|hit| hit.link.kind == ObjectKind::Artist),
                        &market,
                    );
                }
            }
            Self::Albums => {
                page.item.discovery.get_or_insert_default().albums_error = None;
                if let Some(link) = address(&page.item, CatalogSource::ITunes) {
                    match itunes_catalog::artist_albums(&link.id, &market, stop) {
                        Ok(albums) => page.related = albums,
                        Err(error) => {
                            page.item.discovery.get_or_insert_default().albums_error = Some(error)
                        }
                    }
                }
                if !stop.load(Ordering::Acquire) {
                    super::attach_canonical(page.related.iter_mut(), &market);
                }
            }
            Self::Artwork => {
                let result = if page.item.link.kind == ObjectKind::Artist {
                    portrait(page, &market, stop)
                } else {
                    super::enrich_cover(page, &market, stop)
                };
                page.item.discovery.get_or_insert_default().artwork_error = result.err();
            }
        }
    }

    pub(crate) fn apply(self, current: &mut CatalogDetail, result: Option<CatalogDetail>) {
        let Some(mut page) = result else {
            let error = Some(CatalogError::Temporary(std::time::Duration::from_secs(1)));
            match self {
                Self::Top => current.item.discovery.get_or_insert_default().top_error = error,
                Self::Similar => {
                    current.item.discovery.get_or_insert_default().similar_error = error
                }
                Self::Artwork => {
                    current.item.discovery.get_or_insert_default().artwork_error = error
                }
                Self::Albums => current.item.discovery.get_or_insert_default().albums_error = error,
            }
            return;
        };
        if !current.item.link.same_address(&page.item.link) {
            return;
        }
        let kind = match self {
            Self::Artwork => {
                current.item.discovery.get_or_insert_default().artwork_error =
                    page.item.discovery.and_then(|d| d.artwork_error);
                if let Some(artwork) = page.item.artwork {
                    if current.item.link.kind == ObjectKind::Album {
                        for row in &mut current.related {
                            if row.link.kind == ObjectKind::Track && row.artwork.is_none() {
                                row.artwork = Some(artwork.clone());
                            }
                        }
                    }
                    current.item.artwork = Some(artwork);
                }
                return;
            }
            Self::Albums => {
                current.item.discovery.get_or_insert_default().albums_error =
                    page.item.discovery.and_then(|d| d.albums_error);
                merge_albums(current, page.related);
                return;
            }
            Self::Top => {
                let source = page.item.discovery.take().unwrap_or_default();
                let target = current.item.discovery.get_or_insert_default();
                target.top = source.top;
                target.top_error = source.top_error;
                ObjectKind::Track
            }
            Self::Similar => {
                let source = page.item.discovery.take().unwrap_or_default();
                let target = current.item.discovery.get_or_insert_default();
                target.similar = source.similar;
                target.similar_error = source.similar_error;
                page.item.link.kind
            }
        };
        page.related.retain(|row| row.link.kind == kind);
        replace(current, kind, page.related);
    }
}

fn similar(page: &mut CatalogDetail, market: &str, stop: &AtomicBool) {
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
    fn discovery_out_of_order_updates_and_retry_keep_other_shelves() {
        let hit =
            |url: &str| CatalogHit::new(crate::model::public_link(url).unwrap(), "Artist".into());
        let mut current = CatalogDetail {
            item: hit("https://www.deezer.com/artist/65"),
            related: Vec::new(),
            partial: false,
        };
        let mut similar = Shelf::Similar.input(&current);
        let mut cover = Shelf::Artwork.input(&current);
        let mut retry = Shelf::Top.input(&current);
        similar.related.push(hit("https://www.deezer.com/artist/7"));
        similar.item.discovery.get_or_insert_default().similar = Some("Deezer");
        cover.item.artwork = Some("https://cdn-images.dzcdn.net/a.jpg".into());
        Shelf::Similar.apply(&mut current, Some(similar));
        Shelf::Top.apply(&mut current, None);
        assert!(matches!(
            current.item.discovery.as_ref().unwrap().top_error,
            Some(CatalogError::Temporary(_))
        ));
        Shelf::Artwork.apply(&mut current, Some(cover));
        apply_top(
            &mut retry,
            "US",
            Ok(vec![hit("https://www.deezer.com/track/1")]),
        );
        Shelf::Top.apply(&mut current, Some(retry));
        let state = current.item.discovery.as_ref().unwrap();
        assert_eq!(state.similar, Some("Deezer"));
        assert!(state.top_error.is_none());
        assert_eq!(current.item.artwork_source(), Some("Deezer"));
        assert_eq!(current.related.len(), 2);
        assert_eq!(current.related[0].link.id, "7");
        assert_eq!(current.related[1].link.id, "1");
        assert!(!current.partial);
    }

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
