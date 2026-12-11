mod catalog;
mod controls;
mod preferences;
mod view;

#[cfg(all(test, feature = "capture", target_os = "windows"))]
mod native;

pub(super) use controls::like_button;
pub(super) use view::TrackLikeChoice;

use crate::{localization, tr, trf};

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{Context, FocusHandle, Task, Window};

use crate::{
    music::likes::{
        self, Destination, LikeIdentity, Match, RemoteIntent, StageError, State, Subject,
    },
    providers::ProviderId,
    storage::Store,
};

use super::MainView;
type Provider = Option<ProviderId>;
const LIKE_RATE_LIMIT_RETRIES: usize = 2;
const LIKE_RATE_LIMIT_WAIT: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::ui) enum LikeAction {
    Save,
    Remove,
    Check,
    Choose,
    Pending { marked: bool },
}

impl LikeAction {
    fn for_destinations(
        selected: impl IntoIterator<Item = Provider>,
        mut marked: impl FnMut(Provider) -> Option<bool>,
    ) -> Self {
        let mut selected = selected.into_iter().peekable();
        if selected.peek().is_none() {
            return Self::Choose;
        }
        let mut unmarked = false;
        let mut unknown = false;
        for provider in selected {
            match marked(provider) {
                Some(false) => unmarked = true,
                Some(true) => {}
                None => unknown = true,
            }
        }
        if unmarked {
            Self::Save
        } else if unknown {
            Self::Check
        } else {
            Self::Remove
        }
    }
}

fn effective_defaults(
    defaults: &[Provider],
    available: impl Fn(Provider) -> bool,
) -> Vec<Provider> {
    defaults
        .iter()
        .copied()
        .filter(|id| available(*id))
        .collect()
}

#[cfg(test)]
#[test]
fn quick_like_removes_only_when_every_default_is_marked() {
    let remote = Some(ProviderId::Jellyfin);
    let defaults = [None, remote];
    assert_eq!(
        LikeAction::for_destinations(defaults, |id| Some(id.is_none())),
        LikeAction::Save,
    );
    assert_eq!(
        LikeAction::for_destinations(defaults, |id| Some(id.is_some())),
        LikeAction::Save,
    );
    assert_eq!(
        LikeAction::for_destinations(defaults, |_| Some(true)),
        LikeAction::Remove,
    );
    assert_eq!(
        LikeAction::for_destinations(defaults, |id| id.is_none().then_some(true)),
        LikeAction::Check,
    );
}

#[cfg(test)]
#[test]
fn like_action_visits_every_destination_before_deciding() {
    let mut seen = 0;
    let action = LikeAction::for_destinations([None, Some(ProviderId::Jellyfin)], |id| {
        seen += 1;
        Some(id.is_some())
    });
    assert_eq!(seen, 2);
    assert_eq!(action, LikeAction::Save);
}

#[derive(Clone, Copy)]
pub(super) enum Gesture {
    Activate,
    Open,
    BeginPress,
    EndPress,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Presentation {
    Hidden,
    Modal,
    TrackSubmenu,
}

impl Presentation {
    fn for_like(quick: bool, defaults: &[Provider], settings_busy: bool) -> Self {
        if quick && !settings_busy && !defaults.is_empty() {
            Self::Hidden
        } else {
            Self::Modal
        }
    }
}

struct Dialog {
    subject: Subject,
    recordings: Vec<Subject>,
    presentation: Presentation,
    mark_revision: u64,
    return_focus: Option<FocusHandle>,
    choices: Option<Vec<Destination>>,
    named_errors: BTreeMap<Provider, String>,
    error: Option<String>,
    candidates: Option<(Destination, Vec<Match>)>,
    search: Option<(ProviderId, Work)>,
    status_checks: BTreeMap<ProviderId, Work>,
}

struct Work {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

struct PendingWrite {
    work: Work,
    profile: Option<String>,
    liked: bool,
    staging: bool,
    retry_at: Option<Instant>,
}

impl PendingWrite {
    fn mark_for(&self, profile: Option<&str>) -> Option<bool> {
        (self.profile.as_deref() == profile && !self.work.cancelled.load(Ordering::Relaxed))
            .then_some(self.liked)
    }

