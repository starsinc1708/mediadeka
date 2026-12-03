use super::*;

const ID: &str = "GBABC2000001";
const OTHER_ID: &str = "GBABC2000002";
const SEARCH: &str = r#"{"hits":[{"isrc":"gbabc2000001","title":"Étoile & lumière","artist":"Example","album":"Album","duration":205.024,"page":"https://example.com/","files":{"ttml":"https://example.com/lyrics"}}],"next":null}"#;
const PLAIN_TTML: &str =
    r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p>Étoile brille</p></div></body></tt>"#;

fn recording() -> Recording {
    Recording {
        title: "Étoile & lumière".into(),
        artist: "Example".into(),
        artists: Vec::new(),
        album: Some("Album".into()),
        duration_ms: Some(205_000),
    }
}

fn hit(id: &str, artist: &str, seconds: Option<f64>, album: &str) -> Hit {
    Hit {
        isrc: id.into(),
        title: recording().title,
        artist: artist.into(),
        album: Some(album.into()),
        duration: seconds,
    }
}

fn response(text: Option<&str>, max_age: Option<i64>) -> Download {
    Download {
        body: text.map(|text| text.as_bytes().to_vec()),
        max_age,
    }
}

#[test]
fn match_checks_full_credits_duration_isrc_and_rejects_ties() {
    let recording = recording();
    assert!(matches!(
        choose(
            &recording,
            &[
                hit(ID, "Someone else", Some(205.0), "Album"),
                hit(ID, "Example", Some(208.001), "Album"),
                hit(ID, "Example", None, "Album"),
                hit(ID, "Example", Some(0.0), "Album"),
                hit("GB/BC2000001", "Example", Some(205.0), "Album"),
            ]
        ),
        Match::Missing
    ));
    assert!(matches!(
        choose(&recording, &[
            hit(OTHER_ID, "Example", Some(205.0), "Compilation"),
            hit(ID, "Example", Some(208.0), "ALBUM"),
            hit("gbabc2000001", "Example", Some(208.0), "Album"),
        ]),
        Match::Found(id) if id == ID
    ));
    assert!(matches!(
        choose(
            &recording,
            &[
                hit(ID, "Example", Some(204.0), "Album"),
                hit(OTHER_ID, "Example", Some(206.0), "Album"),
            ]
        ),
        Match::Ambiguous
    ));
}

