use std::path::Path;

pub(super) fn display_title<'a>(
    tag: &'a str,
    file: Option<&'a Path>,
    fallback: &'a str,
) -> &'a str {
    if !tag.trim().is_empty() {
        return tag;
    }
    file.and_then(Path::file_stem)
        .and_then(|name| name.to_str())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(fallback)
}

pub(super) fn caption(
    year: Option<u32>,
    edition: Option<&str>,
    rating: Option<&str>,
    duration: Option<String>,
) -> Option<String> {
    let mut fields = Vec::with_capacity(4);
    fields.extend(year.filter(|year| *year > 0).map(|year| year.to_string()));
    for value in [edition, rating].into_iter().flatten().map(str::trim) {
        if !value.is_empty() && !fields.iter().any(|field| field.eq_ignore_ascii_case(value)) {
            fields.push(value.to_owned());
        }
    }
    fields.extend(duration);
    (!fields.is_empty()).then(|| fields.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_tags_never_expose_the_folder_or_invent_a_title() {
        let file = Some(Path::new("private/Artist/01 Recording.flac"));
        assert_eq!(display_title("Displayed", file, "Track"), "Displayed");
        assert_eq!(display_title("  ", file, "Track"), "01 Recording");
        assert_eq!(display_title("", None, "Track"), "Track");
    }

    #[test]
    fn track_caption_preserves_known_edition_and_skips_missing_or_duplicate_facts() {
        assert_eq!(caption(Some(0), Some(" "), None, None), None);
        assert_eq!(
            caption(
                Some(2024),
                Some("Remaster"),
                Some("Explicit"),
                Some("3:20".into())
            )
            .as_deref(),
            Some("2024 · Remaster · Explicit · 3:20")
        );
        assert_eq!(
            caption(None, Some("explicit"), Some("Explicit"), None).as_deref(),
            Some("explicit")
        );
    }
}
