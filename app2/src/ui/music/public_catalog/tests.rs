use std::{fs, net::TcpListener, thread};

use super::*;
use crate::{
    acquisition::{
        self, ReleaseSelection, preferences::QualityPreference, quality::selection::VersionPolicy,
    },
    model::public_link,
};

fn related_hit(kind: ObjectKind, entity: &str, name: &str) -> CatalogHit {
    let path = match kind {
        ObjectKind::Artist => "artist",
        ObjectKind::Album => "release",
        ObjectKind::Track => "recording",
        _ => unreachable!(),
    };
    CatalogHit::new(
        PublicLink {
            platform: "musicbrainz".into(),
            kind,
            id: entity.into(),
            url: format!("https://musicbrainz.org/{path}/{entity}"),
        },
        name.into(),
    )
}

#[test]
fn original_rejects_conflicting_recordings_with_identical_display_metadata() {
    use crate::storage::native_metadata::parser;
    use lofty::{
        config::WriteOptions,
        tag::{Accessor, ItemKey, Tag, TagExt, TagType},
    };
    let a = "10000000-1111-2222-3333-666666666666";
    let b = "20000000-1111-2222-3333-666666666666";
    let mut row = related_hit(ObjectKind::Track, a, "Amber");
    row.artists.push("Quartz".into());
    row.album = Some("Orbit".into());
    row.year = Some(2026);
    row.disc_track = Some((1, 2));
    row.identities
        .push((IdentityScheme::Isrc, "USABC2600001".into()));
    let request = original(&row).unwrap();
    let mut bytes = std::io::Cursor::new(
        include_bytes!("../../../../tests/torrent_acquisition_chain/one.flac").to_vec(),
    );
    let mut tag = Tag::new(TagType::VorbisComments);
    tag.set_track(2);
    tag.set_disk(1);
    for (key, value) in [
        (ItemKey::TrackTitle, "Amber"),
        (ItemKey::TrackArtist, "Quartz"),
        (ItemKey::AlbumTitle, "Orbit"),
        (ItemKey::ReleaseDate, "2026"),
        (ItemKey::MusicBrainzRecordingId, b),
    ] {
        assert!(tag.insert_text(key, value.into()));
    }
    tag.save_to(&mut bytes, WriteOptions::default()).unwrap();
    bytes.set_position(0);
    let (audio, codec) = parser::probe_reader(bytes, false).unwrap();
    let mut file = parser::extract(&audio, codec);
    assert_eq!(file.recording_mbid.as_deref(), Some(b));
    assert!(!request.accepts_tags(&file));
    file.recording_mbid = None;
    assert!(request.accepts_tags(&file));
    file.recording_mbid = Some(a.into());
    assert!(request.accepts_tags(&file));
    file.track_number = Some(1);
    assert!(!request.accepts_tags(&file));
    file.track_number = Some(2);
    file.isrc = Some("USABC2600002".into());
    assert!(!request.accepts_tags(&file));
    row.identities
        .push((IdentityScheme::RecordingMbid, b.into()));
    assert!(original(&row).is_none());
}

