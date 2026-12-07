use super::model::{ExternalId, ExternalScheme, Title, TitleKind};
use crate::model::normalized;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchEvidence {
    SharedExternalId(ExternalScheme),
    MatchingTitleAndYear,
}

impl MatchEvidence {
    pub fn confidence(self) -> u8 {
        match self {
            Self::SharedExternalId(_) => 100,
            Self::MatchingTitleAndYear => 90,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictReason {
    DifferentKind,
    ConflictingExternalId(ExternalScheme),
    DifferentYear { left: u16, right: u16 },
    TitlesDiffer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TitleMatch {
    SameWork(MatchEvidence),
    Possible(u8),
    Ambiguous,
    Different(ConflictReason),
}

impl TitleMatch {
    pub fn is_same_work(self) -> bool {
        matches!(self, Self::SameWork(_))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TitleKey<'a> {
    pub kind: TitleKind,
    pub name: &'a str,
    pub year: Option<u16>,
    pub external_ids: &'a [ExternalId],
}

impl<'a> TitleKey<'a> {
    pub fn from_title(title: &'a Title) -> Self {
        Self {
            kind: title.kind(),
            name: title.name(),
            year: title.year(),
            external_ids: title.external_ids(),
        }
    }
}

pub fn compare_titles(left: &TitleKey<'_>, right: &TitleKey<'_>) -> TitleMatch {
    if left.kind != right.kind {
        return TitleMatch::Different(ConflictReason::DifferentKind);
    }
    if let Some(scheme) = conflicting_external(left.external_ids, right.external_ids) {
        return TitleMatch::Different(ConflictReason::ConflictingExternalId(scheme));
    }
    if let Some(scheme) = shared_external(left.external_ids, right.external_ids) {
        return TitleMatch::SameWork(MatchEvidence::SharedExternalId(scheme));
    }
    let left_name = normalized(left.name);
    let right_name = normalized(right.name);
    if left_name.is_empty() || right_name.is_empty() {
        return TitleMatch::Ambiguous;
    }
    if left_name != right_name {
        return TitleMatch::Different(ConflictReason::TitlesDiffer);
    }
    match (left.year, right.year) {
        (Some(left), Some(right)) if left == right => {
            TitleMatch::SameWork(MatchEvidence::MatchingTitleAndYear)
        }
        (Some(left), Some(right)) => {
            TitleMatch::Different(ConflictReason::DifferentYear { left, right })
        }
        _ => TitleMatch::Possible(60),
    }
}

fn shared_external(left: &[ExternalId], right: &[ExternalId]) -> Option<ExternalScheme> {
    left.iter().find_map(|id| {
        right
            .iter()
            .any(|other| other.scheme == id.scheme && other.value == id.value)
            .then_some(id.scheme)
    })
}

fn conflicting_external(left: &[ExternalId], right: &[ExternalId]) -> Option<ExternalScheme> {
    for scheme in [
        ExternalScheme::Tmdb,
        ExternalScheme::Tvdb,
        ExternalScheme::Imdb,
    ] {
        let left_values = left
            .iter()
            .filter(|id| id.scheme == scheme)
            .map(|id| id.value.as_str())
            .collect::<Vec<_>>();
        let right_values = right
            .iter()
            .filter(|id| id.scheme == scheme)
            .map(|id| id.value.as_str())
            .collect::<Vec<_>>();
        if left_values.is_empty() || right_values.is_empty() {
            continue;
        }
        if !left_values.iter().any(|value| right_values.contains(value)) {
            return Some(scheme);
        }
    }
    None
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DuplicateResolution {
    pub groups: Vec<Vec<usize>>,
    pub conflicts: Vec<(usize, usize)>,
    pub ambiguous: Vec<(usize, usize)>,
}

pub fn resolve_duplicates(keys: &[TitleKey<'_>]) -> DuplicateResolution {
    let mut resolution = DuplicateResolution::default();
    let mut assigned = vec![false; keys.len()];
    for index in 0..keys.len() {
        if assigned[index] {
            continue;
        }
        let mut group = vec![index];
        for candidate in index + 1..keys.len() {
            if assigned[candidate] {
                continue;
            }
            match compare_titles(&keys[index], &keys[candidate]) {
                TitleMatch::SameWork(_)
                    if group.iter().all(|member| {
                        compare_titles(&keys[*member], &keys[candidate]).is_same_work()
                    }) =>
                {
                    group.push(candidate);
                }
                TitleMatch::SameWork(_) => {}
                TitleMatch::Possible(_) | TitleMatch::Ambiguous => {
                    resolution.ambiguous.push((index, candidate));
                }
                TitleMatch::Different(_) => {
                    resolution.conflicts.push((index, candidate));
                }
            }
        }
        if group.len() > 1 {
            for member in &group {
                assigned[*member] = true;
            }
            resolution.groups.push(group);
        }
    }
    resolution
}

#[derive(Clone, Copy, Debug)]
pub struct EpisodeKey<'a> {
    pub series: TitleKey<'a>,
    pub season_number: u16,
    pub episode_number: u16,
    pub name: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EpisodeMatch {
    Same,
    Different,
    Ambiguous,
}

pub fn compare_episodes(left: &EpisodeKey<'_>, right: &EpisodeKey<'_>) -> EpisodeMatch {
    match compare_titles(&left.series, &right.series) {
        TitleMatch::SameWork(_) => {
            if left.season_number == right.season_number
                && left.episode_number == right.episode_number
            {
                EpisodeMatch::Same
            } else {
                EpisodeMatch::Different
            }
        }
        TitleMatch::Different(_) => EpisodeMatch::Different,
        TitleMatch::Possible(_) | TitleMatch::Ambiguous => EpisodeMatch::Ambiguous,
    }
}
