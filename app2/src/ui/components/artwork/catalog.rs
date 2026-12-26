use super::{ArtworkEdge, ArtworkImage, http};

pub(super) struct Sizes {
    pub(super) primary: String,
    pub(super) fallback: String,
    fallback_edge: u32,
}

impl Sizes {
    pub(super) fn load(
        &self,
        painted: u32,
        mut fetch: impl FnMut(&str) -> Option<Option<ArtworkImage>>,
    ) -> Option<ArtworkImage> {
        let fits = |art: &ArtworkImage| {
            if art.image.frame_count() == 0 {
                return false;
            }
            let size = art.image.size(0);
            size.width.0.min(size.height.0) >= painted as i32
        };
        if let Some(art) = fetch(&self.primary)?.filter(fits) {
            return Some(art);
        }
        if painted > self.fallback_edge {
            return None;
        }
        fetch(&self.fallback)?.filter(fits)
    }
}

pub(super) fn sizes(url: &str, edge: ArtworkEdge) -> Option<Sizes> {
    if edge.pixels() < 192 || !url.starts_with("https://") || url.contains(['?', '#']) {
        return None;
    }
    let (base, file) = url.rsplit_once('/')?;
    if file == "front-250" && http::archive_source(url) {
        return Some(Sizes {
            primary: format!("{base}/front-500"),
            fallback: url.to_owned(),
            fallback_edge: 250,
        });
    }
    if !file.ends_with(".jpg") {
        return None;
    }
    let parsed = crate::model::parse_https(url, None)?;
    if parsed.as_str() != url {
        return None;
    }
    let host = parsed.host_str()?;
    if host.ends_with(".mzstatic.com")
        && parsed.path().starts_with("/image/thumb/")
        && matches!(
            file,
            "30x30bb.jpg" | "60x60bb.jpg" | "100x100bb.jpg" | "600x600bb.jpg" | "1000x1000bb.jpg"
        )
    {
        let (first, second) = if edge.pixels() > 600 || file == "1000x1000bb.jpg" {
            (1000, 600)
        } else {
            (600, 1000)
        };
        return Some(Sizes {
            primary: format!("{base}/{first}x{first}bb.jpg"),
            fallback: format!("{base}/{second}x{second}bb.jpg"),
            fallback_edge: second,
        });
    }
    if host.ends_with(".dzcdn.net") {
        let mut path = parsed.path_segments()?;
        if path.next()? != "images" || !matches!(path.next()?, "cover" | "artist") {
            return None;
        }
        let hash = path.next()?;
        if hash.len() != 32
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            || path.next()? != file
            || path.next().is_some()
        {
            return None;
        }
        if matches!(
            file.strip_suffix("-000000-80-0-0.jpg")?,
            "56x56" | "250x250" | "500x500" | "1000x1000"
        ) {
            return Some(Sizes {
                primary: format!("{base}/1000x1000-000000-80-0-0.jpg"),
                fallback: format!("{base}/500x500-000000-80-0-0.jpg"),
                fallback_edge: 500,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_cards_share_one_original_across_scales_and_skip_rows() {
        let base = "https://cdn-images.dzcdn.net/images/cover/757870ddc1211505769e2be84d165351";
        let url = format!("{base}/250x250-000000-80-0-0.jpg");
        assert!(sizes(&url, ArtworkEdge::new(40., 1.5)).is_none());
        for (scale, raster) in [(1., 384), (1.5, 512)] {
            let edge = ArtworkEdge::new(340., scale);
            assert_eq!(edge.pixels(), raster);
            let plan = sizes(&url, edge).unwrap();
            assert_eq!(plan.primary, format!("{base}/1000x1000-000000-80-0-0.jpg"));
            let mut calls = Vec::new();
            assert!(
                plan.load(340, |url| {
                    calls.push(url.to_owned());
                    Some(None)
                })
                .is_none()
            );
            assert_eq!(calls, [plan.primary.clone(), plan.fallback.clone()]);
            assert!(
                plan.load(340, |url| {
                    assert_eq!(url, plan.primary);
                    None
                })
                .is_none()
            );
        }
    }

    #[test]
    fn apple_changes_only_the_size_of_the_same_public_asset() {
        let url = "https://is1-ssl.mzstatic.com/image/thumb/Music116/v4/a.jpg/100x100bb.jpg";
        let edge = ArtworkEdge::new(340., 1.5);
        assert_eq!(
            sizes(url, edge).unwrap().primary,
            url.replace("100x100", "600x600")
        );
        assert_eq!(
            sizes(url, ArtworkEdge::new(500., 1.5)).unwrap().primary,
            url.replace("100x100", "1000x1000")
        );
        let meteora = "https://is1-ssl.mzstatic.com/image/thumb/Features125/v4/dd/7d/72/dd7d7259-d27f-5b3e-ce64-9e304d2cb40f/dj.rxzrauer.jpg/100x100bb.jpg";
        assert_eq!(
            sizes(meteora, edge).unwrap().primary,
            meteora.replace("100x100", "600x600")
        );
        assert!(sizes(&url.replace("/image/thumb/", "/other/"), edge).is_none());
        assert!(sizes(&url.replace("mzstatic.com", "mzstatic.com.invalid"), edge).is_none());
        assert!(sizes(&format!("{url}?token=1"), edge).is_none());
        assert!(sizes(&url.replace("100x100", "100x50"), edge).is_none());
    }
}
