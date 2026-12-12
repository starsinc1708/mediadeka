use super::*;

fn isolated(cancel: &AtomicBool) -> Result<(tempfile::TempDir, Engine<'_>)> {
    let (dir, store) = crate::storage::test_support::copy_profile();
    let profile = |provider| {
        store
            .preferred_account(provider)
            .map_err(message)?
            .map(|a| a.profile.id)
            .ok_or_else(|| "missing QA account".to_owned())
    };
    let pair = (profile(SP)?, profile(YA)?);
    let engine = Engine::new(store, cancel, &pair)?;
    if !engine.api[0].uses_native_playlists() {
        return Err("native Spotify session required".into());
    }
    Ok((dir, engine))
}

fn dry_run(engine: &mut Engine<'_>) -> Result<Plan> {
    let plan = engine.preview(
        Request {
            direction: Direction::SpotifyToYandex,
            likes: true,
            playlists: vec![],
        },
        &|_, _| {},
    )?;
    let counts = [
        Status::Exact,
        Status::Ambiguous,
        Status::Missing,
        Status::Present,
    ]
    .map(|s| plan.rows.iter().filter(|r| r.status == s).count());
    let mut verified = 0;
    for row in &plan.rows {
        if row.status != Status::Exact {
            continue;
        }
        let candidate = row.choice().ok_or("missing selected recording")?;
        let same =
            |a: &Option<String>, b: &Option<String>, normalize: fn(&str) -> Option<String>| {
                a.as_deref()
                    .and_then(normalize)
                    .zip(b.as_deref().and_then(normalize))
                    .is_some_and(|(x, y)| x == y)
            };
        if same(
            &row.source.isrc,
            &candidate.isrc,
            crate::music::identity::normalize_isrc,
        ) || same(
            &row.source.mbid,
            &candidate.mbid,
            crate::music::identity::normalize_mbid,
        ) {
            verified += 1;
        }
    }
    eprintln!(
        "total={} exact={} ambiguous={} missing={} present={} exact_with_shared_recording_id={}",
        plan.rows.len(),
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        verified
    );
    Ok(plan)
}

#[test]
#[ignore = "reads an authorized profile snapshot and provider collections without mutations"]
fn live_dry_run() -> Result<()> {
    let cancel = AtomicBool::new(false);
    let (_dir, mut engine) = isolated(&cancel)?;
    let plan = dry_run(&mut engine)?;
    if plan.rows.len() != 125 {
        return Err("collection size has changed".into());
    }
    Ok(())
}

fn private(
    engine: &Engine<'_>,
    from: usize,
    id: &str,
) -> Result<crate::providers::transfer::PlaylistContent> {
    let list = engine.api[from]
        .editable_playlist(id, engine.cancel)
        .map_err(message)?;
    if list.playlist.private != Some(true) {
        return Err("private visibility not confirmed".into());
    }
    Ok(list)
}