    fn retry_caption(&self) -> Option<String> {
        let delay = self.retry_at?.saturating_duration_since(Instant::now());
        let seconds = delay.as_secs() + u64::from(delay.subsec_nanos() > 0);
        (seconds > 0).then(|| {
            trf!(
                "likes.retry-after",
                seconds = localization::active().integer(seconds)
            )
        })
    }
}

#[derive(Clone)]
struct Mutation {
    recording: Option<Arc<Match>>,
    liked: bool,
    explicit_match: bool,
    resume: Option<RemoteIntent>,
}

#[derive(Clone)]
struct FailedWrite {
    row: Destination,
    mutation: Mutation,
}

struct CachedMark {
    liked: bool,
    revision: u64,
}

impl Drop for Work {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct LikeUi {
    defaults: Vec<Provider>,
    settings_error: Option<String>,
    settings_task: Option<Task<()>>,
    settings_saving: bool,
    cached_marks: HashMap<LikeIdentity, BTreeMap<Provider, CachedMark>>,
    mark_revision: u64,
    write_errors: HashMap<LikeIdentity, BTreeMap<Provider, String>>,
    failed_writes: HashMap<(LikeIdentity, Provider), FailedWrite>,
    accounts: BTreeMap<ProviderId, String>,
    writes: HashMap<(LikeIdentity, Provider), PendingWrite>,
    dialog: Option<Dialog>,
    loading: HashMap<LikeIdentity, Task<()>>,
    pressed: Option<Task<()>>,
    held: Option<LikeIdentity>,
    focus: Option<FocusHandle>,
}

impl LikeUi {
    fn next_mark_revision(&mut self) -> u64 {
        self.mark_revision += 1;
        self.mark_revision
    }

    fn cache_confirmed_marks(
        &mut self,
        identities: impl IntoIterator<Item = LikeIdentity>,
        provider: Provider,
        liked: bool,
    ) {
        let revision = self.next_mark_revision();
        for identity in identities {
            self.cached_marks
                .entry(identity)
                .or_default()
                .insert(provider, CachedMark { liked, revision });
        }
    }

    fn cache_mark_snapshot(
        &mut self,
        identity: LikeIdentity,
        revision: u64,
        snapshot: impl IntoIterator<Item = (Provider, bool)>,
    ) {
        const MARK_CACHE_LIMIT: usize = 128;
        if self.cached_marks.len() >= MARK_CACHE_LIMIT {
            self.cached_marks.retain(|_, marks| {
                marks.retain(|_, mark| mark.revision > revision);
                !marks.is_empty()
            });
            if self.cached_marks.len() >= MARK_CACHE_LIMIT
                && !self.cached_marks.contains_key(&identity)
            {
                return;
            }
        }
        let marks = self.cached_marks.entry(identity).or_default();
        marks.retain(|_, mark| mark.revision > revision);
        for (provider, liked) in snapshot {
            marks
                .entry(provider)
                .or_insert(CachedMark { liked, revision });
        }
    }

    pub(super) fn is_writing_local(&self) -> bool {
        self.settings_saving
            || self
                .writes
                .iter()
                .any(|((_, provider), write)| provider.is_none() || write.staging)
    }

    pub(super) fn is_writing_remote(&self) -> bool {
        self.writes.keys().any(|key| key.1.is_some())
    }

    fn profile(&self, provider: Provider) -> Option<&str> {
        provider.and_then(|provider| self.accounts.get(&provider).map(String::as_str))
    }

    fn pending_mark(
        &self,
        identity: &LikeIdentity,
        provider: Provider,
        profile: Option<&str>,
    ) -> Option<bool> {
        if self.writes.is_empty() {
            return None;
        }
        self.writes
            .get(&(identity.clone(), provider))?
            .mark_for(profile)
    }

