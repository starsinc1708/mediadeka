use super::{
    choices::{self, Decision},
    matching::{Links, MatchMode, available, key, rank, take},
    *,
};
use crate::music::normalized;
use std::collections::{HashMap, HashSet};

struct Source {
    from: usize,
    playlist: Option<TransferPlaylist>,
    tracks: Vec<TransferTrack>,
    destination: Vec<TransferTrack>,
}

pub(super) fn list_key(from: usize, id: &str) -> String {
    format!("{from}:{id}")
}

impl Engine<'_> {
    fn sources(&mut self, request: &Request) -> Result<Vec<Source>> {
        let mut sources = vec![];
        let from = usize::from(request.direction == Direction::YandexToSpotify);
        if request.likes {
            let tracks = self.api[from].likes(self.cancel).map_err(message)?;
            let destination = self.api[1 - from].likes(self.cancel).map_err(message)?;
            if request.direction == Direction::Both {
                sources.push(Source {
                    from: 1,
                    playlist: None,
                    tracks: destination.clone(),
                    destination: tracks.clone(),
                });
            }
            sources.push(Source {
                from,
                playlist: None,
                tracks,
                destination,
            });
        }
        let mut selected = HashSet::new();
        for id in &request.playlists {
            self.refresh_access()?;
            self.guard()?;
            if !selected.insert(id) {
                continue;
            }
            let mut list = self.api[from].playlist(id, self.cancel).map_err(message)?;
            list.playlist.id = id.clone();
            let target = self
                .journal
                .get::<String>("playlist", &list_key(from, id))
                .map_err(message)?;
            let destination = match target {
                Some(target) => {
                    self.api[1 - from]
                        .editable_playlist(&target, self.cancel)
                        .map_err(message)?
                        .tracks
                }
                None => vec![],
            };
            sources.push(Source {
                from,
                playlist: Some(list.playlist),
                tracks: list.tracks,
                destination,
            });
        }
        Ok(sources)
    }

    pub(super) fn preview(&mut self, request: Request, progress: Progress<'_>) -> Result<Plan> {
        self.preview_with_mode(request, progress, MatchMode::Manual)
    }

    pub(super) fn preview_for_sync(
        &mut self,
        request: Request,
        progress: Progress<'_>,
    ) -> Result<Plan> {
        self.preview_with_mode(request, progress, MatchMode::BackgroundLikes)
    }

    fn preview_with_mode(
        &mut self,
        request: Request,
        progress: Progress<'_>,
        mode: MatchMode,
    ) -> Result<Plan> {
        if (!request.likes && request.playlists.is_empty())
            || (request.direction == Direction::Both && !request.playlists.is_empty())
        {
            return Err(crate::tr!("transfer.invalid").into());
        }
        let sources = self.sources(&request)?;
        let total = sources.iter().map(|s| s.tracks.len()).sum();
        let mut rows = Vec::with_capacity(total);
        let mut groups = Vec::new();
        let links = Links::load(self, mode)?;
        progress(0, total);
        for Source {
            from,
            playlist,
            tracks,
            destination,
        } in sources
        {
            let to = 1 - from;
            let mut counts = available(&destination, to);
            let mut index: HashMap<String, Vec<TransferTrack>> = HashMap::new();
            for track in destination {
                index
                    .entry(normalized(&track.title))
                    .or_default()
                    .push(track);
            }
            let start = rows.len();
            let collection = playlist
                .as_ref()
                .map(|list| list.title.clone())
                .unwrap_or_else(|| {
                    format!(
                        "{} → {}",
                        self.accounts[from].provider.display_name(),
                        self.accounts[to].provider.display_name()
                    )
                });
            let mut occurrences = HashMap::new();
            for track in tracks {
                check(self.cancel)?;
                let source = Track::from(&track);
                let local = index
                    .get(&normalized(&track.title))
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let version = choices::search_key(from, &track)?;
                let ordinal = occurrences.entry(version.clone()).or_insert(0);
                let context = choices::context(
                    &version,
                    playlist.as_ref().map(|list| list.id.as_str()),
                    *ordinal,
                )?;
                *ordinal += 1;
                let decision = self
                    .journal
                    .get::<Decision>("choice", &context)
                    .map_err(message)?;
                let (mut status, candidates) =
                    self.resolve(from, &track, local, &links, &version, decision.as_ref())?;
                if status == Status::Exact
                    && let Some(best) = candidates.first()
                    && !links.accepts_recording(from, &source, best)
                {
                    status = Status::Ambiguous;
                }
                let skipped = matches!(decision, Some(Decision::Skip));
                let selected = match &decision {
                    Some(saved @ Decision::Select(_)) => {
                        let found = saved.selected(&candidates).filter(|&index| {
                            links.accepts_saved_recording(from, &source, &candidates[index])
                        });
                        status = match (found, candidates.is_empty()) {
                            (Some(_), _) => Status::Ambiguous,
                            (None, false) => Status::Ambiguous,
                            (None, true) => Status::Missing,
                        };
                        found
                    }
                    Some(Decision::Skip) => {
                        if status == Status::Exact {
                            status = Status::Ambiguous;
                        }
                        None
                    }
                    None => (status == Status::Exact).then_some(0),
                };
                if let Some(i) = selected
                    && take(&mut counts, to, &candidates[i].id)
                {
                    status = Status::Present;
                }
                rows.push(Row {
                    collection: collection.clone(),
                    source,
                    candidates,
                    status,
                    selected,
                    skipped,
                    context,
                });
                progress(rows.len(), total);
            }
            groups.push(Group {
                from,
                playlist,
                rows: start..rows.len(),
            });
        }
        self.guard()?;
        let accounts = self
            .accounts
            .each_ref()
            .map(|a| format!("{} · {}", a.provider.display_name(), a.profile.name))
            .join(" ↔ ");
        Ok(Plan {
            playlist_names: groups
                .iter()
                .filter_map(|group| group.playlist.as_ref().map(|list| list.title.clone()))
                .collect(),
            request,
            rows,
            groups,
            accounts,
            profiles: self.profiles(),
        })
    }

    fn resolve(
        &mut self,
        from: usize,
        source: &TransferTrack,
        local: &[TransferTrack],
        links: &Links,
        version: &str,
        decision: Option<&Decision>,
    ) -> Result<(Status, Vec<Track>)> {
        let Some(id) = source.id.as_deref().filter(|id| !id.is_empty()) else {
            return Ok((Status::Missing, vec![]));
        };
        let item = key(from, id);
        let evidence = links.evidence(&item);
        let verify_choice = decision.filter(|saved| matches!(saved, Decision::Select(_)));
        if !local.is_empty() {
            let (status, hits) = rank(source, local, evidence);
            let resolved = if let Some(saved) = verify_choice {
                saved.selected(&hits).is_some()
            } else {
                status == Status::Exact
                    && (!links.requires_confirmed_recording()
                        || hits.first().is_some_and(|best| {
                            links.accepts_recording(from, &Track::from(source), best)
                        }))
            };
            if resolved {
                return Ok((status, hits));
            }
        }
        if source.title.trim().is_empty() {
            return Ok((Status::Missing, vec![]));
        }
        let cached = if verify_choice.is_some() {
            None
        } else {
            self.journal
                .get::<Vec<TransferTrack>>("search", version)
                .map_err(message)?
        };
        let mut candidates = match cached {
            Some(hits) => hits,
            None => {
                self.refresh_access()?;
                self.guard()?;
                let query = format!("{} {}", source.artists.join(" "), source.title);
                let hits = self.api[1 - from]
                    .search(query.trim(), self.cancel)
                    .map_err(message)?;
                self.journal
                    .put("search", version, &hits)
                    .map_err(message)?;
                hits
            }
        };
        candidates.extend_from_slice(local);
        Ok(rank(source, &candidates, evidence))
    }
}