#[test]
fn original_keeps_release_group_release_and_track_slot_distinct() {
    use crate::storage::native_metadata::NativeTrackMetadata;
    let release = "10000000-1111-2222-3333-666666666666";
    let group = "20000000-1111-2222-3333-666666666666";
    let recording = "30000000-1111-2222-3333-666666666666";
    let mut album = related_hit(ObjectKind::Album, release, "Orbit");
    album
        .identities
        .push((IdentityScheme::ReleaseGroupMbid, group.into()));
    let mut request = original(&album).unwrap().with_track_count(2);
    let first = related_hit(ObjectKind::Track, release, "Birch");
    bind_public_identity(&mut request, &first, Some((1, 1))).unwrap();
    let mut row = related_hit(ObjectKind::Track, recording, "Amber");
    row.identities.push((
        IdentityScheme::ReleaseTrackMbid,
        "40000000-1111-2222-3333-666666666666".into(),
    ));
    bind_public_identity(&mut request, &row, Some((1, 2))).unwrap();
    let mut file = NativeTrackMetadata {
        release_mbid: Some(release.into()),
        release_group_mbid: Some(group.into()),
        track_number: Some(2),
        recording_mbid: Some(recording.into()),
        ..Default::default()
    };
    assert!(request.accepts_tags(&file));
    file.release_track_mbid = Some(recording.into());
    assert!(!request.accepts_tags(&file));
    file.release_track_mbid = None;
    file.release_mbid = Some(group.into());
    assert!(!request.accepts_tags(&file));
    file.release_mbid = Some(release.into());
    file.recording_mbid = Some(release.into());
    assert!(!request.accepts_tags(&file));
    file.track_number = Some(1);
    assert!(request.accepts_tags(&file));
    file.disc_number = Some(2);
    assert!(!request.accepts_tags(&file));
    assert!(bind_public_identity(&mut request, &first, Some((1, 1))).is_none());
    let mut group_row = related_hit(ObjectKind::Album, group, "Orbit");
    group_row.link.url = format!("https://musicbrainz.org/release-group/{group}");
    let group_request = original(&group_row).unwrap();
    assert!(group_request.accepts_tags(&file));
    file.release_group_mbid = Some(release.into());
    assert!(!group_request.accepts_tags(&file));
}

#[test]
fn public_relation_identity_uses_address_and_disc_slot_not_title_or_order() {
    let first = related_hit(
        ObjectKind::Track,
        "10000000-1111-2222-3333-666666666666",
        "Same title",
    );
    let mut origin = first.clone();
    origin.disc_track = Some((2, 1));
    let mut other = first;
    other.disc_track = Some((1, 1));
    let same_title = related_hit(
        ObjectKind::Track,
        "20000000-1111-2222-3333-666666666666",
        "Same title",
    );
    let mut detail = CatalogDetail {
        item: related_hit(
            ObjectKind::Album,
            "30000000-1111-2222-3333-666666666666",
            "Album",
        ),
        related: vec![same_title, origin.clone(), other],
        partial: true,
    };
    let key = PublicRelation::from_hit(&origin);
    assert_eq!(key.find(&detail), Some(1));
    detail.related.swap(1, 2);
    assert_eq!(key.find(&detail), Some(2));
    detail.related.push(origin);
    assert!(key.find(&detail).is_none());
    detail.related.truncate(2);
    assert!(key.find(&detail).is_none());
}

struct DeferredPublicDetail;

impl gpui::Global for DeferredPublicDetail {}

pub(super) fn defer_public_detail(cx: &gpui::App) -> bool {
    cx.has_global::<DeferredPublicDetail>()
}

impl MainView {
    pub(in crate::ui) fn render_public_card_for_focus_test(&self, cx: &Context<Self>) -> Div {
        match self.workspace.routes.current() {
            Route::PublicMusic { link } => self.public_music_card(link, true, 600., cx),
            _ => div(),
        }
    }

    pub(in crate::ui) fn set_public_detail_for_focus_test(
        &mut self,
        detail: Option<CatalogResult<CatalogDetail>>,
        cx: &mut Context<Self>,
    ) {
        cx.set_global(DeferredPublicDetail);
        self.music.public_detail = detail;
        cx.notify();
    }
}