    fn has_pending(&self, subject: &LikeIdentity) -> bool {
        self.writes.iter().any(|((identity, provider), write)| {
            identity == subject && write.mark_for(self.profile(*provider)).is_some()
        })
    }

    fn failed_write(&self, subject: &LikeIdentity, row: &Destination) -> Option<&FailedWrite> {
        self.failed_writes
            .get(&(subject.clone(), row.provider))
            .filter(|failure| failure.row.same_binding(row))
    }

    pub(super) fn cancel_account(&self, provider: ProviderId) {
        for ((_, destination), write) in &self.writes {
            if *destination == Some(provider) {
                write.work.cancelled.store(true, Ordering::Relaxed);
            }
        }
    }

    pub(super) fn remove_account(&mut self, provider: ProviderId) {
        self.writes
            .retain(|(_, destination), _| *destination != Some(provider));
        self.cached_marks.clear();
        self.loading.clear();
        self.dialog = None;
        self.write_errors.clear();
        self.failed_writes
            .retain(|(_, destination), _| *destination != Some(provider));
    }
}

impl MainView {
    pub(in crate::ui) fn like_defaults(&self) -> Vec<Option<ProviderId>> {
        self.likes.defaults.clone()
    }

    pub(in crate::ui) fn sync_like_accounts(&mut self, cx: &mut Context<Self>) {
        let accounts = self
            .state
            .home_view()
            .map_or_else(BTreeMap::new, |(home, _)| {
                home.accounts
                    .iter()
                    .map(|account| (account.provider, account.profile.id.clone()))
                    .collect()
            });
        if accounts == self.likes.accounts {
            return;
        }
        for provider in ProviderId::ALL {
            if self.likes.accounts.get(&provider) != accounts.get(&provider) {
                self.likes.remove_account(provider);
            }
        }
        self.likes.accounts = accounts;
        self.update_player_favorite(cx);
    }

    pub(in crate::ui) fn open_like_destinations(
        &mut self,
        subject: Subject,
        quick: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let presentation = Presentation::for_like(
            quick,
            &self.likes.defaults,
            self.likes.settings_task.is_some(),
        );
        self.open_like_picker(subject, Vec::new(), presentation, window, cx);
    }

    pub(in crate::ui) fn open_track_like_destinations(
        &mut self,
        subject: Subject,
        recordings: Vec<Subject>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_like_picker(subject, recordings, Presentation::TrackSubmenu, window, cx);
    }

    pub(in crate::ui) fn close_track_like_destinations(&mut self) {
        if let Some(dialog) = self
            .likes
            .dialog
            .take_if(|dialog| dialog.presentation == Presentation::TrackSubmenu)
        {
            self.likes.loading.remove(&dialog.subject.identity);
        }
    }

