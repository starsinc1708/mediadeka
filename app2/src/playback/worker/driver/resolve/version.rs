use std::path::Path;

use crate::{
    model::{ContentVersion, ObjectKind, ObjectRef},
    playback::AudioSource,
};

use super::*;

const MAX_ALTERNATES: usize = 4;

pub(super) fn label(version: ContentVersion) -> &'static str {
    match version {
        ContentVersion::Explicit => crate::tr!("playback.version-explicit"),
        ContentVersion::Clean => crate::tr!("playback.version-clean"),
        ContentVersion::Unknown => crate::tr!("playback.version-unknown"),
    }
}

pub(super) fn cached_recording_version(store: &Store, entry: &QueueEntry) -> ContentVersion {
    let Some(recording) = sound::recording(&entry.playlist, &entry.track) else {
        return ContentVersion::Unknown;
    };
    sound::content_page(
        store,
        &recording,
        entry_profile(entry, recording.provider),
        None,
    )
    .ok()
    .flatten()
    .map_or(ContentVersion::Unknown, |page| page.content_version())
}

fn entry_profile(entry: &QueueEntry, provider: ProviderId) -> Option<&str> {
    entry
        .playlist
        .connected_source()
        .filter(|(source, _)| *source == provider)
        .and_then(|(_, profile)| profile)
}

pub(super) fn catalog_version(
    store: &Store,
    provider: ProviderId,
    profile: &str,
    id: &str,
) -> ContentVersion {
    ObjectRef::native(provider, ObjectKind::Track, id.to_owned())
        .and_then(|reference| {
            sound::content_page(store, &reference, Some(profile), None)
                .ok()
                .flatten()
        })
        .map_or(ContentVersion::Unknown, |page| page.content_version())
}

pub(super) fn file_version(store: Option<&Store>, path: &Path) -> ContentVersion {
    probe_file_version(store, path).map_or(ContentVersion::Unknown, |(version, _)| version)
}

fn probe_file_version(
    store: Option<&Store>,
    path: &Path,
) -> Result<(ContentVersion, Option<PreparedFileGuard>), String> {
    let guard = local_original::open_guard(path)?;
    let version = read_file_version(store, path, guard.as_ref())?;
    Ok((version, guard))
}

fn read_file_version(
    store: Option<&Store>,
    path: &Path,
    guard: Option<&PreparedFileGuard>,
) -> Result<ContentVersion, String> {
    let pinned = local_original::bound_path(path, guard)?;
    let declared = store.and_then(|store| {
        crate::acquisition::import::original_evidence(store, path)?.declared_version(store)
    });
    let tagged = sound::tagged_content_version(pinned);
    let version = match declared {
        Some(declared) if tagged.is_unknown() || declared == tagged => declared,
        Some(_) => ContentVersion::Unknown,
        None => tagged,
    };
    local_original::bound_path(path, guard)?;
    Ok(version)
}

pub(super) fn selected_file(
    input: Resolved,
    store: Option<&Store>,
    path: &Path,
) -> Result<Resolved, String> {
    if let Some(guard) = &input.file_guard {
        let version = read_file_version(store, path, Some(guard))?;
        return Ok(record(input, version));
    }
    let (version, guard) = probe_file_version(store, path)?;
    local_original::stabilize(input, guard).map(|input| record(input, version))
}

pub(super) fn record(mut input: Resolved, version: ContentVersion) -> Resolved {
    input.content_version = version;
    if !input.reason.ends_with(label(version)) {
        input.reason = format!("{} · {}", input.reason, label(version));
    }
    input
}

pub(super) fn reviewed_sources(
    store: &Store,
    entry: &QueueEntry,
) -> impl Iterator<Item = (Candidate, &'static str)> {
    let origin = match &entry.track.media {
        Some(Media::File(path)) => file_version(Some(store), path),
        _ => cached_recording_version(store, entry),
    };
    sound::confirmed_version_streams(store, &entry.playlist, &entry.track)
        .into_iter()
        .take(MAX_ALTERNATES)
        .filter_map(move |alternate| {
            let reference = ObjectRef::native(alternate.provider, ObjectKind::Track, alternate.id)?;
            let page =
                sound::content_page(store, &reference, Some(&alternate.profile), None).ok()??;
            sound::compatible_version_row(&entry.track, origin, &page).then_some((
                Candidate::Provider {
                    provider: alternate.provider,
                    profile: alternate.profile,
                    id: reference.id,
                },
                alternate.evidence,
            ))
        })
}