#[test]
fn public_back_focus_follows_only_the_navigated_relation_edge() {
    use crate::{appearance::Appearance, ui::workspace::PageState};
    use gpui::TestAppContext;

    let artist = related_hit(
        ObjectKind::Artist,
        "10000000-1111-2222-3333-666666666666",
        "Artist",
    );
    let selected = related_hit(
        ObjectKind::Album,
        "20000000-1111-2222-3333-666666666666",
        "Same title",
    );
    let other = related_hit(
        ObjectKind::Album,
        "30000000-1111-2222-3333-666666666666",
        "Same title",
    );
    let from = Route::PublicMusic {
        link: artist.link.clone(),
    };
    let to = Route::PublicMusic {
        link: selected.link.clone(),
    };
    let detail = CatalogDetail {
        item: artist,
        related: vec![other, selected.clone()],
        partial: true,
    };
    let mut context = TestAppContext::single();
    context.update(|cx| cx.set_global(DeferredPublicDetail));
    let window = context.add_window(|window, cx| {
        crate::ui::theme::install(cx);
        MainView::new(window, cx, false, Some(true), Appearance::default())
    });
    let assert_restored = |view: &MainView, window: &Window, cx: &Context<MainView>| {
        let focused = window.focused(cx).unwrap();
        assert_eq!(focused.tab_index, FIRST_RESULT_TAB_INDEX + 1);
        assert!(focused.tab_stop);
        assert!(view.public_relation_focus_guard().is_none());
    };

    window
        .update(&mut context, |view, window, cx| {
            view.workspace.routes.restore(from.clone());
            let saved = px(72.);
            view.workspace.routes.remember(PageState::Scroll(saved));
            view.restore_scroll_state();
            view.music.public_detail = Some(Ok(detail.clone()));
            view.open_public_result(
                selected.clone(),
                Some(PublicRelation::from_hit(&selected)),
                window,
                cx,
            );
            assert!(view.workspace.routes.current().same_destination(&to));
            window.blur(cx);
            view.step_workspace_route(false, window, cx);
            assert!(view.workspace.routes.current().same_destination(&from));
            assert!(matches!(view.workspace.routes.state(), PageState::Scroll(scroll) if *scroll == saved));
            view.restore_workspace_focus(true, window, cx);
            assert!(view.public_relation_focus_guard().is_some());
            assert!(view.take_public_relation_focus(cx).is_none());
            view.music.public_detail = Some(Ok(detail.clone()));
            view.restore_workspace_focus(true, window, cx);
            assert_restored(view, window, cx);
        })
        .unwrap();

    window
        .update(&mut context, |view, window, cx| {
            window.blur(cx);
            view.step_workspace_route(true, window, cx);
            assert!(view.workspace.routes.current().same_destination(&to));
            assert!(view.public_relation_focus_guard().is_none());

            window.blur(cx);
            view.step_workspace_route(false, window, cx);
            let external = cx.focus_handle().tab_index(7).tab_stop(true);
            window.focus(&external, cx);
            view.focus_workspace_page();
            view.restore_workspace_focus(true, window, cx);
            assert_eq!(window.focused(cx), Some(external.clone()));
            assert!(view.public_relation_focus_guard().is_none());
            view.music.public_detail = Some(Ok(detail.clone()));
            view.restore_workspace_focus(true, window, cx);
            assert_eq!(window.focused(cx), Some(external.clone()));

            window.blur(cx);
            view.step_workspace_route(true, window, cx);
            window.blur(cx);
            view.step_workspace_route(false, window, cx);
            view.music.public_detail = Some(Ok(detail.clone()));
            view.restore_workspace_focus(true, window, cx);
            assert_restored(view, window, cx);

            view.navigate(to.clone(), window, cx);
            assert!(!view.workspace.routes.can_step(true));
            window.blur(cx);
            view.step_workspace_route(false, window, cx);
            view.music.public_detail = Some(Ok(detail.clone()));
            assert!(view.public_relation_focus_guard().is_none());
            view.restore_workspace_focus(true, window, cx);
            assert_ne!(
                window.focused(cx).unwrap().tab_index,
                FIRST_RESULT_TAB_INDEX + 1
            );

            view.navigate_public_result(
                to.clone(),
                None,
                Some(PublicRelation::from_hit(&selected)),
                window,
                cx,
            );
            window.focus(&external, cx);
            view.focus_workspace_page();
            view.step_workspace_route(false, window, cx);
            view.music.public_detail = Some(Ok(detail.clone()));
            view.restore_workspace_focus(true, window, cx);
            assert_eq!(window.focused(cx), Some(external));

            view.navigate_public_result(
                to,
                None,
                Some(PublicRelation::from_hit(&selected)),
                window,
                cx,
            );
            window.blur(cx);
            view.step_workspace_route(false, window, cx);
            let mut missing = detail.clone();
            missing.related.pop();
            view.music.public_detail = Some(Ok(missing));
            view.restore_workspace_focus(true, window, cx);
            assert!(view.public_relation_focus_guard().is_none());
            view.music.public_detail = Some(Ok(detail));
            view.restore_workspace_focus(true, window, cx);
            assert_ne!(
                window.focused(cx).unwrap().tab_index,
                FIRST_RESULT_TAB_INDEX + 1
            );
        })
        .unwrap();
}