    fn open_like_picker(
        &mut self,
        subject: Subject,
        recordings: Vec<Subject>,
        presentation: Presentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disconnecting() || self.is_settings_login() {
            return;
        }
        let quick = presentation == Presentation::Hidden;
        let modal = presentation == Presentation::Modal;
        if presentation == Presentation::TrackSubmenu {
            self.likes.loading.remove(&subject.identity);
        }
        let pending_read = self.likes.loading.contains_key(&subject.identity);
        let pending_write = self.likes.has_pending(&subject.identity);
        if quick && (pending_read || pending_write) {
            return;
        }
        if presentation != Presentation::TrackSubmenu
            && !quick
            && (pending_read || pending_write)
            && let Some(dialog) = self.likes.dialog.as_mut()
            && dialog.subject.identity == subject.identity
        {
            dialog.presentation = presentation;
            if modal {
                self.focus_likes(window, cx);
            }
            cx.notify();
            return;
        }
        let mark_revision = self.likes.next_mark_revision();
        self.likes.dialog = Some(Dialog {
            subject: subject.clone(),
            recordings: recordings.clone(),
            presentation,
            mark_revision,
            return_focus: window.focused(cx),
            choices: None,
            named_errors: self
                .likes
                .write_errors
                .remove(&subject.identity)
                .unwrap_or_default(),
            error: None,
            candidates: None,
            search: None,
            status_checks: BTreeMap::new(),
        });
        if modal {
            self.focus_likes(window, cx);
        }
        if pending_read {
            cx.notify();
            return;
        }
        let identity = subject.identity.clone();
        let task = cx.spawn_in(window, async move |view, cx| {
            let requested = subject.clone();
            let result = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default().map_err(|error| error.to_string())?;
                    if recordings.is_empty() {
                        likes::destinations(&store, &requested)
                    } else {
                        likes::destinations_for_recordings(&store, &requested, &recordings)
                    }
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.likes.loading.remove(&subject.identity);
                view.show_like_destinations(subject, result, quick, window, cx);
                cx.notify();
            });
        });
        self.likes.loading.insert(identity, task);
        cx.notify();
    }

    fn show_like_destinations(
        &mut self,
        subject: Subject,
        result: Result<Vec<Destination>, String>,
        quick: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .likes
            .dialog
            .as_mut()
            .filter(|dialog| dialog.subject.identity == subject.identity);
        let rows = match result {
            Ok(rows) => rows,
            Err(error) => {
                if let Some(dialog) = current {
                    dialog.error = Some(error);
                    if dialog.presentation != Presentation::TrackSubmenu {
                        dialog.presentation = Presentation::Modal;
                        self.focus_likes(window, cx);
                    }
                }
                return;
            }
        };
        if let Some(dialog) = current {
            self.likes
                .failed_writes
                .retain(|(identity, provider), failure| {
                    *identity != subject.identity
                        || rows.iter().any(|row| {
                            row.provider == *provider
                                && row.can_retry()
                                && failure.row.same_binding(row)
                        })
                });
            dialog.choices = Some(rows.clone());
            self.cache_like_status(cx);
        }
        if quick
            && !self.likes.dialog.as_ref().is_some_and(|dialog| {
                dialog.subject.identity == subject.identity
                    && dialog.presentation != Presentation::Hidden
            })
        {
            self.apply_default_likes(subject, &rows, window, cx);
        }
        if self
            .likes
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.presentation != Presentation::Hidden)
        {
            self.check_unknown_like_marks(cx);
        }
    }

    fn apply_default_likes(
        &mut self,
        subject: Subject,
        rows: &[Destination],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let defaults = effective_defaults(&self.likes.defaults, |id| {
            rows.iter().any(|row| row.provider == id)
        });
        let selected = rows
            .iter()
            .filter(|row| defaults.contains(&row.provider))
            .collect::<Vec<_>>();
        let action = LikeAction::for_destinations(defaults, |id| {
            match &selected.iter().find(|row| row.provider == id)?.state {
                State::Local { liked } => Some(*liked),
                State::Ready { liked, .. } => *liked,
                State::Unmatched | State::Error(_) => None,
            }
        });
        if action == LikeAction::Choose {
            if let Some(dialog) = self.likes.dialog.as_mut()
                && dialog.subject.identity == subject.identity
                && dialog.presentation == Presentation::Hidden
            {
                dialog.presentation = Presentation::Modal;
                self.focus_likes(window, cx);
            }
            return;
        }
        let new_value = action != LikeAction::Remove;
        let retrying = selected
            .iter()
            .any(|row| self.likes.failed_write(&subject.identity, row).is_some());
        let needs_selection = selected
            .iter()
            .any(|row| matches!(row.state, State::Unmatched | State::Error(_)));
        if (needs_selection || retrying)
            && let Some(dialog) = self.likes.dialog.as_mut()
            && dialog.subject.identity == subject.identity
        {
            if dialog.presentation == Presentation::TrackSubmenu {
                return;
            }
            dialog.presentation = Presentation::Modal;
            self.focus_likes(window, cx);
        }
        if retrying {
            return;
        }
        if new_value {
            self.station_like_for_subject(&subject, cx);
        }
        for row in selected {
            let recording = match &row.state {
                State::Local { liked } if *liked != new_value => None,
                State::Ready { recording, liked } if *liked != Some(new_value) => {
                    Some(recording.clone())
                }
                _ => continue,
            };
            self.save_like(
                subject.clone(),
                row.clone(),
                Mutation {
                    recording,
                    liked: new_value,
                    explicit_match: false,
                    resume: None,
                },
                window,
                cx,
            );
        }
    }