#[test]
fn search_binds_ttml_and_attribution_to_the_matched_isrc() {
    let recording = recording();
    let mut paths = Vec::new();
    let lookup = resolve(&recording, &AtomicBool::new(false), |url, limit| {
        assert_eq!(url.origin().ascii_serialization(), ORIGIN);
        paths.push(url.path().to_owned());
        match url.path() {
            "/search.json" => {
                let mut query = url.query_pairs();
                let (key, value) = query.next().unwrap();
                assert_eq!(key, "q");
                assert_eq!(value, "Étoile & lumière Example");
                assert!(query.next().is_none());
                assert_eq!(limit, MAX_SEARCH_BYTES);
                let first_with_next = SEARCH.replace("null", "\"p24\"");
                Ok(response(Some(&first_with_next), Some(120)))
            }
            "/s/GBABC2000001.ttml" => {
                assert_eq!(limit, MAX_TEXT_BYTES);
                Ok(response(
                    Some(r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p begin="00:04.000" end="00:06.000"><span begin="00:04.200" end="00:05.000">Étoile</span> <span begin="00:05.000" end="00:06.000">brille</span></p></div></body></tt>"#),
                    Some(90),
                ))
            }
            _ => panic!("unexpected download"),
        }
    })
    .unwrap();
    let Lookup::Found(versions, Some(90)) = lookup else {
        panic!("expected cacheable lyrics");
    };
    let lyrics = versions.preferred();
    assert_eq!(lyrics.source, Source::LrcRed);
    assert_eq!(lyrics.timing(), Timing::Words);
    assert_eq!(lyrics.lines[0].words[0].time_ms, 4200);
    assert_eq!(
        lyrics.attribution.as_deref(),
        Some("https://lrc.red/s/GBABC2000001")
    );
    assert_eq!(paths, ["/search.json", "/s/GBABC2000001.ttml"]);
}

#[test]
fn search_follows_one_cursor_with_the_original_query_and_combines_freshness() {
    let mut searches = 0;
    let lookup = resolve(
        &recording(),
        &AtomicBool::new(false),
        |url, limit| match url.path() {
            "/search.json" => {
                assert_eq!(limit, MAX_SEARCH_BYTES);
                searches += 1;
                let mut query = url.query_pairs();
                let (key, value) = query.next().unwrap();
                assert_eq!(key, "q");
                assert_eq!(value, "Étoile & lumière Example");
                match searches {
                    1 => {
                        assert!(query.next().is_none());
                        Ok(response(Some(r#"{"hits":[],"next":"p24+/= &"}"#), Some(30)))
                    }
                    2 => {
                        let (key, value) = query.next().unwrap();
                        assert_eq!(key, "after");
                        assert_eq!(value, "p24+/= &");
                        assert!(query.next().is_none());
                        Ok(response(Some(SEARCH), Some(120)))
                    }
                    _ => panic!("search exceeds two pages"),
                }
            }
            "/s/GBABC2000001.ttml" => Ok(response(
                Some(r#"<tt><body><p begin="00:04.20">Étoile brille</p></body></tt>"#),
                Some(90),
            )),
            _ => panic!("unexpected download"),
        },
    )
    .unwrap();
    assert_eq!(searches, 2);
    let Lookup::Found(versions, Some(30)) = lookup else {
        panic!("expected cacheable lyrics from the second page");
    };
    assert_eq!(versions.preferred().timing(), Timing::Lines);
    assert_eq!(versions.preferred().lines[0].time_ms, Some(4200));
}

#[test]
fn a_weaker_hit_on_the_second_page_does_not_resolve_ambiguity_on_the_first() {
    let first = r#"{"hits":[
        {"isrc":"GBABC2000001","title":"Étoile & lumière","artist":"Example","album":"Album","duration":205},
        {"isrc":"GBABC2000002","title":"Étoile & lumière","artist":"Example","album":"Album","duration":205}
    ],"next":"p24"}"#;
    let second = SEARCH.replace("gbabc2000001", "GBABC2000003");
    let mut pages = [first, second.as_str()].into_iter();
    let lookup = resolve(&recording(), &AtomicBool::new(false), |url, _| {
        assert_eq!(url.path(), "/search.json");
        Ok(response(Some(pages.next().unwrap()), Some(120)))
    })
    .unwrap();
    assert!(matches!(lookup, Lookup::Indeterminate));
    assert!(pages.next().is_none());
}

#[test]
fn incomplete_cursor_paths_do_not_confirm_absence() {
    for (first, second) in [
        (r#"{"hits":[],"next":" "}"#, None),
        (r#"{"hits":[],"next":42}"#, None),
        (
            r#"{"hits":[],"next":"p24"}"#,
            Some(r#"{"hits":[],"next":"p24"}"#),
        ),
        (
            r#"{"hits":[],"next":"p24"}"#,
            Some(r#"{"hits":[],"next":"p48"}"#),
        ),
    ] {
        let mut pages = [Some(first), second].into_iter();
        let lookup = resolve(&recording(), &AtomicBool::new(false), |url, _| {
            assert_eq!(url.path(), "/search.json");
            let body = pages.next().flatten().expect("unexpected page");
            Ok(response(Some(body), Some(120)))
        })
        .unwrap();
        assert!(matches!(lookup, Lookup::Indeterminate));
    }

    let mut pages = [r#"{"hits":[],"next":"p24"}"#, r#"{"hits":[],"next":null}"#].into_iter();
    let lookup = resolve(&recording(), &AtomicBool::new(false), |_, _| {
        Ok(response(Some(pages.next().unwrap()), Some(120)))
    })
    .unwrap();
    assert!(matches!(lookup, Lookup::Missing(Some(120))));
}

#[test]
fn lrc_fallback_keeps_the_line_timing_and_transient_errors_out_of_cache() {
    let recording = recording();
    for (temporary_failure, expected_age) in [(false, Some(25)), (true, None)] {
        let lookup = resolve(&recording, &AtomicBool::new(false), |url, _| {
            match url.path() {
                "/search.json" => Ok(response(Some(SEARCH), Some(120))),
                "/s/GBABC2000001.ttml" if temporary_failure => Err("HTTP 503".into()),
                "/s/GBABC2000001.ttml" => Ok(response(None, Some(25))),
                "/s/GBABC2000001.lrc" => Ok(response(Some("[00:04.20]Étoile brille"), Some(80))),
                _ => panic!("unexpected download"),
            }
        })
        .unwrap();
        let Lookup::Found(versions, age) = lookup else {
            panic!("expected fallback lyrics");
        };
        let lyrics = versions.preferred();
        assert_eq!(lyrics.timing(), Timing::Lines);
        assert_eq!(lyrics.lines[0].time_ms, Some(4200));
        assert_eq!(
            lyrics.attribution.as_deref(),
            Some("https://lrc.red/s/GBABC2000001")
        );
        assert_eq!(age, expected_age);
    }
}

#[test]
fn plain_ttml_preserves_both_forms_when_lrc_is_timed_and_remains_available_when_it_fails() {
    let recording = recording();
    let page = Some("https://lrc.red/s/GBABC2000001");
    for (lrc, timing, expected_age) in [
        (Ok(Some("[00:04.20]Étoile brille")), Timing::Lines, Some(60)),
        (Ok(None), Timing::Plain, Some(60)),
        (Err("HTTP 503"), Timing::Plain, None),
    ] {
        let lookup = resolve(&recording, &AtomicBool::new(false), |url, _| {
            match url.path() {
                "/search.json" => Ok(response(Some(SEARCH), Some(120))),
                "/s/GBABC2000001.ttml" => Ok(response(Some(PLAIN_TTML), Some(90))),
                "/s/GBABC2000001.lrc" => lrc
                    .map(|body| response(body, Some(60)))
                    .map_err(str::to_owned),
                _ => panic!("unexpected download"),
            }
        })
        .unwrap();
        let Lookup::Found(versions, age) = lookup else {
            panic!("expected available lyrics");
        };
        assert_eq!(versions.preferred().timing(), timing);
        assert_eq!(versions.preferred().attribution.as_deref(), page);
        assert_eq!(age, expected_age);
        if timing == Timing::Lines {
            assert_eq!(versions.preferred().lines[0].time_ms, Some(4200));
            let plain = versions.alternate_plain().unwrap();
            assert_eq!(plain.timing(), Timing::Plain);
            assert_eq!(plain.lines[0].text, "Étoile brille");
            assert_eq!(plain.attribution.as_deref(), page);
        } else {
            assert!(versions.alternate_plain().is_none());
            assert_eq!(versions.preferred().lines[0].text, "Étoile brille");
        }
    }
}

#[test]
fn cancellation_stops_before_file_and_missing_duration_stops_before_search() {
    let cancelled = AtomicBool::new(false);
    let mut recording = recording();
    let lookup = resolve(&recording, &cancelled, |url, _| {
        assert_eq!(url.path(), "/search.json");
        cancelled.store(true, Ordering::Relaxed);
        Ok(response(Some(SEARCH), Some(120)))
    })
    .unwrap();
    assert!(matches!(lookup, Lookup::Indeterminate));
    cancelled.store(false, Ordering::Relaxed);
    let lookup = resolve(&recording, &cancelled, |url, _| match url.path() {
        "/search.json" => Ok(response(Some(SEARCH), Some(120))),
        "/s/GBABC2000001.ttml" => Ok(response(Some(PLAIN_TTML), Some(90))),
        "/s/GBABC2000001.lrc" => {
            cancelled.store(true, Ordering::Relaxed);
            Ok(response(Some("[00:04.20]Étoile brille"), Some(60)))
        }
        _ => panic!("unexpected download"),
    })
    .unwrap();
    assert!(matches!(lookup, Lookup::Indeterminate));
    cancelled.store(false, Ordering::Relaxed);
    recording.duration_ms = None;
    let lookup = resolve(&recording, &cancelled, |_, _| panic!("unexpected download")).unwrap();
    assert!(matches!(lookup, Lookup::Indeterminate));
}

#[test]
fn user_agent_names_project_and_rejects_invalid_contact_configuration() {
    let contact = contact_email("mediadeka+lyrics@example.com").unwrap();
    let agent = user_agent(contact);
    assert!(agent.starts_with("Mediadeka/"));
    assert!(agent.contains(PROJECT));
    assert!(agent.contains(contact));
    assert_eq!(contact_email("project"), None);
    assert_eq!(
        contact_email("email@example.com\r\nAccept: text/plain"),
        None
    );
    assert_eq!(contact_email("project@localhost"), None);
    if API_CONTACT.is_none() {
        assert!(!available());
        assert!(fetch(&recording(), &AtomicBool::new(false)).is_err());
    }
}

#[test]
#[ignore = "requires a configured lrc.red contact and network access"]
fn live_configured_lrc_red_search_and_timing() {
    assert!(available(), "the lrc.red contact is not configured");
    let recording = Recording {
        title: "Bohemian Rhapsody (Remastered 2011)".into(),
        artist: "Queen".into(),
        artists: vec!["Queen".into()],
        album: Some("A Night at the Opera".into()),
        duration_ms: Some(356_520),
    };
    let lookup = fetch(&recording, &AtomicBool::new(false)).expect("lrc.red lookup failed");
    let Lookup::Found(versions, _) = lookup else {
        panic!("no matching lrc.red lyrics found");
    };
    let lyrics = versions.preferred();
    assert_eq!(lyrics.source, Source::LrcRed);
    assert_eq!(
        lyrics.attribution.as_deref(),
        Some("https://lrc.red/s/GBUM71029604")
    );
    assert_eq!(lyrics.timing(), Timing::Words);
    let lines = lyrics
        .lines
        .iter()
        .filter(|line| line.time_ms.is_some())
        .count();
    let words: usize = lyrics.lines.iter().map(|line| line.words.len()).sum();
    assert!(lines > 0 && words > 0);
    eprintln!("lrc.red GBUM71029604 returned {lines} timed lines and {words} timed words");
}