#[test]
fn discogs_relation_does_not_claim_metadata_attribution() {
    let musicbrainz = PublicLink {
        platform: "musicbrainz".into(),
        kind: ObjectKind::Artist,
        id: "12345678-1234-1234-1234-123456789abc".into(),
        url: "https://musicbrainz.org/artist/12345678-1234-1234-1234-123456789abc".into(),
    };
    let discogs = PublicLink {
        platform: "discogs".into(),
        kind: ObjectKind::Artist,
        id: "artist:42".into(),
        url: "https://www.discogs.com/artist/42".into(),
    };
    let mut artist = CatalogHit::new(musicbrainz, "Fixture artist".into());
    artist.sources.push(discogs.clone());
    assert_eq!(
        public_origin_label(&artist, &artist.sources[0]),
        Some(crate::tr!("independent.discogs-link"))
    );
    let direct = CatalogHit::new(discogs, "Fixture artist".into());
    assert_eq!(
        public_origin_label(&direct, &direct.link),
        Some("Data provided by Discogs.")
    );
}

#[test]
fn related_rows_keep_primary_discogs_credit_and_move_external_links_to_the_card() {
    let apple = public_link("https://music.apple.com/ru/album/1567147188").unwrap();
    let discogs = PublicLink {
        platform: "discogs".into(),
        kind: ObjectKind::Album,
        id: "release:42".into(),
        url: "https://www.discogs.com/release/42".into(),
    };
    let mut album = CatalogHit::new(apple.clone(), "Fixture release".into());
    album.sources.extend([apple.clone(), discogs.clone()]);

    assert_eq!(public_origin_links(&album, true).count(), 0);
    assert_eq!(
        public_origin_links(&album, false).collect::<Vec<_>>(),
        vec![
            (&apple, crate::tr!("independent.apple-link")),
            (&discogs, crate::tr!("independent.discogs-link")),
        ]
    );

    let mut album = CatalogHit::new(discogs.clone(), "Fixture release".into());
    album.sources.push(apple);
    assert_eq!(
        public_origin_links(&album, true).collect::<Vec<_>>(),
        vec![(&discogs, DISCOGS_DATA_CREDIT)]
    );
}

#[test]
fn raw_discogs_tracklist_links_to_its_fresh_exact_parent() {
    for namespace in ["release", "master"] {
        let link = PublicLink {
            platform: "discogs".into(),
            kind: ObjectKind::Album,
            id: format!("{namespace}:42"),
            url: format!("https://www.discogs.com/{namespace}/42"),
        };
        let mut item = CatalogHit::new(link.clone(), "Fixture release".into());
        item.tracklist.push("Fixture track".into());

        let detail = Ok(CatalogDetail {
            item: item.clone(),
            related: vec![],
            partial: false,
        });
        let shown = select_public_display(&link, Some(&detail), None, true);
        assert_eq!(
            shown.discogs_tracklist_origin(),
            Some(("Data provided by Discogs.", link.url.as_str()))
        );
        let expired = select_public_display(&link, Some(&detail), None, false);
        assert!(expired.discogs_tracklist_origin().is_none());
        assert!(
            select_public_display(&link, None, Some(&item), true)
                .discogs_tracklist_origin()
                .is_none()
        );

        let detailed_tracks = Ok(CatalogDetail {
            item: item.clone(),
            related: vec![related_hit(
                ObjectKind::Track,
                "12345678-1234-1234-1234-123456789abc",
                "Typed track",
            )],
            partial: false,
        });
        assert!(
            select_public_display(&link, Some(&detailed_tracks), None, true)
                .discogs_tracklist_origin()
                .is_none()
        );
        item.tracklist.clear();
        let empty = Ok(CatalogDetail {
            item,
            related: vec![],
            partial: false,
        });
        assert!(
            select_public_display(&link, Some(&empty), None, true)
                .discogs_tracklist_origin()
                .is_none()
        );
    }
}

