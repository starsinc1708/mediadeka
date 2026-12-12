use super::{
    matching::{available, key, take},
    preview::list_key,
    *,
};
use crate::{
    music::CatalogId,
    providers::{ErrorKind, ProviderError},
};
use std::collections::HashSet;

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
    #[serde(default)]
    minimum_length: usize,
}

impl Sending {
    fn visible(&self, list: &Destination, to: usize) -> bool {
        list.tracks.len() >= self.minimum_length
            && list
                .tracks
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
    fn destination(&self, to: usize, id: Option<&str>) -> Result<Destination> {
        let api = &self.api[to];
        match id {
            Some(id) => {
                let list = api.editable_playlist(id, self.cancel).map_err(message)?;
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
            let allocated = self
                .journal
                .get::<String>("allocated", &item)
                .map_err(message)?;
            let id = if let Some(token) = staged.as_deref()
                && allocated.is_none()
            {
                let mut found = api
                    .playlists(self.cancel)
                    .map_err(message)?
                    .into_iter()
                    .filter(|p| p.owned && p.title == token && p.private != Some(false));
                let Some(created) = found.next() else {
                    return Err(crate::tr!("transfer.uncertain").into());
                };
                if found.next().is_some() {
                    return Err(crate::tr!("transfer.uncertain").into());
                }
                created.id
            } else {
                let token = match staged {
                    Some(token) => token,
                    None if allocated.is_none() => format!("Mediadeka · {}", catalog()?),
                    None => return Err(crate::tr!("transfer.uncertain").into()),
                };
                check(self.cancel)?;
                self.journal
                    .put("creating", &item, &token)
                    .map_err(message)?;
                let description = list
                    .description
                    .as_deref()
                    .filter(|s| from == 1 && !s.is_empty() && s.chars().count() <= 300);
                let checkpoint = |id: &str| {
                    if id.is_empty() {
                        return Ok(());
                    }
                    self.journal
                        .put("allocated", &item, id)
                        .map_err(|_| ProviderError {
                            kind: ErrorKind::InvalidResponse,
                            message: crate::tr!("transfer.uncertain").into(),
                        })
                };
                match api.create_tracked(
                    &token,
                    description,
                    self.cancel,
                    allocated.as_deref(),
                    checkpoint,
                ) {
                    Ok(id) => {
                        if description.is_some() {
                            self.journal
                                .put("description", &item, &true)
                                .map_err(message)?;
                        }
                        id
                    }
                    Err(error) => {
                        if self
                            .journal
                            .get::<String>("allocated", &item)
                            .map_err(message)?
                            .is_none()
                            && matches!(
                                error.kind,
                                ErrorKind::Rejected
                                    | ErrorKind::Expired
                                    | ErrorKind::InvalidInput
                                    | ErrorKind::RateLimited { .. }
                                    | ErrorKind::QuotaExceeded
                                    | ErrorKind::Revoked
                            )
                        {
                            self.journal.remove("creating", &item).map_err(message)?;
                        }
                        return Err(message(error));
                    }
                }
            };
            self.journal.put("playlist", &item, &id).map_err(message)?;
            id
        };
        let mut verified = false;
        if self
            .journal
            .get::<String>("creating", &item)
            .map_err(message)?
            .is_some()
        {
            self.guard()?;
            let created = api.editable_playlist(&id, self.cancel).map_err(message)?;
            if created.playlist.private == Some(false)
                || (api.uses_native_playlists() && created.playlist.private != Some(true))
            {
                return Err(crate::tr!("transfer.uncertain").into());
            }
            verified = true;
            api.set_playlist_title(&id, &list.title, self.cancel)
                .map_err(message)?;
            self.journal.remove("allocated", &item).map_err(message)?;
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
            if !verified {
                api.editable_playlist(&id, self.cancel).map_err(message)?;
                verified = true;
            }
            match api.set_playlist_description(&id, description, self.cancel) {
                Ok(()) => self
                    .journal
                    .put("description", &item, &true)
                    .map_err(message)?,
                Err(error)
                    if matches!(
                        error.kind,
                        ErrorKind::QuotaExceeded | ErrorKind::RateLimited { .. }
                    ) =>
                {
                    return Err(message(error));
                }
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
            if !verified {
                api.editable_playlist(&id, self.cancel).map_err(message)?;
            }
            match api.set_playlist_cover(&id, cover, self.cancel) {
                Ok(supported) => self
                    .journal
                    .put("cover", &item, &supported)
                    .map_err(message)?,
                Err(error)
                    if matches!(
                        error.kind,
                        ErrorKind::QuotaExceeded | ErrorKind::RateLimited { .. }
                    ) =>
                {
                    return Err(message(error));
                }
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
        let mut report = Report::default();
        let result = self.execute(plan, progress, automatic, &mut report);
        if let Err(error) = &result {
            report.errors.push(error.clone());
        }
        let clear_pending = !automatic && result.is_ok() && report.errors.is_empty();
        self.record_history(&plan.request, &report, automatic, clear_pending)?;
        if !automatic && self.cancel.load(Ordering::Acquire) {
            return Ok(report);
        }
        result.map(|()| report)
    }

    pub(super) fn record_history(
        &self,
        request: &Request,
        report: &Report,
        automatic: bool,
        clear_pending: bool,
    ) -> Result<()> {
        let now = chrono::Utc::now();
        let item = format!("{:020}:{}", now.timestamp_micros(), catalog()?);
        let entry = HistoryEntry {
            request: request.clone(),
            report: report.clone(),
            timestamp: now.timestamp(),
            automatic,
        };
        self.journal
            .record_history(&item, &entry, clear_pending)
            .map_err(message)
    }

    fn execute(
        &mut self,
        plan: &Plan,
        progress: Progress<'_>,
        automatic: bool,
        report: &mut Report,
    ) -> Result<()> {
        self.ensure_sync(plan, automatic)?;
        if !automatic {
            self.journal
                .put("pending", "", &plan.request)
                .map_err(message)?;
        }
        progress(0, plan.rows.len());
        for group in &plan.groups {
            self.refresh_access()?;
            self.ensure_sync(plan, automatic)?;
            if let Err(error) = self.send_group(plan, group, progress, automatic, report) {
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
        Ok(())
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
            if id.is_some() && !sent.visible(&destination, to) {
                return Err(crate::tr!("transfer.awaiting").to_owned());
            }
            self.journal.remove("sending", &item).map_err(message)?;
        }
        let mut previous: Option<Sending> = None;
        let mut length = destination.tracks.len();
        for (position, batch) in batches {
            self.refresh_access()?;
            self.ensure_sync(plan, automatic)?;
            length += batch.len();
            let sending = Sending {
                position,
                ids: batch,
                minimum_length: length,
            };
            self.journal
                .put("sending", &item, &sending)
                .map_err(message)?;
            let result = send(
                &self.api[to],
                &destination,
                &sending.ids,
                position,
                self.cancel,
            );
            match result {
                Ok(revision) => destination.revision = revision,
                Err(error) => {
                    if matches!(
                        error.kind,
                        ErrorKind::QuotaExceeded
                            | ErrorKind::RateLimited { .. }
                            | ErrorKind::Expired
                            | ErrorKind::Revoked
                            | ErrorKind::Rejected
                            | ErrorKind::InvalidInput
                    ) {
                        if let Some(accepted) = previous {
                            self.journal
                                .put("sending", &item, &accepted)
                                .map_err(message)?;
                        } else {
                            self.journal.remove("sending", &item).map_err(message)?;
                        }
                        return Err(message(error));
                    }
                    check(self.cancel)?;
                    let actual = self.destination(to, id.as_deref())?;
                    let remaining = missing(rows, to, &actual.tracks, id.is_none());
                    let confirmed = rows
                        .len()
                        .saturating_sub(done + remaining.len())
                        .min(sending.ids.len());
                    report.added += confirmed;
                    progress(group.rows.start + done + confirmed, plan.rows.len());
                    if !remaining.is_empty() || (id.is_some() && !sending.visible(&actual, to)) {
                        return Err(message(error));
                    }
                    self.journal.remove("sending", &item).map_err(message)?;
                    return Ok(());
                }
            }

            done += sending.ids.len();
            report.added += sending.ids.len();
            if id.is_some() {
                previous = Some(sending);
            } else {
                self.journal.remove("sending", &item).map_err(message)?;
            }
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
