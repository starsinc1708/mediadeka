use std::collections::{BTreeMap, BTreeSet};

pub(super) struct RecordingMatch {
    ordinal: usize,
    pub(super) direct: bool,
    pub(super) aliases: Vec<String>,
}

pub(super) type RecordingMatches = BTreeMap<String, RecordingMatch>;

pub(super) fn insert_match(
    tracks: &mut RecordingMatches,
    id: String,
    ordinal: usize,
    direct: bool,
) -> &mut RecordingMatch {
    let source = tracks.entry(id).or_insert_with(|| RecordingMatch {
        ordinal,
        direct,
        aliases: Vec::new(),
    });
    source.ordinal = source.ordinal.min(ordinal);
    source.direct |= direct;
    source
}

pub(super) fn distinct_recordings(
    tracks: RecordingMatches,
    membership_id: impl Fn(&str) -> String,
) -> Vec<(String, RecordingMatch)> {
    let mut tracks: Vec<_> = tracks.into_iter().collect();
    tracks.sort_by_key(|(_, source)| (!source.direct, source.aliases.is_empty()));
    let mut owners: BTreeMap<String, Option<usize>> = BTreeMap::new();
    let mut result: Vec<(String, RecordingMatch)> = Vec::new();
    for (id, mut source) in tracks {
        let keys: Vec<_> = std::iter::once(&id)
            .chain(&source.aliases)
            .map(|key| membership_id(key))
            .collect();
        let mut existing = keys.iter().filter_map(|key| owners.get(key)).copied();
        let owner = match existing.next() {
            None => {
                let index = result.len();
                result.push((id, source));
                Some(index)
            }
            Some(Some(index)) if existing.all(|owner| owner == Some(index)) => {
                let (representative, matched) = &mut result[index];
                matched.ordinal = matched.ordinal.min(source.ordinal);
                if id != *representative {
                    source.aliases.push(id);
                }
                matched.aliases.extend(source.aliases);
                Some(index)
            }
            _ => None,
        };
        for key in keys {
            owners.entry(key).or_insert(owner);
        }
    }
    for (id, matched) in &mut result {
        matched.aliases.retain(|key| key != id);
        matched.aliases.sort_unstable();
        matched.aliases.dedup();
    }
    result.sort_by_key(|(_, source)| source.ordinal);
    result
}

pub(super) fn is_present(
    present: &BTreeSet<String>,
    track: &str,
    aliases: &[String],
    membership_id: impl Fn(&str) -> String,
) -> bool {
    std::iter::once(track)
        .chain(aliases.iter().map(String::as_str))
        .any(|id| present.contains(&membership_id(id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambiguous_link_does_not_merge_independent_direct_candidates() {
        let mut tracks = RecordingMatches::new();
        insert_match(&mut tracks, "alpha".into(), 1, true);
        insert_match(&mut tracks, "zulu".into(), 0, true);
        insert_match(&mut tracks, "link".into(), 2, false)
            .aliases
            .extend(["alpha".into(), "zulu".into()]);
        let distinct = distinct_recordings(tracks, str::to_owned);
        assert_eq!(
            distinct
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["zulu", "alpha"]
        );
        assert!(distinct.iter().all(|(_, source)| source.aliases.is_empty()));
    }

    #[test]
    fn source_order_and_aliases_survive_partial_failure_and_fresh_membership() {
        let mut tracks = RecordingMatches::new();
        insert_match(&mut tracks, "zulu".into(), 0, false);
        insert_match(&mut tracks, "b-side".into(), 1, true);
        insert_match(&mut tracks, "released".into(), 2, true)
            .aliases
            .push("bridge".into());
        insert_match(&mut tracks, "bridge".into(), 3, false)
            .aliases
            .push("zulu".into());
        insert_match(&mut tracks, "encore".into(), 4, true);
        insert_match(&mut tracks, "b-side".into(), 5, true);
        let plan = distinct_recordings(tracks, str::to_owned);
        let pending = |present: &BTreeSet<String>| -> Vec<&str> {
            plan.iter()
                .filter(|(id, item)| !is_present(present, id, &item.aliases, str::to_owned))
                .map(|(id, _)| id.as_str())
                .collect()
        };
        assert_eq!(pending(&BTreeSet::new()), ["released", "b-side", "encore"]);
        let mut remote = BTreeSet::from(["zulu".to_owned()]);
        let mut attempts = Vec::new();
        for id in pending(&remote) {
            attempts.push(id);
            if id != "b-side" {
                remote.insert(id.to_owned());
            }
        }
        assert_eq!(attempts, ["b-side", "encore"]);
        assert_eq!(pending(&remote), ["b-side"]);
        remote.insert("b-side".into());
        assert!(pending(&remote).is_empty());
    }
}