#[test]
fn discogs_relation_does_not_label_a_musicbrainz_tracklist() {
    let mut item = related_hit(
        ObjectKind::Album,
        "12345678-1234-1234-1234-123456789abc",
        "Fixture release",
    );
    let musicbrainz = item.link.clone();
    let discogs = PublicLink {
        platform: "discogs".into(),
        kind: ObjectKind::Album,
        id: "release:42".into(),
        url: "https://www.discogs.com/release/42".into(),
    };
    item.sources.push(discogs);
    item.tracklist.push("Fixture track".into());
    let detail = Ok(CatalogDetail {
        item,
        related: vec![],
        partial: false,
    });
    let display = select_public_display(&musicbrainz, Some(&detail), None, true);
    assert!(display.discogs_tracklist_origin().is_none());
}

#[test]
fn public_display_uses_artwork_from_the_same_item_as_the_header() {
    const ID: &str = "12345678-1234-1234-1234-123456789abc";
    let mut hint = related_hit(ObjectKind::Album, ID, "Search result");
    let link = hint.link.clone();
    let hint_art = format!("https://coverartarchive.org/release/{ID}/front-250");
    hint.artwork = Some(hint_art.clone());
    fn shown_artwork(display: PublicDisplay<'_>) -> Option<&str> {
        display.hit.and_then(|hit| hit.artwork.as_deref())
    }

    assert_eq!(
        shown_artwork(select_public_display(&link, None, Some(&hint), true)),
        Some(hint_art.as_str())
    );
    let unavailable = Err(CatalogError::Unavailable);
    assert_eq!(
        shown_artwork(select_public_display(
            &link,
            Some(&unavailable),
            Some(&hint),
            true,
        )),
        Some(hint_art.as_str())
    );
    for error in [CatalogError::Missing, CatalogError::CredentialRequired] {
        let detail = Err(error);
        for fresh in [true, false] {
            let rejected = select_public_display(&link, Some(&detail), Some(&hint), fresh);
            assert!(rejected.hit.is_none());
            assert_eq!(rejected.detail, Some(&detail));
        }
    }

    let item = CatalogHit::new(link.clone(), "Release details".into());
    let no_cover = Ok(CatalogDetail {
        item: item.clone(),
        related: Vec::new(),
        partial: false,
    });
    let accepted = select_public_display(&link, Some(&no_cover), Some(&hint), true);
    assert_eq!(accepted.hit, Some(&item));
    assert_eq!(shown_artwork(accepted), None);
    let expired = select_public_display(&link, Some(&no_cover), Some(&hint), false);
    assert!(matches!(
        expired.detail,
        Some(Err(CatalogError::Temporary(_)))
    ));
    assert_eq!(shown_artwork(expired), Some(hint_art.as_str()));

    let mut item_with_cover = item;
    let detail_art = "https://coverartarchive.org/detail-cover-fixture";
    item_with_cover.artwork = Some(detail_art.into());
    let with_cover = Ok(CatalogDetail {
        item: item_with_cover,
        related: Vec::new(),
        partial: false,
    });
    let accepted = select_public_display(&link, Some(&with_cover), Some(&hint), true);
    assert_eq!(shown_artwork(accepted), Some(detail_art));

    let wrong = PublicLink {
        url: format!("https://musicbrainz.org/release-group/{ID}"),
        ..link.clone()
    };
    let wrong_cover = format!("https://coverartarchive.org/release-group/{ID}/front-250");
    let mut unrelated = CatalogHit::new(wrong, "Release group".into());
    unrelated.artwork = Some(wrong_cover);
    assert!(
        select_public_display(&link, None, Some(&unrelated), true)
            .hit
            .is_none()
    );
    let mismatched = Ok(CatalogDetail {
        item: unrelated,
        related: Vec::new(),
        partial: false,
    });
    let rejected = select_public_display(&link, Some(&mismatched), Some(&hint), true);
    assert!(rejected.hit.is_none());
    assert_eq!(rejected.detail, Some(&Err(CatalogError::Missing)));
}