    fn station_like_for_subject(&mut self, subject: &Subject, cx: &mut Context<Self>) {
        let key = self
            .player
            .read(cx)
            .current()
            .filter(|entry| {
                LikeIdentity::from_track(&entry.playlist, &entry.track).as_ref()
                    == Some(&subject.identity)
            })
            .map(|entry| (entry.playlist.clone(), entry.track.id.clone()));
        if let Some((key, id)) = key {
            self.station_like(&key, &id, cx);
        }
    }

    fn save_like(
        &mut self,
        subject: Subject,
        row: Destination,
        mutation: Mutation,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Mutation {
            recording,
            liked,
            explicit_match,
            resume,
        } = mutation;
        let key = (subject.identity.clone(), row.provider);
        if self.likes.writes.contains_key(&key) || self.disconnecting() {
            return;
        }
        self.likes.failed_writes.remove(&key);
        if let Some(dialog) = self
            .likes
            .dialog
            .as_mut()
            .filter(|dialog| dialog.subject.identity == subject.identity)
        {
            dialog.named_errors.remove(&row.provider);
        }
        let recording_aliases = self
            .likes
            .dialog
            .as_ref()
            .filter(|dialog| {
                row.provider.is_some()
                    && dialog.presentation == Presentation::TrackSubmenu
                    && dialog.subject.identity == subject.identity
            })
            .map_or_else(Vec::new, |dialog| {
                dialog
                    .recordings
                    .iter()
                    .filter(|recording| recording.identity != subject.identity)
                    .map(|recording| recording.identity.clone())
                    .collect()
            });
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        let cancelled_for_result = cancelled.clone();
        let tracked = key.clone();
        let profile = row.profile.clone();
        let started_row = row.clone();
        let mut finished_row = row.clone();
        let mut finished_recording = recording.clone();
        let staging = recording.is_some() && resume.is_none();
        let task = cx.spawn_in(window, async move |view, cx| {
            let mut retry_intent = None;
            let mut allow_retry = false;
            let result = match recording {
                Some(recording) => {
                    let staged = if let Some(intent) = resume {
                        Ok(intent)
                    } else {
                        let worker = if likes::needs_native_match(&recording) {
                            crate::runtime::network()
                        } else {
                            crate::runtime::database()
                        };
                        let stage_flag = flag.clone();
                        worker
                            .spawn(move || {
                                let store = Store::open_default()
                                    .map_err(|error| StageError::Retryable(error.to_string()))?;
                                likes::stage_remote_intent(
                                    &store,
                                    &row,
                                    &recording,
                                    liked,
                                    &stage_flag,
                                )
                            })
                            .await
                    };
                    let _ = view.update(cx, |view, cx| {
                        if let Some(write) = view.likes.writes.get_mut(&tracked)
                            && Arc::ptr_eq(&write.work.cancelled, &cancelled_for_result)
                        {
                            write.staging = false;
                        }
                        view.finish_shutdown(cx);
                    });
                    match staged {
                        Ok(mut intent) => {
                            let mut retries = LIKE_RATE_LIMIT_RETRIES;
                            let mut wait_until = None;
                            loop {
                                let subject = subject.clone();
                                let send_flag = flag.clone();
                                let (attempted, result) = crate::runtime::network()
                                    .spawn(move || {
                                        let result = Store::open_default()
                                            .map_err(|error| error.to_string().into())
                                            .and_then(|store| {
                                                likes::set_remote(
                                                    &store,
                                                    &subject,
                                                    &mut intent,
                                                    explicit_match,
                                                    &send_flag,
                                                )
                                            });
                                        (intent, result)
                                    })
                                    .await;
                                intent = attempted;
                                finished_row = intent.retry_destination(finished_row);
                                finished_recording = Some(Arc::new(intent.recording().clone()));
                                let error = match result {
                                    Ok(change) => break Ok(change),
                                    Err(error) => error,
                                };
                                allow_retry = error.retryable;
                                retry_intent = error.retryable.then(|| intent.clone());
                                let Some(retry_at) = error.retry_at else {
                                    break Err(error.message);
                                };
                                let deadline = *wait_until
                                    .get_or_insert_with(|| Instant::now() + LIKE_RATE_LIMIT_WAIT);
                                if flag.load(Ordering::Relaxed) {
                                    break Err(error.message);
                                }
                                if retries == 0 || retry_at > deadline {
                                    break Err(tr!("likes.spotify-rate-limited").into());
                                }
                                retries -= 1;
                                let _ = view.update(cx, |view, cx| {
                                    if let Some(write) = view.likes.writes.get_mut(&tracked)
                                        && Arc::ptr_eq(&write.work.cancelled, &cancelled_for_result)
                                    {
                                        write.retry_at = Some(retry_at);
                                        cx.notify();
                                    }
                                });
                                while !flag.load(Ordering::Relaxed) {
                                    let remaining =
                                        retry_at.saturating_duration_since(Instant::now());
                                    if remaining.is_zero() {
                                        break;
                                    }
                                    cx.background_executor()
                                        .timer(remaining.min(Duration::from_secs(1)))
                                        .await;
                                    let _ = view.update(cx, |view, cx| {
                                        if view.likes.dialog.as_ref().is_some_and(|dialog| {
                                            dialog.presentation != Presentation::Hidden
                                                && dialog.subject.identity == tracked.0
                                        }) {
                                            cx.notify();
                                        }
                                    });
                                }
                                if flag.load(Ordering::Relaxed) {
                                    break Err(error.message);
                                }
                                let _ = view.update(cx, |view, cx| {
                                    if let Some(write) = view.likes.writes.get_mut(&tracked)
                                        && Arc::ptr_eq(&write.work.cancelled, &cancelled_for_result)
                                    {
                                        write.retry_at = None;
                                        cx.notify();
                                    }
                                });
                            }
                        }
                        Err(error) => {
                            let (message, retryable) = error.into_failure();
                            allow_retry = retryable;
                            Err(message)
                        }
                    }
                }
                None => {
                    crate::runtime::database()
                        .spawn(move || {
                            let store = Store::open_default().map_err(|error| error.to_string())?;
                            likes::set_local(&store, &subject, liked, &flag).map(Some)
                        })
                        .await
                }
            };
            let _ = view.update_in(cx, |view, window, cx| {
                let current =
                    view.likes.writes.get(&tracked).is_some_and(|write| {
                        Arc::ptr_eq(&write.work.cancelled, &cancelled_for_result)
                    });
                if !current {
                    view.finish_shutdown(cx);
                    return;
                }
                let write = view
                    .likes
                    .writes
                    .remove(&tracked)
                    .expect("current like write");
                if write.mark_for(view.likes.profile(tracked.1)).is_none() {
                    view.update_player_favorite(cx);
                    view.finish_shutdown(cx);
                    cx.notify();
                    return;
                }
                let updated = view.likes.dialog.as_mut().filter(|dialog| {
                    dialog.subject.identity == tracked.0
                        && dialog.choices.as_ref().is_none_or(|rows| {
                            rows.iter().any(|row| {
                                row.same_binding(&started_row) || row.same_binding(&finished_row)
                            })
                        })
                });
                if let Err(error) = result {
                    if allow_retry {
                        if view.likes.failed_writes.len() >= 128 {
                            view.likes.failed_writes.clear();
                        }
                        view.likes.failed_writes.insert(
                            tracked.clone(),
                            FailedWrite {
                                row: finished_row.clone(),
                                mutation: Mutation {
                                    recording: finished_recording,
                                    liked,
                                    explicit_match,
                                    resume: retry_intent,
                                },
                            },
                        );
                    }
                    if let Some(dialog) = updated {
                        if let Some(row) = dialog.choices.as_mut().and_then(|rows| {
                            rows.iter_mut().find(|row| {
                                row.same_binding(&started_row) || row.same_binding(&finished_row)
                            })
                        }) {
                            row.adopt_binding(&finished_row);
                        }
                        dialog.named_errors.insert(finished_row.provider, error);
                        if dialog.presentation == Presentation::Hidden {
                            dialog.presentation = Presentation::Modal;
                            view.focus_likes(window, cx);
                        }
                    } else {
                        view.likes
                            .write_errors
                            .entry(tracked.0)
                            .or_default()
                            .insert(finished_row.provider, error);
                    }
                } else if let Ok(Some(change)) = result {
                    if let Some(dialog) = updated
                        && let Some(row) = dialog.choices.as_mut().and_then(|rows| {
                            rows.iter_mut().find(|row| {
                                row.same_binding(&started_row) || row.same_binding(&finished_row)
                            })
                        })
                    {
                        row.adopt_binding(&finished_row);
                        row.state = match finished_recording {
                            Some(recording) => State::Ready {
                                recording,
                                liked: Some(liked),
                            },
                            None => State::Local { liked },
                        };
                    }
                    view.likes.cache_confirmed_marks(
                        std::iter::once(tracked.0.clone()).chain(recording_aliases),
                        tracked.1,
                        liked,
                    );
                    if tracked.1.is_none() {
                        view.playlist
                            .favorites
                            .changed_local_record(&tracked.0, liked);
                    }
                    view.apply_library_like(change, cx);
                } else {
                    view.refresh_superseded_like(&tracked.0, window, cx);
                }
                view.update_player_favorite(cx);
                view.finish_shutdown(cx);
                cx.notify();
            });
        });
        self.likes.writes.insert(
            key,
            PendingWrite {
                work: Work {
                    cancelled,
                    _task: task,
                },
                profile,
                liked,
                staging,
                retry_at: None,
            },
        );
        self.update_player_favorite(cx);
        cx.notify();
    }

