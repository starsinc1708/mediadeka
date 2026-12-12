use super::{
    matching::{Link, available, key, take},
    preview::list_key,
    *,
};
use crate::{
    music::{CatalogId, likes::LikeIdentity},
    providers::{ErrorKind, ProviderError},
};
use std::collections::{HashMap, HashSet};

fn identity(a: &Account, t: &Track) -> LikeIdentity {
    LikeIdentity {
        provider: Some(a.provider),
        profile: Some(a.profile.id.clone()),
        id: t.id.clone(),
    }
}

fn catalog() -> Result<CatalogId> {
    let mut raw = [0; 16];
    getrandom::fill(&mut raw).map_err(message)?;
    let bytes = u128::from_be_bytes(raw);
    CatalogId::parse(&format!("{bytes:032x}"))
        .ok_or_else(|| crate::tr!("transfer.invalid").to_owned())
}

pub(super) fn missing(
    rows: &[Row],
    to: usize,
    existing: &[TransferTrack],
    likes: bool,
) -> Vec<String> {
    let mut counts = available(existing, to);
    let mut seen = HashSet::new();
    rows.iter()
        .filter_map(Row::choice)
        .filter(|track| !likes || seen.insert(key(to, &track.id)))
        .filter(|track| !take(&mut counts, to, &track.id))
        .map(|track| track.id.clone())
        .collect()
}

pub(super) fn insertions(
    rows: &[Row],
    to: usize,
    existing: &[TransferTrack],
    limit: usize,
) -> Vec<(usize, Vec<String>)> {
    let desired = rows.iter().filter_map(Row::choice).collect::<Vec<_>>();
    let mut next = existing.iter().filter_map(|t| t.id.as_deref()).peekable();
    let mut result = Vec::<(usize, Vec<String>)>::new();
    for (position, track) in desired.iter().enumerate() {
        if next
            .peek()
            .is_some_and(|id| key(to, id) == key(to, &track.id))
        {
            next.next();
        } else if let Some((start, batch)) = result.last_mut()
            && batch.len() < limit
            && *start + batch.len() == position
        {
            batch.push(track.id.clone());
        } else {
            result.push((position, vec![track.id.clone()]));
        }
    }
    if next.peek().is_some() || existing.iter().any(|t| t.id.is_none()) {
        return missing(rows, to, existing, false)
            .chunks(limit)
            .enumerate()
            .map(|(i, batch)| (existing.len() + i * limit, batch.to_vec()))
            .collect();
    }
    result
}

#[derive(Serialize, Deserialize)]
struct Sending {
    position: usize,
    ids: Vec<String>,
}

impl Sending {
    fn visible(&self, list: &Destination, to: usize) -> bool {
        list.tracks
            .get(self.position..self.position.saturating_add(self.ids.len()))
            .is_some_and(|slice| {
                slice.iter().zip(&self.ids).all(|(track, id)| {
                    track
                        .id
                        .as_deref()
                        .is_some_and(|actual| key(to, actual) == key(to, id))
                })
            })
    }
}

struct Destination {
    id: Option<String>,
    tracks: Vec<TransferTrack>,
    revision: Option<String>,
}

