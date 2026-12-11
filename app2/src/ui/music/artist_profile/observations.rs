use std::{
    collections::{BTreeSet, HashMap},
    hash::Hash,
};

use crate::providers::ProviderId;

pub(super) type Sources = BTreeSet<ProviderId>;

pub(super) fn values<'a, K: Eq + Hash>(
    rows: impl IntoIterator<Item = (ProviderId, &'a str)>,
    key: impl Fn(&'a str) -> K,
) -> Vec<(&'a str, Sources)> {
    let mut positions = HashMap::new();
    let mut values: Vec<(&str, Sources)> = Vec::new();
    for (provider, text) in rows {
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let index = *positions.entry(key(text)).or_insert_with(|| {
            values.push((text, Sources::new()));
            values.len() - 1
        });
        values[index].1.insert(provider);
    }
    values
}

pub(super) fn by_sources(values: Vec<(&str, Sources)>) -> Vec<(Sources, Vec<&str>)> {
    let mut groups: Vec<(Sources, Vec<&str>)> = Vec::new();
    for (value, sources) in values {
        if let Some((_, group)) = groups.iter_mut().find(|(existing, _)| existing == &sources) {
            group.push(value);
        } else {
            groups.push((sources, vec![value]));
        }
    }
    groups
}

pub(super) fn source_label(sources: &Sources) -> String {
    sources
        .iter()
        .map(|p| p.display_name())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::normalized;
    use ProviderId::{Jellyfin, Spotify};

    #[test]
    fn overlapping_artist_fields_display_once_with_their_actual_sources() {
        let bios = values(
            [
                (Spotify, " Север "),
                (Jellyfin, "Север"),
                (Jellyfin, "  "),
                (Jellyfin, "North"),
            ],
            |text| text,
        );
        let both = Sources::from([Spotify, Jellyfin]);
        assert_eq!(
            bios,
            [
                ("Север", both.clone()),
                ("North", Sources::from([Jellyfin]))
            ]
        );
        assert_eq!(source_label(&both), "Spotify, Jellyfin");
        let genres = by_sources(values(
            [
                (Spotify, "Рок"),
                (Spotify, "Indie"),
                (Spotify, "indie"),
                (Jellyfin, "РОК"),
                (Jellyfin, "Dub"),
                (Jellyfin, "Soul"),
            ],
            normalized,
        ));
        assert_eq!(
            genres,
            [
                (both, vec!["Рок"]),
                (Sources::from([Spotify]), vec!["Indie"]),
                (Sources::from([Jellyfin]), vec!["Dub", "Soul"]),
            ]
        );
    }
}
