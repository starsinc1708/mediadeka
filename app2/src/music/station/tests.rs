use serde_json::json;

use super::*;

fn feed(batch: &str, ids: &[&str]) -> Feed {
    Feed {
        tracks: ids
            .iter()
            .map(|id| {
                serde_json::from_value(json!({"id": id, "title": id, "artist": "Fixture"})).unwrap()
            })
            .collect(),
        rotor: Some(Rotor {
            session_id: "rotation".into(),
            batch_id: batch.into(),
        }),
    }
}

#[test]
fn empty_filtered_station_retries_once_with_omitted_ids_and_keeps_retry_batch() {
    let filter = |tracks: &mut Vec<PlaylistTrack>| {
        let mut omitted = Vec::new();
        tracks.retain(|track| {
            if matches!(track.id.as_str(), "41:1" | "42" | "44") {
                omitted.push(track.id.clone());
                false
            } else {
                true
            }
        });
        omitted
    };
    let recent = ["40".to_owned()];
    let next = filter_feed_with(
        feed("first", &["41:1", "42"]),
        &recent,
        &AtomicBool::new(false),
        filter,
        |session, recent| {
            assert_eq!(session, "rotation");
            assert_eq!(recent, ["40", "41:1", "42"]);
            Ok(feed("retry", &["43", "44", "45"]))
        },
    )
    .unwrap();
    assert_eq!(next.rotor.unwrap().batch_id, "retry");
    assert_eq!(
        next.tracks
            .iter()
            .map(|track| track.id.as_str())
            .collect::<Vec<_>>(),
        ["43", "45"]
    );

    let same = filter_feed_with(
        feed("first", &["41:1", "43"]),
        &recent,
        &AtomicBool::new(false),
        filter,
        |_, _| panic!("a usable station batch does not need another provider read"),
    )
    .unwrap();
    assert_eq!(same.rotor.unwrap().batch_id, "first");
    assert_eq!(same.tracks[0].id, "43");
}