impl Engine<'_> {
    fn remember(&mut self, plan: &Plan) -> Result<()> {
        let mut links = HashMap::<String, Link>::new();
        let mut conflicts = HashSet::new();
        for group in &plan.groups {
            let from = group.from;
            for row in &plan.rows[group.rows.clone()] {
                let Some(target) = row.choice() else { continue };
                let source = &row.source;
                let item = key(from, &source.id);
                if row.status == Status::Ambiguous {
                    let a = &self.accounts[from];
                    let b = &self.accounts[1 - from];
                    let source = identity(a, source);
                    let target = identity(b, target);
                    let account = b.clone();
                    crate::music::likes::database(&self.store, move |store| {
                        store.remember_track_confirmation(&source, &target, &account)
                    })
                    .map_err(message)?;
                }
                let reverse = key(1 - from, &target.id);
                let current = self.journal.get::<Link>("match", &item).map_err(message)?;
                if current
                    .as_ref()
                    .is_some_and(|link| link.target.id == target.id)
                {
                    continue;
                }
                let catalog = match links.get(&reverse) {
                    Some(link) => link.catalog.clone(),
                    None => catalog()?,
                };
                for (id, a, b) in [(item, source, target), (reverse, target, source)] {
                    if links.get(&id).is_some_and(|link| link.target.id != b.id) {
                        conflicts.insert(id);
                    } else {
                        links.insert(
                            id,
                            Link {
                                catalog: catalog.clone(),
                                source: a.clone(),
                                target: b.clone(),
                            },
                        );
                    }
                }
            }
        }
        let values = links
            .iter()
            .filter(|(k, _)| !conflicts.contains(*k))
            .map(|(k, v)| serde_json::to_string(v).map(|s| (k.as_str(), s)))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(message)?;
        self.journal.save("match", values).map_err(message)
    }

    fn destination(&self, to: usize, id: Option<&str>) -> Result<Destination> {
        let api = &self.api[to];
        match id {
            Some(id) => {
                let list = api.playlist(id, self.cancel).map_err(message)?;
                if !list.playlist.owned {
                    return Err(crate::tr!("transfer.invalid").into());
                }
                Ok(Destination {
                    id: Some(id.to_owned()),
                    tracks: list.tracks,
                    revision: list.revision,
                })
            }
            None => Ok(Destination {
                id: None,
                tracks: api.likes(self.cancel).map_err(message)?,
                revision: None,
            }),
        }
    }

    fn playlist_id(
        &mut self,
        from: usize,
        list: &TransferPlaylist,
        report: &mut Report,
    ) -> Result<String> {
        let item = list_key(from, &list.id);
        let api = &self.api[1 - from];
        let id = if let Some(id) = self
            .journal
            .get::<String>("playlist", &item)
            .map_err(message)?
        {
            id
        } else {
            self.guard()?;
            let staged = self
                .journal
                .get::<String>("creating", &item)
                .map_err(message)?;
            let id = if let Some(token) = staged {
                let mut found = api
                    .playlists(self.cancel)
                    .map_err(message)?
                    .into_iter()
                    .filter(|p| p.owned && p.title == token);
                let Some(created) = found.next() else {
                    if !self.journal.recent("creating", &item).map_err(message)? {
                        self.journal.remove("creating", &item).map_err(message)?;
                    }
                    return Err(crate::tr!("transfer.uncertain").into());
                };
                if found.next().is_some() {
                    return Err(crate::tr!("transfer.uncertain").into());
                }
                created.id
            } else {
                let token = format!("Mediadeka · {}", catalog()?);
                self.journal
                    .put("creating", &item, &token)
                    .map_err(message)?;
                match api.create_playlist(&token, None, self.cancel) {
                    Ok(id) => id,
                    Err(error) => {
                        if matches!(
                            error.kind,
                            ErrorKind::Rejected
                                | ErrorKind::Expired
                                | ErrorKind::InvalidInput
                                | ErrorKind::RateLimited { .. }
                                | ErrorKind::Cancelled
                                | ErrorKind::Revoked
                        ) {
                            self.journal.remove("creating", &item).map_err(message)?;
                        }
                        return Err(message(error));
                    }
                }
            };
            self.journal.put("playlist", &item, &id).map_err(message)?;
            id
        };
        if self
            .journal
            .get::<String>("creating", &item)
            .map_err(message)?
            .is_some()
        {
            self.guard()?;
            api.set_playlist_title(&id, &list.title, self.cancel)
                .map_err(message)?;
            self.journal.remove("creating", &item).map_err(message)?;
        }
        if let Some(description) = list.description.as_deref().filter(|s| !s.is_empty())
            && self
                .journal
                .get::<bool>("description", &item)
                .map_err(message)?
                .is_none()
        {
            self.guard()?;
            match api.set_playlist_description(&id, description, self.cancel) {
                Ok(()) => self
                    .journal
                    .put("description", &item, &true)
                    .map_err(message)?,
                Err(error) => report.errors.push(format!("{} · {error}", list.title)),
            }
        }
        if let Some(cover) = list.artwork.as_deref()
            && self
                .journal
                .get::<bool>("cover", &item)
                .map_err(message)?
                .is_none()
        {
            self.guard()?;
            match api.set_playlist_cover(&id, cover, self.cancel) {
                Ok(supported) => self
                    .journal
                    .put("cover", &item, &supported)
                    .map_err(message)?,
                Err(error) => report.errors.push(format!("{} · {error}", list.title)),
            }
        }
        Ok(id)
    }

    fn ensure_sync(&self, plan: &Plan, automatic: bool) -> Result<()> {
        self.guard()?;
        if automatic
            && self
                .journal
                .get::<Option<Direction>>("sync", "")
                .map_err(message)?
                .flatten()
                != Some(plan.request.direction)
        {
            return Err(crate::tr!("storage.import-canceled").into());
        }
        Ok(())
    }

    pub(super) fn apply(
        &mut self,
        plan: &Plan,
        progress: Progress<'_>,
        automatic: bool,
    ) -> Result<Report> {
        if self.profiles() != plan.profiles {
            return Err(crate::tr!("playlist-backend.account-changed").into());
        }
        self.ensure_sync(plan, automatic)?;
        if !automatic {
            self.journal
                .put("pending", "", &plan.request)
                .map_err(message)?
        }
        self.remember(plan)?;
        let mut report = Report::default();
        progress(0, plan.rows.len());
        for group in &plan.groups {
            self.refresh_access()?;
            self.ensure_sync(plan, automatic)?;
            let result = self.send_group(plan, group, progress, automatic, &mut report);
            if let Err(error) = result {
                check(self.cancel)?;
                report.errors.push(format!(
                    "{} · {error}",
                    group.playlist.as_ref().map_or_else(
                        || self.accounts[group.from].provider.display_name(),
                        |p| p.title.as_str()
                    )
                ));
                break;
            }
        }
        if !automatic && report.errors.is_empty() {
            self.journal
                .put("pending", "", &None::<Request>)
                .map_err(message)?
        }
        Ok(report)
    }

    fn send_group(
        &mut self,
        plan: &Plan,
        group: &Group,
        progress: Progress<'_>,
        automatic: bool,
        report: &mut Report,
    ) -> Result<()> {
        let to = 1 - group.from;
        let rows = &plan.rows[group.rows.clone()];
        let id = group
            .playlist
            .as_ref()
            .map(|list| self.playlist_id(group.from, list, report))
            .transpose()?;
        let mut destination = self.destination(to, id.as_deref())?;
        let api = &self.api[to];
        let batches = if id.is_some() {
            insertions(rows, to, &destination.tracks, api.append_limit())
        } else {
            missing(rows, to, &destination.tracks, true)
                .chunks(api.likes_limit())
                .map(|batch| (0, batch.to_vec()))
                .collect()
        };
        let mut done = rows.len() - batches.iter().map(|(_, b)| b.len()).sum::<usize>();
        report.skipped += done;
        progress(group.rows.start + done, plan.rows.len());
        let item = list_key(group.from, id.as_deref().unwrap_or(""));
        if let Some(sent) = self
            .journal
            .get::<Sending>("sending", &item)
            .map_err(message)?
        {
            if id.is_some()
                && !sent.visible(&destination, to)
                && self.journal.recent("sending", &item).map_err(message)?
            {
                return Err(crate::tr!("transfer.awaiting").to_owned());
            }
            self.journal.remove("sending", &item).map_err(message)?;
        }
        for (position, batch) in batches {
            self.refresh_access()?;
            self.ensure_sync(plan, automatic)?;
            self.journal
                .put(
                    "sending",
                    &item,
                    &Sending {
                        position,
                        ids: batch.clone(),
                    },
                )
                .map_err(message)?;
            let result = send(&self.api[to], &destination, &batch, position, self.cancel);
            match result {
                Ok(revision) => destination.revision = revision,
                Err(error) => {
                    check(self.cancel)?;
                    if matches!(
                        error.kind,
                        ErrorKind::RateLimited { .. }
                            | ErrorKind::Expired
                            | ErrorKind::Revoked
                            | ErrorKind::Rejected
                            | ErrorKind::InvalidInput
                    ) {
                        self.journal.remove("sending", &item).map_err(message)?;
                        return Err(message(error));
                    }
                    let actual = self.destination(to, id.as_deref())?;
                    let remaining = missing(rows, to, &actual.tracks, id.is_none());
                    let confirmed = rows
                        .len()
                        .saturating_sub(done + remaining.len())
                        .min(batch.len());
                    report.added += confirmed;
                    progress(group.rows.start + done + confirmed, plan.rows.len());
                    if !remaining.is_empty() {
                        return Err(message(error));
                    }
                    self.journal.remove("sending", &item).map_err(message)?;
                    return Ok(());
                }
            }

            done += batch.len();
            report.added += batch.len();
            self.journal.remove("sending", &item).map_err(message)?;
            progress(group.rows.start + done, plan.rows.len());
        }
        Ok(())
    }
}

fn send(
    api: &TransferProvider,
    destination: &Destination,
    batch: &[String],
    position: usize,
    cancel: &AtomicBool,
) -> std::result::Result<Option<String>, ProviderError> {
    match &destination.id {
        Some(id) => api.append(id, batch, destination.revision.as_deref(), position, cancel),
        None => api.save_likes(batch, cancel).map(|()| None),
    }
}
