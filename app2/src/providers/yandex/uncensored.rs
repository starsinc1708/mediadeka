use crate::model::reference::{yandex_track_id, yandex_valid_track_id};

const VERIFIED_TRACKS: &[(&str, &str)] = &[];

fn track_pairs() -> &'static [(&'static str, &'static str)] {
    #[cfg(all(test, windows))]
    if super::test_server::endpoint("").is_some() {
        return &[("149360077", "149665384")];
    }

    VERIFIED_TRACKS
}

pub(crate) fn uncensored_track_id(id: &str) -> Option<&'static str> {
    if !yandex_valid_track_id(id) {
        return None;
    }
    let id = yandex_track_id(id);
    track_pairs()
        .iter()
        .find_map(|&(original, replacement)| (original == id).then_some(replacement))
}

pub(super) fn is_uncensored_track_id(id: &str) -> bool {
    track_pairs()
        .iter()
        .any(|&(_, replacement)| replacement == id)
}