#[test]
fn guest_track_search_uses_owned_originals_registry_and_preserves_consent() {
    let profile = tempfile::tempdir().unwrap();
    let fixture = tempfile::tempdir().unwrap();
    let dir = profile.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();

    let query = fixture_track().query();
    assert_eq!(query.track.as_deref(), Some("Fixture two"));
    assert_eq!(query.artist.as_deref(), Some("Mediadeka fixture"));
    assert_eq!(query.album.as_deref(), Some("Generated tones"));
    assert!(
        acquisition::search_authorized_tracks(dir, &query)
            .unwrap()
            .is_empty()
    );

    let (manifest, pin) = acquisition::fixture_catalog(fixture.path(), &listener);
    let source = acquisition::preview(&manifest).unwrap();
    acquisition::install_catalog(dir, &source, &pin).unwrap();
    let hit = reviewed_track(dir);
    assert_eq!(hit.catalog_pin, pin);
    let preflight = acquisition::preflight_search_hit(
        dir,
        &hit,
        ReleaseSelection::Track,
        VersionPolicy::Any,
        QualityPreference::Ask,
    )
    .unwrap();
    assert!(preflight.recommendation.is_none());
    assert_eq!(preflight.picker.preview.sources[0].files[0].index, 1);
    assert!(acquisition::accept_search_hit(dir, &hit, &[1], false).is_err());
    acquisition::revoke_catalog(dir, &pin).unwrap();
    assert!(acquisition::accept_search_hit(dir, &hit, &[1], true).is_err());
    assert!(!dir.join("torrent-acquisition/journal.sqlite3").exists());
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
}

fn fixture_track() -> OriginalRequest {
    let mut row = CatalogHit::new(
        public_link("https://music.apple.com/us/song/84").unwrap(),
        "Fixture two".into(),
    );
    row.artists = vec!["Mediadeka fixture".into()];
    row.album = Some("Generated tones".into());
    original(&row).unwrap()
}

fn reviewed_track(dir: &std::path::Path) -> acquisition::TorrentSearchHit {
    let hits = acquisition::search_authorized_tracks(dir, &fixture_track().query()).unwrap();
    let [hit] = hits.as_slice() else {
        panic!("one reviewed fixture recording should be available");
    };
    assert_eq!(hit.file_indices, [1]);
    hit.clone()
}

#[test]
#[ignore = "requires libmpv for verification of the generated loopback FLAC"]
fn guest_track_search_imports_selected_original_after_consent() {
    let profile = tempfile::tempdir().unwrap();
    let fixture = tempfile::tempdir().unwrap();
    let dir = profile.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (manifest, pin) = acquisition::fixture_catalog(fixture.path(), &listener);
    acquisition::install_catalog(dir, &acquisition::preview(&manifest).unwrap(), &pin).unwrap();
    let hit = reviewed_track(dir);
    let seed = acquisition::fixture_seed(listener, false);
    let ids = acquisition::accept_search_hit(dir, &hit, &[1], true).unwrap();
    let [id] = ids.as_slice() else {
        panic!("only the requested recording should be queued");
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let jobs = acquisition::snapshot(dir).unwrap();
        let [job] = jobs.as_slice() else {
            panic!("expected exactly one download in the guest profile");
        };
        assert_eq!(job.id, *id);
        if job.state == acquisition::JobState::Imported {
            assert_eq!(job.quality.as_ref().unwrap().codec, "flac");
            break;
        }
        assert!(
            job.state != acquisition::JobState::Failed && Instant::now() < deadline,
            "guest acquisition did not import: {:?}",
            job.failure
        );
        thread::sleep(Duration::from_millis(25));
    }
    seed.join().unwrap();
    let entry = acquisition::playable(dir, *id).unwrap();
    assert!(entry.is_playable());
    assert_eq!(
        fs::read(entry.library_file().unwrap()).unwrap(),
        include_bytes!("../../../../tests/torrent_acquisition_chain/two.flac"),
    );
    assert_eq!(
        acquisition::accept_search_hit(dir, &hit, &[1], true).unwrap(),
        ids
    );
}
