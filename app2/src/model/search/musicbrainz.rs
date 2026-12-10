use super::super::{ObjectKind, PublicLink, valid_mbid};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MbidProblem {
    Invalid,
    NeedsType,
}

pub(crate) fn musicbrainz_query(
    kind: ObjectKind,
    value: &str,
) -> Option<Result<PublicLink, MbidProblem>> {
    let value = value.trim();
    if let Some(path) = value
        .strip_prefix("https://musicbrainz.org/")
        .or_else(|| value.strip_prefix("https://www.musicbrainz.org/"))
    {
        let (namespace, id) = path.split_once('/')?;
        let id = id.strip_suffix('/').unwrap_or(id);
        if matches!(
            namespace,
            "artist" | "recording" | "release" | "release-group"
        ) && valid_mbid(id)
        {
            return Some(typed_link(namespace, id));
        }
        return None;
    }
    let (typed, id) = match value.split_once(':') {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("mbid") => {
            match rest.trim().split_once(':') {
                Some((namespace, id)) => (Some(namespace.trim()), id.trim()),
                None => (None, rest.trim()),
            }
        }
        _ if valid_mbid(value) => (None, value),
        _ => return None,
    };
    if !valid_mbid(id) {
        return Some(Err(MbidProblem::Invalid));
    }
    let fallback = match kind {
        ObjectKind::Artist => Some("artist"),
        ObjectKind::Track => Some("recording"),
        _ => None,
    };
    let Some(namespace) = typed.or(fallback) else {
        return Some(Err(MbidProblem::NeedsType));
    };
    Some(typed_link(namespace, id))
}

fn typed_link(namespace: &str, id: &str) -> Result<PublicLink, MbidProblem> {
    let (namespace, kind) = match namespace.to_ascii_lowercase().as_str() {
        "artist" => ("artist", ObjectKind::Artist),
        "recording" => ("recording", ObjectKind::Track),
        "release" => ("release", ObjectKind::Album),
        "release-group" => ("release-group", ObjectKind::Album),
        _ => return Err(MbidProblem::Invalid),
    };
    let id = id.to_ascii_lowercase();
    Ok(PublicLink {
        platform: "musicbrainz".into(),
        kind,
        url: format!("https://musicbrainz.org/{namespace}/{id}"),
        id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "78E2F8C0-1CC7-4ABB-96CC-C882D12F9DEA";

    #[test]
    fn musicbrainz_exact_input_does_not_guess_an_album_namespace() {
        assert_eq!(
            musicbrainz_query(ObjectKind::Album, ID),
            Some(Err(MbidProblem::NeedsType))
        );
        assert_eq!(
            musicbrainz_query(ObjectKind::Playlist, ID),
            Some(Err(MbidProblem::NeedsType))
        );
        for (input, path, kind) in [
            (ID.to_owned(), "recording", ObjectKind::Track),
            (format!("MbId:ArTiSt:{ID}"), "artist", ObjectKind::Artist),
            (format!("mbid:release:{ID}"), "release", ObjectKind::Album),
            (
                format!("mbid:release-group:{ID}"),
                "release-group",
                ObjectKind::Album,
            ),
        ] {
            let link = musicbrainz_query(ObjectKind::Track, &input)
                .unwrap()
                .unwrap();
            assert_eq!(link.kind, kind);
            assert_eq!(link.id, ID.to_ascii_lowercase());
            assert_eq!(
                link.url,
                format!("https://musicbrainz.org/{path}/{}", link.id)
            );
        }
    }

    #[test]
    fn public_musicbrainz_address_and_typed_id_share_the_same_cache_key() {
        let typed = musicbrainz_query(ObjectKind::Track, &format!("mbid:release:{ID}"));
        let url = musicbrainz_query(
            ObjectKind::Track,
            &format!("https://www.musicbrainz.org/release/{ID}/"),
        );
        assert_eq!(typed, url);
        assert!(
            musicbrainz_query(
                ObjectKind::Track,
                &format!("https://musicbrainz.org/release/{ID}?ignored")
            )
            .is_none()
        );
        assert!(
            musicbrainz_query(
                ObjectKind::Track,
                &format!("https://musicbrainz.org.example/release/{ID}")
            )
            .is_none()
        );
    }

    #[test]
    fn known_musicbrainz_syntax_is_separate_from_text_and_does_not_forward_unknown_fields() {
        for query in [
            "Овсянкин",
            "Artist: Song",
            "1979",
            "track foo",
            "https://musicbrainz.org/artist/help",
            "https://musicbrainz.org/other",
        ] {
            assert_eq!(musicbrainz_query(ObjectKind::Track, query), None);
        }
        for query in ["mbid:", "mbid:recording:no-id", "mbid:album:bad"] {
            assert_eq!(
                musicbrainz_query(ObjectKind::Track, query),
                Some(Err(MbidProblem::Invalid))
            );
        }
        for prefix in ["mbid:album:", "mbid:track:", "mbid:release:"] {
            let query = format!("{prefix}{ID}/outside");
            assert_eq!(
                musicbrainz_query(ObjectKind::Track, &query),
                Some(Err(MbidProblem::Invalid))
            );
        }
    }
}
