use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
};

use crate::{
    model::{ObjectKind, ObjectRef},
    playlist::{Media, PlaylistTrack},
};

use super::{
    AcceptedJobs, PreviewOrigin, accept_with_receipt, catalog_preview, decode_hash,
    import::offline_collection_local,
    jobs::{AdmissionDisposition, offline::OfflineJournal},
    preferences::QualityPreference,
    quality::ContentVersion,
    sources::{DeclaredAudioFormat, list_catalogs, load_catalog, read_registered_metainfo},
    torrent::TorrentManifest,
};

const MAX_TRACKS: usize = 256;

pub(crate) struct OfflineCollectionPlan {
    pub(crate) local: usize,
    pub(crate) ready: usize,
    pub(crate) unavailable: usize,
    pub(crate) estimated_bytes: u64,
    profile: PathBuf,
    additions: Vec<ReviewedTrack>,
}

pub(crate) struct OfflineCollectionResult {
    pub(crate) queued: Vec<i64>,
    pub(crate) existing: usize,
    pub(crate) skipped: usize,
    pub(crate) needs_attention: bool,
}

impl OfflineCollectionResult {
    pub(crate) fn empty() -> Self {
        Self {
            queued: Vec::new(),
            existing: 0,
            skipped: 0,
            needs_attention: false,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ReviewedTrack {
    pin: String,
    source_id: String,
    hash: [u8; 20],
    index: u32,
    digest: [u8; 32],
    bytes: u64,
    format: Option<DeclaredAudioFormat>,
    recording: ObjectRef,
}

pub(crate) fn plan_collection_offline(
    profile_dir: &Path,
    tracks: &[PlaylistTrack],
    preference: QualityPreference,
    stop: &AtomicBool,
) -> Result<OfflineCollectionPlan, String> {
    if tracks.len() > MAX_TRACKS {
        return Err("Select at most 256 tracks for a single offline preparation".into());
    }
    let profile = profile_dir.canonicalize().map_err(super::err)?;
    check_stop(stop)?;
    let mut local = HashSet::new();
    let mut unavailable = HashSet::new();
    let mut requested = Vec::new();
    let mut seen_recordings = HashSet::new();
    let mut checked_paths = HashMap::new();
    for track in tracks {
        check_stop(stop)?;
        match &track.media {
            Some(Media::File(path)) => {
                let resolved = checked_paths
                    .entry(path)
                    .or_insert_with(|| offline_collection_local(&profile, path, stop));
                if let Some(resolved) = resolved {
                    local.insert(resolved.clone());
                } else {
                    unavailable.insert(Unavailable::File(path));
                }
            }
            Some(Media::Provider { provider, id }) => {
                if !provider.is_profile_scoped()
                    && let Some(recording) =
                        ObjectRef::native(*provider, ObjectKind::Track, id.clone())
                {
                    if seen_recordings.insert(recording.clone()) {
                        requested.push(recording);
                    }
                } else {
                    unavailable.insert(Unavailable::Provider(*provider, id));
                }
            }
            Some(Media::Url(url)) => {
                unavailable.insert(Unavailable::Url(url));
            }
            None => {
                unavailable.insert(Unavailable::Unknown(&track.id, &track.title, &track.artist));
            }
        }
    }
    check_stop(stop)?;
    let ReviewedChoices { choices, imported } = if requested.is_empty() {
        ReviewedChoices::default()
    } else {
        let journal = OfflineJournal::open(&profile).ok().flatten();
        best_reviewed_choices(
            &profile,
            &seen_recordings,
            preference,
            journal.as_ref(),
            stop,
        )?
    };
    let mut unready_recordings = 0;
    let mut additions = Vec::new();
    let mut unique_contents = HashSet::new();
    let mut unique_delivery = HashSet::new();
    for recording in requested {
        check_stop(stop)?;
        if let Some(path) = imported.get(&recording) {
            local.insert(path.clone());
            continue;
        }
        let Some(choice) = choices.get(&recording) else {
            unready_recordings += 1;
            continue;
        };
        if unique_contents.contains(&choice.digest) {
            continue;
        }
        if !unique_delivery.insert((choice.hash, choice.index)) {
            unready_recordings += 1;
            continue;
        }
        unique_contents.insert(choice.digest);
        additions.push(choice.clone());
    }
    let estimated_bytes = additions
        .iter()
        .try_fold(0_u64, |total, item| total.checked_add(item.bytes))
        .ok_or("Offline preparation size exceeds its numeric limit")?;
    Ok(OfflineCollectionPlan {
        local: local.len(),
        ready: additions.len(),
        unavailable: unavailable.len() + unready_recordings,
        estimated_bytes,
        profile,
        additions,
    })
}

#[derive(Eq, Hash, PartialEq)]
enum Unavailable<'a> {
    File(&'a Path),
    Provider(crate::model::ProviderId, &'a str),
    Url(&'a str),
    Unknown(&'a str, &'a str, &'a str),
}

#[derive(Default)]
struct ReviewedChoices {
    choices: HashMap<ObjectRef, ReviewedTrack>,
    imported: HashMap<ObjectRef, PathBuf>,
}

fn best_reviewed_choices(
    profile: &Path,
    requested: &HashSet<ObjectRef>,
    preference: QualityPreference,
    journal: Option<&OfflineJournal>,
    stop: &AtomicBool,
) -> Result<ReviewedChoices, String> {
    let mut choices = HashMap::<ObjectRef, ReviewedTrack>::new();
    let mut imported = HashMap::<ObjectRef, PathBuf>::new();
    let mut checked_digests = HashMap::<[u8; 32], Option<PathBuf>>::new();
    let mut versions = HashMap::<ObjectRef, u8>::new();
    for saved in list_catalogs(profile)? {
        check_stop(stop)?;
        let Ok((catalog, _)) = load_catalog(profile, &saved.pin) else {
            continue;
        };
        for entry in catalog.entries() {
            check_stop(stop)?;
            if !entry.files.iter().any(|file| {
                file.provider_recording
                    .as_ref()
                    .is_some_and(|identity| requested.contains(identity))
            }) {
                continue;
            }
            let Ok(approved) = catalog.approve(&saved.pin, &entry.source_id, true, false) else {
                continue;
            };
            let Ok(metainfo) = read_registered_metainfo(profile, &saved.pin, &approved) else {
                continue;
            };
            let Ok(torrent) = TorrentManifest::admit(&approved, &metainfo, entry.magnet.as_deref())
            else {
                continue;
            };
            let backend_ready = available_backend(&torrent);
            let hash = decode_hash::<20>(approved.info_hash())?;
            for file in &entry.files {
                let Some(recording) = file.provider_recording.as_ref() else {
                    continue;
                };
                if !requested.contains(recording)
                    || !torrent.files().get(file.index).is_some_and(|actual| {
                        actual.index == file.index && actual.length == file.bytes
                    })
                {
                    continue;
                }
                *versions.entry(recording.clone()).or_default() |=
                    match ContentVersion::from_manifest(file.version.as_deref()) {
                        ContentVersion::Clean => 1,
                        ContentVersion::Explicit => 2,
                        ContentVersion::Unknown => 0,
                    };
                if imported.contains_key(recording) {
                    continue;
                }
                let digest = decode_hash::<32>(&file.sha256)?;
                if let Some(path) = checked_digests
                    .entry(digest)
                    .or_insert_with(|| verified_imported_file(profile, journal, &digest, stop))
                {
                    imported.insert(recording.clone(), path.clone());
                    continue;
                }
                if !backend_ready || !eligible(file.audio_format, preference) {
                    continue;
                }
                let candidate = ReviewedTrack {
                    pin: saved.pin.clone(),
                    source_id: entry.source_id.clone(),
                    hash,
                    index: file.index as u32,
                    digest,
                    bytes: file.bytes,
                    format: file.audio_format,
                    recording: recording.clone(),
                };
                let best = choices
                    .entry(recording.clone())
                    .or_insert_with(|| candidate.clone());
                if compare(&candidate, best, preference).is_lt() {
                    *best = candidate;
                }
            }
        }
    }
    check_stop(stop)?;
    for (recording, bits) in versions {
        if bits == 3 {
            choices.remove(&recording);
            imported.remove(&recording);
        }
    }
    Ok(ReviewedChoices { choices, imported })
}

fn verified_imported_file(
    profile: &Path,
    journal: Option<&OfflineJournal>,
    digest: &[u8; 32],
    stop: &AtomicBool,
) -> Option<PathBuf> {
    let path = journal?.imported_path(digest).ok()??;
    offline_collection_local(profile, &path, stop)
}

fn available_backend(torrent: &TorrentManifest) -> bool {
    #[cfg(any(
        all(target_os = "linux", feature = "bundled-torrent-worker"),
        all(
            target_os = "windows",
            target_arch = "x86_64",
            feature = "windows-torrent-worker"
        )
    ))]
    if super::TransferBackend::for_new_admission(true) == super::TransferBackend::BundledLoopback {
        return torrent.check_bundled_policy().is_ok();
    }
    let _ = torrent;
    true
}

fn eligible(format: Option<DeclaredAudioFormat>, preference: QualityPreference) -> bool {
    match preference {
        QualityPreference::Ask => false,
        QualityPreference::Lossless => format.is_some_and(DeclaredAudioFormat::lossless_container),
        QualityPreference::Maximum | QualityPreference::SpaceSaver => true,
    }
}

fn compare(left: &ReviewedTrack, right: &ReviewedTrack, preference: QualityPreference) -> Ordering {
    let format = |value: Option<DeclaredAudioFormat>| match value {
        Some(format) if format.lossless_container() => 0u8,
        None => 1,
        Some(_) => 2,
    };
    let ordering = if preference == QualityPreference::SpaceSaver {
        left.bytes.cmp(&right.bytes)
    } else {
        format(left.format).cmp(&format(right.format))
    };
    ordering
        .then_with(|| left.pin.cmp(&right.pin))
        .then_with(|| left.source_id.cmp(&right.source_id))
        .then_with(|| left.index.cmp(&right.index))
}

pub(crate) fn confirm_collection_offline(
    profile_dir: &Path,
    plan: &OfflineCollectionPlan,
    confirmed: bool,
) -> Result<OfflineCollectionResult, String> {
    if !confirmed {
        return Err("Confirm this offline collection before allowing any transfer".into());
    }
    let profile = profile_dir.canonicalize().map_err(super::err)?;
    if profile != plan.profile {
        return Err("This offline preparation belongs to a different profile".into());
    }
    let mut batches = BTreeMap::<(&str, &str), Vec<&ReviewedTrack>>::new();
    let journal = OfflineJournal::open(&profile).ok().flatten();
    let stop = AtomicBool::new(false);
    let mut skipped = 0;
    for item in &plan.additions {
        if verified_imported_file(&profile, journal.as_ref(), &item.digest, &stop).is_some() {
            skipped += 1;
            continue;
        }
        batches
            .entry((&item.pin, &item.source_id))
            .or_default()
            .push(item);
    }
    let mut queued = Vec::new();
    let mut existing = 0;
    let mut needs_attention = false;
    for ((pin, source_id), items) in batches {
        match admit_batch(&profile, pin, source_id, &items) {
            Ok(accepted) => {
                needs_attention |= accepted.followup.is_err();
                for job in accepted.jobs {
                    match job.disposition {
                        AdmissionDisposition::Queued | AdmissionDisposition::Requeued => {
                            queued.push(job.id);
                        }
                        AdmissionDisposition::Existing => existing += 1,
                    }
                }
            }
            Err(_) => skipped += items.len(),
        }
    }
    queued.sort_unstable();
    queued.dedup();
    Ok(OfflineCollectionResult {
        queued,
        existing,
        skipped,
        needs_attention,
    })
}

fn admit_batch(
    profile: &Path,
    pin: &str,
    source_id: &str,
    items: &[&ReviewedTrack],
) -> Result<AcceptedJobs, String> {
    let (catalog, _) = load_catalog(profile, pin)?;
    let approved = catalog.approve(pin, source_id, true, false)?;
    let hash = decode_hash::<20>(approved.info_hash())?;
    if items.iter().any(|item| {
        item.hash != hash
            || approved.file(item.index as usize).is_none_or(|file| {
                file.bytes != item.bytes
                    || file.provider_recording.as_ref() != Some(&item.recording)
                    || decode_hash::<32>(&file.sha256).ok() != Some(item.digest)
            })
    }) {
        return Err("The reviewed files no longer match the offline preparation".into());
    }
    let preview = catalog_preview(&catalog, PreviewOrigin::Registered);
    drop(catalog);
    let indices = items.iter().map(|item| item.index).collect::<Vec<_>>();
    accept_with_receipt(profile, &preview, source_id, pin, &indices, true)
}

fn check_stop(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(AtomicOrdering::Acquire) {
        Err("Offline preparation was cancelled".into())
    } else {
        Ok(())
    }
}