pub(super) fn resolve(
    request: &Resolve,
    store: &Store,
    decision: Decision<'_>,
    download_started: impl FnOnce(),
) -> Result<Route, Failure> {
    select(
        store,
        &request.entry,
        &request.preference,
        request.prefer_uncensored || request.preference.prefers_explicit(),
        request.prefetched.as_ref().and_then(Ticket::ready),
        decision,
        download_started,
    )
}

pub(super) fn prepare(
    store: &Store,
    entry: &QueueEntry,
    preference: &SourcePreference,
    decision: Decision<'_>,
) -> Option<Resolved> {
    match select(
        store,
        entry,
        preference,
        preference.prefers_explicit(),
        None,
        decision,
        || {},
    )
    .ok()?
    {
        Route::Ready(input) if input.content_version == ContentVersion::Explicit => Some(*input),
        _ => None,
    }
}

fn select(
    store: &Store,
    entry: &QueueEntry,
    preference: &SourcePreference,
    prefer_explicit: bool,
    mut prepared: Option<Resolved>,
    mut decision: Decision<'_>,
    download_started: impl FnOnce(),
) -> Result<Route, Failure> {
    let preference = preference.without_version();
    let playback = matches!(decision.preparation, Preparation::Playback);
    prepared = prepared.filter(|input| {
        input.content_version == ContentVersion::Explicit && !decision.rejected(&input.candidate)
    });
    let recording = sound::recording(&entry.playlist, &entry.track);
    let file = match &entry.track.media {
        Some(Media::File(path)) => Some(path.as_path()),
        _ => None,
    };
    let local_source = |path: &Path| {
        if local_original::requires_current_profile_proof(Some(store), path) {
            AudioSource::Torrent
        } else {
            AudioSource::Local
        }
    };
    let scope = Scope::new(preference, recording.as_ref(), file.map(local_source));
    decision.check_cancelled()?;
    let mut direct_probe = file
        .filter(|path| playback || local_source(path) != AudioSource::Torrent)
        .map(|path| probe_file_version(Some(store), path));
    let direct_version = direct_probe
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .map_or(ContentVersion::Unknown, |(version, _)| *version);
    let mut unmarked_file = None;
    let mut explicit_unavailable = false;
    if scope.strict.is_none() {
        let reviewed = if is_opensubsonic_track(&entry.playlist, &entry.track) {
            Vec::new()
        } else {
            sound::reviewed_local_files(store, &entry.playlist, &entry.track).unwrap_or_else(
                |error| {
                    decision.note(error);
                    Vec::new()
                },
            )
        };
        let paths = file.map(Path::to_path_buf).into_iter().chain(
            reviewed
                .into_iter()
                .filter(|path| Some(path.as_path()) != file)
                .take(MAX_ALTERNATES),
        );
        for path in paths {
            decision.check_cancelled()?;
            let source = local_source(&path);
            if !scope.admits(source) || (!playback && source == AudioSource::Torrent) {
                continue;
            }
            let direct = file == Some(path.as_path());
            if source == AudioSource::Torrent
                && !direct
                && !store
                    .acquired_playlist_track(&path)
                    .ok()
                    .flatten()
                    .is_some_and(|(_, _, local)| {
                        entry
                            .track
                            .album
                            .as_deref()
                            .zip(local.album.as_deref())
                            .is_some_and(|(left, right)| {
                                let name = crate::model::normalized(left);
                                !name.is_empty() && name == crate::model::normalized(right)
                            })
                    })
            {
                continue;
            }
            let candidate = if direct {
                Candidate::File
            } else {
                Candidate::MatchedFile(path.clone())
            };
            let probe = if direct && let Some(probe) = direct_probe.take() {
                probe
            } else {
                probe_file_version(Some(store), &path)
            };
            let (version, guard) = match probe {
                Ok(probe) => probe,
                Err(error) => {
                    decision.note(error);
                    continue;
                }
            };
            decision.check_cancelled()?;
            if !playback && guard.is_none() {
                continue;
            }
            explicit_unavailable |= version == ContentVersion::Explicit;
            if decision.rejected(&candidate) {
                continue;
            }
            let select_file = || {
                if source == AudioSource::Torrent {
                    local_original::select_guarded(
                        store,
                        entry,
                        &path,
                        candidate,
                        decision.cancelled,
                        guard,
                    )
                } else {
                    local_original::bound_path(&path, guard.as_ref())?;
                    local_selection(entry, &path, candidate, Some(store))
                        .and_then(|input| local_original::stabilize(input, guard))
                }
            };
            let selection = match version {
                ContentVersion::Explicit => select_file(),
                ContentVersion::Unknown if playback && direct => {
                    unmarked_file = select_file().ok();
                    continue;
                }
                _ => continue,
            };
            match selection {
                Ok(input) => return Ok(ready(&decision, input, version)),
                Err(error) => decision.note(error),
            }
        }
    }
    drop(direct_probe);

    let origin = recording.as_ref().and_then(|reference| {
        match origin_account(store, entry, reference.provider) {
            Ok(account) => account.map(|account| (reference, account)),
            Err(error) => {
                decision.note(format!("{}: {error}", reference.provider.display_name()));
                None
            }
        }
    });
    let refresh = (playback && prefer_explicit && prepared.is_none()).then_some(decision.cancelled);
    let origin_page = recording.as_ref().and_then(|reference| {
        checked_content_page(
            store,
            reference,
            entry_profile(entry, reference.provider),
            refresh.filter(|_| origin.is_some()),
            &mut decision,
        )
    });
    let origin_version = origin_page
        .as_ref()
        .map_or(direct_version, |page| page.content_version());
    explicit_unavailable |= origin_version == ContentVersion::Explicit;
    let mut stream_candidates = Vec::new();
    if let Some((reference, account)) = origin.as_ref() {
        let candidate = Candidate::Provider {
            provider: reference.provider,
            profile: account.profile.id.clone(),
            id: reference.id.clone(),
        };
        if scope.admits_provider(reference.provider, &account.profile.id) {
            if prefer_explicit
                && origin_version != ContentVersion::Explicit
                && reference.provider == ProviderId::YandexMusic
                && providers::yandex::uncensored_track_id(&reference.id).is_some()
            {
                explicit_unavailable = true;
                if let Some(input) = decision.uncensored(store, entry, &mut prepared)? {
                    return Ok(ready(&decision, input, ContentVersion::Explicit));
                }
            }
            if origin_version == ContentVersion::Explicit {
                stream_candidates.push((candidate, crate::tr!("playback.source-original-stream")));
            }
        }
    }
    if let Some(source) = origin_page
        .as_ref()
        .and_then(|page| page.tracks.first())
        .or_else(|| (recording.is_some() || file.is_some()).then_some(&entry.track))
    {
        for alternate in sound::confirmed_version_streams(store, &entry.playlist, &entry.track)
            .into_iter()
            .filter(|item| scope.admits_provider(item.provider, &item.profile))
            .take(MAX_ALTERNATES)
        {
            decision.check_cancelled()?;
            let Some(reference) =
                ObjectRef::native(alternate.provider, ObjectKind::Track, alternate.id)
            else {
                continue;
            };
            if checked_content_page(
                store,
                &reference,
                Some(&alternate.profile),
                refresh,
                &mut decision,
            )
            .is_some_and(|page| {
                page.content_version() == ContentVersion::Explicit
                    && sound::compatible_version_row(source, origin_version, &page)
            }) {
                explicit_unavailable = true;
                stream_candidates.push((
                    Candidate::Provider {
                        provider: alternate.provider,
                        profile: alternate.profile,
                        id: reference.id,
                    },
                    alternate.evidence,
                ));
            }
        }
    }
    stream_candidates.sort_by_key(|(candidate, _)| scope.rank(candidate));
    for (candidate, evidence) in stream_candidates {
        if let Some(input) = decision.direct(store, entry, candidate, evidence, &mut prepared)? {
            return Ok(ready(&decision, input, ContentVersion::Explicit));
        }
    }
    if playback
        && !decision.downloads.is_empty()
        && let Some(Route::AlbumReady(input, _)) =
            album::ranked_original(store, entry, &mut decision, download_started)?
    {
        return Ok(Route::Ready(Box::new(record(
            *input,
            ContentVersion::Explicit,
        ))));
    }

    decision.uncensored_unavailable();
    if playback
        && !explicit_unavailable
        && origin_version.is_unknown()
        && scope.strict.is_none()
        && decision.rejected.is_empty()
    {
        let mut fallback = unmarked_file;
        if let Some((reference, account)) = origin
            && scope.admits_provider(reference.provider, &account.profile.id)
        {
            fallback = decision.direct(
                store,
                entry,
                Candidate::Provider {
                    provider: reference.provider,
                    profile: account.profile.id,
                    id: reference.id.clone(),
                },
                crate::tr!("playback.source-original-stream"),
                &mut None,
            )?;
        } else if scope.only.is_none()
            || matches!(preference, SourcePreference::Ranked { original: true, .. })
        {
            fallback = fallback.or_else(|| decision.link(entry, Some(store)));
        }
        if let Some(input) = fallback {
            return Ok(ready(&decision, input, ContentVersion::Unknown));
        }
    }
    if let Some((provider, _)) = scope.strict {
        decision.note(crate::trf!(
            "playback.strict-source-unavailable",
            provider = provider.display_name()
        ));
    }
    decision.no_source()
}