fn roundtrip(engine: &mut Engine<'_>, created: &mut Vec<(usize, String)>) -> Result<()> {
    let plan = dry_run(engine)?;
    let mut pairs = Vec::new();
    for row in &plan.rows {
        if matches!(row.status, Status::Exact | Status::Present)
            && let Some(candidate) = row.choice()
            && !pairs
                .iter()
                .any(|pair: &[String; 2]| pair[0] == row.source.id || pair[1] == candidate.id)
        {
            pairs.push([row.source.id.clone(), candidate.id.clone()]);
            if pairs.len() == 2 {
                break;
            }
        }
    }
    if pairs.len() != 2 {
        return Err("need two distinct exact matches".into());
    }
    let ids = |index: usize| [0, 1, 0].map(|n| pairs[n][index].clone());
    let title = format!("Mediadeka QA {:016x}", getrandom::u64().map_err(message)?);
    let mut id = engine.api[0]
        .create_playlist(&title, Some("Mediadeka QA"), engine.cancel)
        .map_err(message)?;
    created.push((0, id.clone()));
    let initial = private(engine, 0, &id)?;
    if initial.playlist.title != title || !initial.tracks.is_empty() {
        return Err("unexpected QA seed".into());
    }
    engine.api[0]
        .append(&id, &ids(0), initial.revision.as_deref(), 0, engine.cancel)
        .map_err(message)?;
    for (from, direction) in [Direction::SpotifyToYandex, Direction::YandexToSpotify]
        .into_iter()
        .enumerate()
    {
        let to = 1 - from;
        let item = preview::list_key(from, &id);
        for kind in ["creating", "playlist"] {
            if engine
                .journal
                .get::<String>(kind, &item)
                .map_err(message)?
                .is_some()
            {
                return Err("unexpected prior mapping".into());
            }
        }
        let request = Request {
            direction,
            likes: false,
            playlists: vec![id.clone()],
        };
        if !engine.api[from]
            .playlists(engine.cancel)
            .map_err(message)?
            .iter()
            .any(|list| list.id == id)
        {
            return Err("seed not yet visible in source".into());
        }
        let mut plan = engine.preview(request.clone(), &|_, _| {})?;
        for (row, target) in plan.rows.iter_mut().zip(ids(to)) {
            let expected = matching::key(to, &target);
            if from == 1 && row.status == Status::Ambiguous && !row.skipped {
                row.selected = row
                    .candidates
                    .iter()
                    .position(|t| matching::key(to, &t.id) == expected);
            }
            eprintln!(
                "direction {from}: {:?}, candidates={}, expected={}",
                row.status,
                row.candidates.len(),
                row.choice()
                    .is_some_and(|t| matching::key(to, &t.id) == expected)
            );
        }
        if plan.rows.len() != 3
            || plan.rows.iter().zip(ids(to)).any(|(row, target)| {
                (row.status != Status::Exact && !(from == 1 && row.status == Status::Ambiguous))
                    || row
                        .choice()
                        .is_none_or(|t| matching::key(to, &t.id) != matching::key(to, &target))
            })
        {
            return Err("unconfirmed QA recording selection".into());
        }
        let result = engine.apply(&plan, &|_, _| {}, false);
        let target = engine
            .journal
            .get::<String>("playlist", &item)
            .map_err(message)?;
        if let Some(target) = &target {
            created.push((to, target.clone()));
        }
        let report = result?;
        if report.added != 3 || !report.errors.is_empty() {
            return Err(format!("copy {from}: {:?}", report.errors));
        }
        id = target.ok_or("no destination")?;
        let list = private(engine, to, &id)?;
        if list.playlist.title != title
            || list
                .tracks
                .iter()
                .map(|t| t.id.as_deref().map(|id| matching::key(to, id)))
                .ne(ids(to).iter().map(|id| Some(matching::key(to, id))))
        {
            return Err("metadata or order mismatch".into());
        }
        let repeat = engine.preview(request, &|_, _| {})?;
        if repeat.rows.len() != 3 || repeat.rows.iter().any(|row| row.status != Status::Present) {
            return Err("repeat preview would change the destination".into());
        }
        let report = engine.apply(&repeat, &|_, _| {}, false)?;
        if report.added != 0 || report.skipped != 3 || !report.errors.is_empty() {
            return Err("repeat changed the playlist".into());
        }
        eprintln!("direction {from}: private, ordered, 3 entries, repeat added 0");
    }
    Ok(())
}

#[test]
#[ignore = "creates only owned private QA playlists in the authorized pair"]
fn live_private_transfer() -> Result<()> {
    if std::env::var("MEDIADEKA_TRANSFER_TEMPORARY").as_deref() != Ok("1") {
        return Err("temporary QA disabled".into());
    }
    let cancel = AtomicBool::new(false);
    let (_dir, mut engine) = isolated(&cancel)?;
    let mut created = Vec::new();
    let result = roundtrip(&mut engine, &mut created);
    let mut errors = result.err().into_iter().collect::<Vec<_>>();
    for (index, id) in created.into_iter().rev() {
        if let Err(e) = engine.api[index].remove_temporary_playlist(&id, &cancel) {
            errors.push(format!("QA cleanup {index} {id}: {e}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(" · "))
    }
}
