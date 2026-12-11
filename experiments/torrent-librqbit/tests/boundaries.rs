#[path = "boundaries/fixture.rs"]
mod fixture;

use fixture::{AUDIO, Fixture, SOURCE, metainfo, receipt};
use mediadeka_rqbit_offline_pilot::{OfflinePlan, PlannedFile, review};
use serde_json::json;

#[test]
fn approved_torrent_and_pinned_magnet_validate_offline() {
    let stand = Fixture::new();
    for magnet in [None, Some(stand.magnet.as_str())] {
        let (manifest, pin) = receipt(&stand.manifest(&stand.metainfo, magnet));
        let plan = review(
            &manifest,
            &stand.metainfo,
            &pin,
            SOURCE,
            &[0],
            stand.peer_addr(),
            true,
        )
        .unwrap();
        assert_eq!(
            plan,
            OfflinePlan {
                peer: stand.peer_addr(),
                files: vec![PlannedFile {
                    index: 0,
                    bytes: AUDIO.len() as u64,
                }],
            }
        );
    }
    stand.assert_no_peer_connections();
}

#[test]
fn consent_independent_pin_and_current_rights_are_required_for_a_plan() {
    let stand = Fixture::new();
    let pristine = stand.manifest(&stand.metainfo, None);
    let (manifest, pin) = receipt(&pristine);
    for (trusted_pin, consent) in [("".to_owned(), true), (pin.clone(), false)] {
        assert!(
            review(
                &manifest,
                &stand.metainfo,
                &trusted_pin,
                SOURCE,
                &[0],
                stand.peer_addr(),
                consent,
            )
            .is_err()
        );
    }
    for (field, invalid) in [("redistribution", json!(false)), ("expires_unix", json!(1))] {
        let mut candidate = pristine.clone();
        candidate["entries"][0]["rights"][field] = invalid;
        let (candidate, digest) = receipt(&candidate);
        assert!(
            review(
                &candidate,
                &stand.metainfo,
                &digest,
                SOURCE,
                &[0],
                stand.peer_addr(),
                true,
            )
            .is_err(),
            "independently pinned catalog without current rights: {field}"
        );
    }
    stand.assert_no_peer_connections();
}

#[test]
fn a_different_port_on_the_same_host_does_not_match() {
    let stand = Fixture::new();
    let alternative = stand.alternative.local_addr().unwrap();
    assert_eq!(stand.peer_addr().ip(), alternative.ip());
    assert_ne!(stand.peer_addr().port(), alternative.port());
    let (manifest, pin) = receipt(&stand.manifest(&stand.metainfo, None));
    let error = review(
        &manifest,
        &stand.metainfo,
        &pin,
        SOURCE,
        &[0],
        alternative,
        true,
    )
    .unwrap_err();
    assert!(error.contains("exact peer address and port"), "{error}");
    stand.assert_no_peer_connections();
}

#[test]
fn matching_infohash_does_not_replace_whole_metainfo_pinning() {
    let stand = Fixture::new();
    let announce = format!(
        "http://{}/announce",
        stand.alternative.local_addr().unwrap()
    );
    let envelope_with_tracker = metainfo(Some(&announce));
    assert!(envelope_with_tracker.ends_with(&stand.metainfo[1..]));
    let (manifest, pin) = receipt(&stand.manifest(&stand.metainfo, Some(&stand.magnet)));
    let error = review(
        &manifest,
        &envelope_with_tracker,
        &pin,
        SOURCE,
        &[0],
        stand.peer_addr(),
        true,
    )
    .unwrap_err();
    assert!(
        error.contains("metainfo bytes do not match the approved source"),
        "{error}"
    );
    let (manifest, pin) = receipt(&stand.manifest(&envelope_with_tracker, Some(&stand.magnet)));
    let error = review(
        &manifest,
        &envelope_with_tracker,
        &pin,
        SOURCE,
        &[0],
        stand.peer_addr(),
        true,
    )
    .unwrap_err();
    assert!(
        error.contains("accepts only an info-only metainfo envelope"),
        "{error}"
    );
    stand.assert_no_peer_connections();
}

#[test]
fn magnet_is_only_an_identity_check_for_local_metainfo() {
    let stand = Fixture::new();
    let (manifest, pin) = receipt(&stand.manifest(&stand.metainfo, Some(&stand.magnet)));
    assert!(review(&manifest, &[], &pin, SOURCE, &[0], stand.peer_addr(), true).is_err());
    let wrong = format!("magnet:?xt=urn:btih:{}", "0".repeat(40));
    let extended = format!("{}&dn=tone", stand.magnet);
    for magnet in [&wrong, &extended] {
        let (manifest, pin) = receipt(&stand.manifest(&stand.metainfo, Some(magnet)));
        let error = review(
            &manifest,
            &stand.metainfo,
            &pin,
            SOURCE,
            &[0],
            stand.peer_addr(),
            true,
        )
        .unwrap_err();
        assert!(error.contains("exactly the pinned v1 magnet"), "{error}");
    }
    stand.assert_no_peer_connections();
}
