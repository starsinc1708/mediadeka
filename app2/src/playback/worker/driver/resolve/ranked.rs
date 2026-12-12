use super::*;
use crate::playback::AudioSource;

impl Decision<'_> {
    pub(super) fn prepare(
        &mut self,
        store: &Store,
        entry: &QueueEntry,
        preference: &SourcePreference,
    ) -> Result<Option<Resolved>, Failure> {
        self.check_cancelled()?;
        match preference {
            SourcePreference::Ranked { .. } => {
                return Ok(match self.ranked(store, entry, preference, None, || {})? {
                    Some(Route::Ready(input)) => Some(*input),
                    _ => None,
                });
            }
            SourcePreference::Only(_) => return Ok(None),
            SourcePreference::StrictProfile(provider, profile)
            | SourcePreference::ProfilePriority(provider, profile) => {
                if let Some(account) = profile
                    .as_deref()
                    .and_then(|id| active_account(store, *provider, id))
                {
                    if let Some(cache) = cached_selection(store, entry, self).filter(|item| {
                        item.account
                            .as_ref()
                            .is_some_and(|owner| owner.same_binding(&account))
                    }) {
                        return Ok(Some(cache));
                    }
                    for (candidate, reason) in known_sources(store, entry, self) {
                        if matches!(&candidate, Candidate::Provider {provider: p, profile, ..} if p == provider && *profile == account.profile.id)
                            && let Some(input) =
                                self.direct(store, entry, candidate, reason, &mut None)?
                        {
                            return Ok(Some(input));
                        }
                    }
                }
                if preference.strict_target().is_some() {
                    return Ok(None);
                }
            }
            SourcePreference::Priority(priority) => self.priority = *priority,
            SourcePreference::Automatic => {}
        }
        if is_opensubsonic_track(&entry.playlist, &entry.track) {
            return self.streams(store, entry, None);
        }
        if let Some(Media::File(path)) = &entry.track.media {
            return explicit_selection(
                self,
                Some(store),
                entry,
                &SourceKey::Local(path.clone()),
                None,
            );
        }
        if self.priority == SourcePriority::PreferInternal
            && let Some(recording) = sound::recording(&entry.playlist, &entry.track)
            && provider_mode(recording.provider) != PlaybackMode::Internal
        {
            for (candidate, reason) in known_sources(store, entry, self) {
                if matches!(&candidate, Candidate::Provider {provider, ..} if provider_mode(*provider) == PlaybackMode::Internal)
                    && let Some(input) = self.direct(store, entry, candidate, reason, &mut None)?
                {
                    return Ok(Some(input));
                }
            }
        }
        if let Some(local) = self
            .matching_selection(store, entry)
            .or_else(|| cached_selection(store, entry, self))
            .or_else(|| self.link(entry, Some(store)))
        {
            return Ok(Some(local));
        }
        self.streams(store, entry, None)
    }

    pub(super) fn ranked(
        &mut self,
        store: &Store,
        entry: &QueueEntry,
        preference: &SourcePreference,
        mut prepared: Option<Resolved>,
        download_started: impl FnOnce(),
    ) -> Result<Option<Route>, Failure> {
        let SourcePreference::Ranked {
            original,
            ref settings,
            uncensored,
        } = *preference
        else {
            return Ok(None);
        };
        let mut notify = Some(download_started);
        self.check_cancelled()?;
        let recording = sound::recording(&entry.playlist, &entry.track);
        let origin = recording.as_ref().map(|track| track.provider);
        let direct_file = match &entry.track.media {
            Some(Media::File(path)) => Some((
                path,
                local_original::requires_current_profile_proof(Some(store), path),
            )),
            _ => None,
        };
        let first = if original {
            if matches!(entry.track.media, Some(Media::Url(_))) {
                let link = self.link(entry, Some(store));
                if link.is_some() || !settings.fallback {
                    return Ok(link.map(|input| self.ready_route(input)));
                }
            }
            origin.map(AudioSource::Provider).or_else(|| {
                direct_file.map(|(_, managed)| {
                    if managed {
                        AudioSource::Torrent
                    } else {
                        AudioSource::Local
                    }
                })
            })
        } else {
            None
        };
        let order = first.into_iter().chain(
            settings
                .order
                .iter()
                .copied()
                .filter(|item| Some(*item) != first),
        );
        let mut candidates = None;
        let mut files = None;
        let mut isrc = None;
        let mut cache = if origin == Some(ProviderId::OpenSubsonic) {
            None
        } else {
            cached_selection(store, entry, self)
        };
        for source in order.take(if settings.fallback { usize::MAX } else { 1 }) {
            self.check_cancelled()?;
            match source {
                AudioSource::Local | AudioSource::Torrent => {
                    let managed = source == AudioSource::Torrent;
                    let paths = files.get_or_insert_with(|| {
                        let mut paths = self.matching_files(store, entry);
                        if let Some((path, _)) = direct_file {
                            paths.insert(0, path.clone());
                        }
                        paths
                    });
                    for path in paths.iter() {
                        let candidate = if direct_file.is_some_and(|(file, _)| file == path) {
                            Candidate::File
                        } else {
                            Candidate::MatchedFile(path.clone())
                        };
                        if self.rejected(&candidate)
                            || local_original::requires_current_profile_proof(Some(store), path)
                                != managed
                        {
                            continue;
                        }
                        self.check_cancelled()?;
                        if managed
                            && candidate != Candidate::File
                            && !store
                                .acquired_playlist_track(path)
                                .ok()
                                .flatten()
                                .is_some_and(|(_, _, local)| {
                                    sound::same_managed_edition(&entry.track, &local)
                                })
                        {
                            continue;
                        }
                        let result = if managed {
                            local_original::select(store, entry, path, candidate, self.cancelled)
                        } else {
                            local_selection(entry, path, candidate, Some(store))
                        };
                        match result {
                            Ok(file) => return Ok(Some(self.ready_route(file))),
                            Err(error) => self.note(error),
                        }
                    }
                }
                AudioSource::Provider(provider) => {
                    if origin == Some(ProviderId::OpenSubsonic) && origin != Some(provider) {
                        continue;
                    }
                    if uncensored
                        && provider == ProviderId::YandexMusic
                        && origin == Some(provider)
                        && let Some(input) = self.uncensored(store, entry, &mut prepared)?
                    {
                        return Ok(Some(self.ready_route(input)));
                    }
                    if let Some(hit) = cache.take_if(|hit| {
                        hit.account
                            .as_ref()
                            .is_some_and(|owner| owner.provider == provider)
                    }) {
                        return Ok(Some(self.ready_route(hit)));
                    }
                    let known = candidates.get_or_insert_with(|| known_sources(store, entry, self));
                    let mut found = false;
                    for (candidate, evidence) in known.iter() {
                        if !matches!(candidate, Candidate::Provider { provider: p, .. } if *p == provider)
                        {
                            continue;
                        }
                        found = true;
                        if let Some(input) =
                            self.direct(store, entry, candidate.clone(), evidence, &mut prepared)?
                        {
                            return Ok(Some(self.ready_route(input)));
                        }
                    }
                    if !found
                        && origin.is_some()
                        && origin != Some(provider)
                        && provider != ProviderId::OpenSubsonic
                        && let Ok(Some(account)) = store.preferred_account(provider)
                    {
                        let ready = prepared.as_ref().filter(|item| {
                            matches!(&item.candidate, Candidate::Provider {provider: target, profile, ..}
                                if *target == provider && *profile == account.profile.id)
                                && item.account.as_ref().is_some_and(|owner| owner.same_binding(&account))
                        });
                        let candidate = if let Some(ready) = ready {
                            ready.candidate.clone()
                        } else {
                            let wanted = isrc.get_or_insert_with(|| {
                                sound::recording_isrc(
                                    store,
                                    &entry.playlist,
                                    &entry.track,
                                    self.cancelled,
                                )
                            });
                            let Ok(Some(wanted)) = wanted else { continue };
                            match sound::find_isrc(
                                store,
                                account,
                                &entry.track,
                                wanted,
                                self.cancelled,
                            ) {
                                Ok(Some(stream)) => Candidate::Provider {
                                    provider,
                                    profile: stream.profile,
                                    id: stream.id,
                                },
                                Ok(None) => continue,
                                Err(error) => {
                                    self.note(error);
                                    continue;
                                }
                            }
                        };
                        if let Some(input) =
                            self.direct(store, entry, candidate, "ISRC", &mut prepared)?
                        {
                            return Ok(Some(self.ready_route(input)));
                        }
                    }
                    if matches!(self.preparation, Preparation::Playback)
                        && !self.downloads.is_empty()
                        && let Some(route) = album::ranked_original(store, entry, self, || {
                            if let Some(notify) = notify.take() {
                                notify();
                            }
                        })?
                    {
                        return Ok(Some(route));
                    }
                }
            }
        }
        self.check_cancelled()?;
        Ok(if settings.fallback {
            cache
                .or_else(|| self.link(entry, Some(store)))
                .map(|input| self.ready_route(input))
        } else {
            None
        })
    }

    fn ready_route(&self, input: Resolved) -> Route {
        Route::Ready(Box::new(self.accept(input)))
    }
}