    fn refresh_superseded_like(
        &mut self,
        identity: &LikeIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.likes.dialog.as_mut().filter(|dialog| {
            &dialog.subject.identity == identity && dialog.presentation != Presentation::Hidden
        }) else {
            return;
        };
        let subject = dialog.subject.clone();
        let presentation = dialog.presentation;
        let return_focus = dialog.return_focus.clone();
        let recordings = dialog.recordings.clone();
        self.likes.loading.remove(identity);
        self.open_like_picker(subject, recordings, presentation, window, cx);
        if let Some(dialog) = self.likes.dialog.as_mut() {
            dialog.return_focus = return_focus;
        }
    }

    fn cache_like_status(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.likes.dialog.as_ref() else {
            return;
        };
        let marks = dialog
            .choices
            .iter()
            .flatten()
            .filter(|row| row.profile.as_deref() == self.likes.profile(row.provider))
            .filter_map(|row| {
                let liked = match row.state {
                    State::Local { liked }
                    | State::Ready {
                        liked: Some(liked), ..
                    } => liked,
                    _ => return None,
                };
                Some((row.provider, liked))
            })
            .collect::<Vec<_>>();
        self.likes.cache_mark_snapshot(
            dialog.subject.identity.clone(),
            dialog.mark_revision,
            marks,
        );
        self.update_player_favorite(cx);
    }
}