fn checked_content_page(
    store: &Store,
    reference: &ObjectRef,
    profile: Option<&str>,
    refresh: Option<&AtomicBool>,
    decision: &mut Decision<'_>,
) -> Option<Arc<crate::model::MusicPage>> {
    match sound::content_page(store, reference, profile, refresh) {
        Ok(page) => page,
        Err(error) => {
            decision.note(format!("{}: {error}", reference.provider.display_name()));
            refresh.and_then(|_| {
                sound::content_page(store, reference, profile, None)
                    .ok()
                    .flatten()
            })
        }
    }
}

fn ready(decision: &Decision<'_>, input: Resolved, version: ContentVersion) -> Route {
    Route::Ready(Box::new(decision.accept(record(input, version))))
}

struct Scope<'a> {
    strict: Option<(ProviderId, Option<&'a str>)>,
    only: Option<AudioSource>,
    preference: &'a SourcePreference,
}

impl<'a> Scope<'a> {
    fn new(
        preference: &'a SourcePreference,
        recording: Option<&ObjectRef>,
        direct: Option<AudioSource>,
    ) -> Self {
        let only = match preference {
            SourcePreference::Ranked {
                original, settings, ..
            } if !settings.fallback => if *original {
                recording
                    .map(|item| AudioSource::Provider(item.provider))
                    .or(direct)
            } else {
                None
            }
            .or_else(|| settings.order.first().copied()),
            _ => None,
        };
        Self {
            strict: preference.strict_target(),
            only,
            preference,
        }
    }

    fn admits(&self, source: AudioSource) -> bool {
        self.only.is_none_or(|only| only == source)
    }

    fn admits_provider(&self, provider: ProviderId, profile: &str) -> bool {
        self.admits(AudioSource::Provider(provider))
            && self
                .strict
                .is_none_or(|(target, account)| target == provider && account == Some(profile))
    }

    fn rank(&self, candidate: &Candidate) -> usize {
        let Candidate::Provider {
            provider, profile, ..
        } = candidate
        else {
            return usize::MAX;
        };
        match self.preference {
            SourcePreference::Ranked {
                original: false,
                settings,
                ..
            } => settings
                .order
                .iter()
                .position(|source| *source == AudioSource::Provider(*provider))
                .unwrap_or(usize::MAX),
            SourcePreference::ProfilePriority(target, account) => {
                usize::from(provider != target || account.as_deref() != Some(profile.as_str()))
            }
            SourcePreference::Priority(SourcePriority::PreferInternal) => {
                usize::from(provider_mode(*provider) != PlaybackMode::Internal)
            }
            _ => 0,
        }
    }
}
