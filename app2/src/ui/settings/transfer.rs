mod view;

use std::{
    collections::BTreeSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{App, Context, FocusHandle, Task, Window};

use crate::{
    providers::ProviderId,
    runtime::{self, Priority},
    transfer::{self, Direction, Plan, Playlist, Report, Request, Status},
    ui::MainView,
};

const SYNC_INTERVAL: Duration = Duration::from_secs(30 * 60);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(150);
const PAGE_SIZE: usize = 8;
const FORWARD: Direction = Direction::SpotifyToYandex;
type Accounts = (String, String);

pub(in crate::ui) struct TransferUi {
    expanded: bool,
    jump: bool,
    step_jump: bool,
    #[cfg(feature = "capture")]
    fixture: bool,
    accounts: Option<Accounts>,
    generation: u64,
    setup: Setup,
    preview: Option<Preview>,
    pending: Option<Request>,
    retry: Option<Request>,
    error_page: usize,
    failure: Option<String>,
    outcome: Option<Report>,
    paused: bool,
    lookup_done: bool,
    sync: Option<Direction>,
    sync_draft: Option<Option<Direction>>,
    sync_loaded: bool,
    sync_due: bool,
    sync_result: Option<Result<Report, String>>,
    working: Option<Working>,
    scheduler: Option<Task<()>>,
    opener: FocusHandle,
    step: FocusHandle,
}

impl TransferUi {
    pub(in crate::ui) fn new(cx: &App) -> Self {
        Self {
            expanded: false,
            jump: false,
            step_jump: false,
            #[cfg(feature = "capture")]
            fixture: false,
            accounts: None,
            generation: 0,
            setup: Setup::default(),
            preview: None,
            pending: None,
            retry: None,
            error_page: 0,
            failure: None,
            outcome: None,
            paused: false,
            lookup_done: false,
            sync: None,
            sync_draft: None,
            sync_loaded: false,
            sync_due: false,
            sync_result: None,
            working: None,
            scheduler: None,
            opener: cx.focus_handle(),
            step: cx.focus_handle(),
        }
    }

    fn set_accounts(&mut self, accounts: Option<Accounts>) {
        if self.accounts == accounts {
            return;
        }
        self.accounts = accounts;
        self.generation = self.generation.wrapping_add(1);
        self.setup = Setup::default();
        self.preview = None;
        self.pending = None;
        self.retry = None;
        self.error_page = 0;
        self.failure = None;
        self.outcome = None;
        self.paused = false;
        self.lookup_done = false;
        self.sync = None;
        self.sync_draft = None;
        self.sync_loaded = false;
        self.sync_result = None;
        self.cancel();
    }

    fn cancel(&self) {
        if let Some(work) = &self.working {
            work.cancel.store(true, Ordering::SeqCst);
        }
    }

    pub(in crate::ui) fn shutdown_pending(&self, network_grace_elapsed: bool) -> bool {
        transfer::saving_grant()
            || self.working.as_ref().is_some_and(|job| {
                job.kind == Kind::SetSync
                    || (!network_grace_elapsed && matches!(job.kind, Kind::Apply | Kind::Sync))
            })
    }
}

struct Setup {
    direction: Direction,
    likes: bool,
    playlists: Option<Vec<Playlist>>,
    selected: BTreeSet<String>,
    page: usize,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            direction: FORWARD,
            likes: true,
            playlists: None,
            selected: BTreeSet::new(),
            page: 0,
        }
    }
}

impl Setup {
    fn request(&self) -> Option<Request> {
        (self.likes || !self.selected.is_empty()).then(|| Request {
            direction: self.direction,
            likes: self.likes,
            playlists: self
                .playlists
                .iter()
                .flatten()
                .filter(|playlist| self.selected.contains(&playlist.id))
                .map(|playlist| playlist.id.clone())
                .collect(),
        })
    }
}

struct Preview {
    plan: Plan,
    rows: [Vec<usize>; 4],
    unresolved: BTreeSet<usize>,
    additions: usize,
    filter: Option<Status>,
    page: usize,
    confirming: bool,
}

impl Preview {
    fn new(plan: Plan) -> Self {
        let mut rows: [Vec<usize>; 4] = std::array::from_fn(|_| Vec::new());
        let mut unresolved = BTreeSet::new();
        let mut additions = 0;
        for (index, row) in plan.rows.iter().enumerate() {
            rows[status_index(row.status)].push(index);
            additions += usize::from(
                matches!(row.status, Status::Exact | Status::Ambiguous) && row.selected.is_some(),
            );
            if row.status == Status::Ambiguous && row.selected.is_none() {
                unresolved.insert(index);
            }
        }
        let filter = (!unresolved.is_empty()).then_some(Status::Ambiguous);
        Self {
            plan,
            rows,
            unresolved,
            additions,
            filter,
            page: 0,
            confirming: false,
        }
    }

    fn decide(&mut self, index: usize, selection: Option<usize>) {
        if let Some(row) = self.plan.rows.get_mut(index)
            && row.status == Status::Ambiguous
            && selection.is_none_or(|candidate| candidate < row.candidates.len())
        {
            self.additions -= usize::from(row.selected.is_some());
            self.additions += usize::from(selection.is_some());
            row.selected = selection;
            self.unresolved.remove(&index);
        }
    }

    fn row_count(&self) -> usize {
        self.filter.map_or(self.plan.rows.len(), |status| {
            self.rows[status_index(status)].len()
        })
    }

    fn row_index(&self, index: usize) -> usize {
        self.filter
            .map_or(index, |status| self.rows[status_index(status)][index])
    }

    fn can_confirm(&self) -> bool {
        self.unresolved.is_empty()
            && (!self.plan.request.playlists.is_empty()
                || self.plan.rows.iter().any(|row| {
                    matches!(row.status, Status::Exact | Status::Ambiguous)
                        && row.selected.is_some()
                }))
    }
}

fn status_index(status: Status) -> usize {
    match status {
        Status::Exact => 0,
        Status::Ambiguous => 1,
        Status::Missing => 2,
        Status::Present => 3,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Load,
    Playlists,
    Preview,
    Apply,
    SetSync,
    Sync,
}

impl Kind {
    fn progress(self) -> bool {
        matches!(self, Self::Preview | Self::Apply)
    }

    fn cancellable(self) -> bool {
        matches!(
            self,
            Self::Playlists | Self::Preview | Self::Apply | Self::Sync
        )
    }
}

enum Command {
    Load,
    Playlists(Direction),
    Preview(Request),
    Apply(Plan),
    SetSync(Option<Direction>),
    Sync,
}

impl Command {
    fn kind(&self) -> Kind {
        match self {
            Self::Load => Kind::Load,
            Self::Playlists(_) => Kind::Playlists,
            Self::Preview(_) => Kind::Preview,
            Self::Apply(_) => Kind::Apply,
            Self::SetSync(_) => Kind::SetSync,
            Self::Sync => Kind::Sync,
        }
    }

    fn run(
        self,
        expected: &Accounts,
        cancel: &AtomicBool,
        progress: &dyn Fn(usize, usize),
    ) -> Result<Outcome, String> {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::tr!("transfer.paused").to_owned());
        }
        match self {
            Self::Load => Ok(Outcome::Loaded {
                pending: transfer::pending(expected)?,
                sync: transfer::sync_setting(expected)?,
            }),
            Self::Playlists(direction) => {
                transfer::playlists(direction, cancel, expected).map(Outcome::Playlists)
            }
            Self::Preview(request) => {
                transfer::preview(request, expected, cancel, progress).map(Outcome::Preview)
            }
            Self::Apply(plan) => {
                let report = transfer::apply(&plan, cancel, progress);
                let pending = transfer::pending(expected).ok().flatten();
                Ok(Outcome::Applied { report, pending })
            }
            Self::SetSync(direction) => {
                transfer::set_sync(direction, expected).map(|()| Outcome::SyncSetting(direction))
            }
            Self::Sync => Ok(Outcome::Sync(transfer::sync(cancel, expected))),
        }
    }
}

enum Outcome {
    Loaded {
        pending: Option<Request>,
        sync: Option<Direction>,
    },
    Playlists(Vec<Playlist>),
    Preview(Plan),
    Applied {
        report: Result<Report, String>,
        pending: Option<Request>,
    },
    SyncSetting(Option<Direction>),
    Sync(Result<Option<Report>, String>),
}

struct Working {
    kind: Kind,
    count: (usize, usize),
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Working {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl MainView {
    pub(in crate::ui) fn start_transfer_sync(&mut self, cx: &mut Context<Self>) {
        if self.transfer.scheduler.is_some() {
            return;
        }
        self.transfer.scheduler = Some(cx.spawn(async move |entity, cx| {
            loop {
                cx.background_executor().timer(SYNC_INTERVAL).await;
                if entity.update(cx, MainView::schedule_transfer_sync).is_err() {
                    break;
                }
            }
        }));
        self.schedule_transfer_sync(cx);
    }

    fn schedule_transfer_sync(&mut self, cx: &mut Context<Self>) {
        if self.shutdown_window.is_none() && self.transfer.accounts.is_some() {
            self.transfer.sync_due = true;
            self.continue_transfer(cx);
        }
    }

    pub(in crate::ui) fn refresh_transfer_accounts(&mut self, cx: &mut Context<Self>) {
        let accounts = self
            .connected_provider_profile(ProviderId::Spotify)
            .zip(self.connected_provider_profile(ProviderId::YandexMusic))
            .map(|(spotify, yandex)| (spotify.to_owned(), yandex.to_owned()));
        if self.transfer.accounts != accounts {
            self.transfer.set_accounts(accounts);
            if self.transfer.scheduler.is_some() {
                self.schedule_transfer_sync(cx);
            } else {
                self.continue_transfer(cx);
            }
        }
    }

    pub(in crate::ui) fn pause_transfer_for_shutdown(&mut self) {
        self.transfer.sync_due = false;
        if self
            .transfer
            .working
            .as_ref()
            .is_some_and(|job| job.kind != Kind::SetSync)
        {
            self.transfer.cancel();
        }
    }

    fn continue_transfer(&mut self, cx: &mut Context<Self>) {
        let transfer = &self.transfer;
        if transfer.working.is_some()
            || transfer.accounts.is_none()
            || self.shutdown_window.is_some()
        {
            return;
        }
        if transfer.expanded && !transfer.lookup_done {
            self.dispatch_transfer(Command::Load, cx);
        } else if std::mem::take(&mut self.transfer.sync_due) {
            self.dispatch_transfer(Command::Sync, cx);
        }
    }

    fn dispatch_transfer(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.transfer.working.is_some() || self.transfer.accounts.is_none() {
            return;
        }
        let kind = command.kind();
        if kind != Kind::Sync {
            self.transfer.failure = None;
        }
        let generation = self.transfer.generation;
        let expected = self.transfer.accounts.clone();
        #[cfg(feature = "capture")]
        let fixture = self.transfer.fixture;
        #[cfg(not(feature = "capture"))]
        let fixture = false;
        let cancel = Arc::new(AtomicBool::new(false));
        let running = cancel.clone();
        let task = cx.spawn(async move |entity, cx| {
            let count = Arc::new(Mutex::new((0, 0)));
            let published = count.clone();
            let priority = if kind == Kind::Sync { Priority::Background } else { Priority::Interactive };
            let pool = if matches!(kind, Kind::Load | Kind::SetSync) {
                runtime::database()
            } else {
                runtime::network()
            };
            let work = pool.spawn_with(priority, move || {
                if !fixture && !transfer_account_matches(expected.as_ref())? {
                    return Err(crate::tr!("transfer.accounts-changed").to_owned());
                }
                let progress = |done, total| {
                    *published.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                        (done, total);
                };
                #[cfg(feature = "capture")]
                if fixture {
                    return run_fixture_command(command, &running, &progress);
                }
                let expected=expected.as_ref().ok_or_else(||crate::tr!("transfer.accounts-changed").to_owned())?;
                command.run(expected,&running,&progress)
            });
            tokio::pin!(work);
            let result = loop {
                tokio::select! {
                    biased;
                    result = &mut work => break result,
                    _ = cx.background_executor().timer(PROGRESS_INTERVAL), if kind.progress() => {
                        let current = *count.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        if entity.update(cx, |view, cx| {
                            if let Some(job) = &mut view.transfer.working
                                && view.transfer.generation == generation
                                && job.count != current
                            {
                                job.count = current;
                                cx.notify();
                            }
                        }).is_err() {
                            return;
                        }
                    }
                }
            };
            let _ = entity.update(cx, |view, cx| {
                view.finish_transfer(kind, generation, result, cx);
            });
        });
        self.transfer.working = Some(Working {
            kind,
            count: (0, 0),
            cancel,
            _task: task,
        });
        cx.notify();
    }

    fn finish_transfer(
        &mut self,
        kind: Kind,
        generation: u64,
        result: Result<Outcome, String>,
        cx: &mut Context<Self>,
    ) {
        let transfer = &mut self.transfer;
        let Some(work) = transfer.working.take() else {
            return;
        };
        let stopped = work.cancel.load(Ordering::Relaxed);
        let changed = transfer.generation == generation
            && matches!(&result, Ok(Outcome::Applied{report:Ok(report),..})|Ok(Outcome::Sync(Ok(Some(report)))) if report.added>0);
        if transfer.generation == generation {
            transfer.lookup_done |= kind == Kind::Load;
            if stopped && kind != Kind::Sync {
                transfer.paused = true;
            }
            match result {
                Ok(Outcome::Applied { report, pending }) => {
                    transfer.pending = pending;
                    transfer.preview = None;
                    match report {
                        Ok(report) => {
                            if !stopped && report.errors.is_empty() {
                                transfer.retry = None;
                            }
                            transfer.outcome = Some(report);
                        }
                        Err(error) if !stopped => transfer.failure = Some(error),
                        Err(_) => {}
                    }
                }
                Ok(Outcome::Sync(result)) if !stopped => match result {
                    Ok(report) => transfer.sync_result = report.map(Ok),
                    Err(error) => transfer.sync_result = Some(Err(error)),
                },
                _ if stopped => {}
                Ok(Outcome::Loaded { pending, sync }) => {
                    transfer.pending = pending;
                    transfer.sync = sync;
                    transfer.sync_loaded = true;
                }
                Ok(Outcome::Playlists(playlists)) => transfer.setup.playlists = Some(playlists),
                Ok(Outcome::Preview(plan)) => transfer.preview = Some(Preview::new(plan)),
                Ok(Outcome::SyncSetting(direction)) => {
                    transfer.sync = direction;
                    transfer.sync_draft = None;
                    transfer.sync_result = None;
                    transfer.sync_due = direction.is_some();
                }
                Ok(Outcome::Sync(_)) => {}
                Err(error) if kind == Kind::Sync => transfer.sync_result = Some(Err(error)),
                Err(error) => transfer.failure = Some(error),
            }
        }
        drop(work);
        if changed {
            self.refresh_library(cx);
        }
        self.continue_transfer(cx);
        self.finish_shutdown(cx);
        cx.notify();
    }

    fn focus_transfer_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.transfer.step_jump = true;
        self.transfer.step.focus(window, cx);
        cx.notify();
    }
}

#[cfg(feature = "capture")]
fn run_fixture_command(
    command: Command,
    cancel: &AtomicBool,
    progress: &dyn Fn(usize, usize),
) -> Result<Outcome, String> {
    match command {
        Command::Load => Ok(Outcome::Loaded {
            pending: None,
            sync: None,
        }),
        Command::Playlists(_) => Ok(Outcome::Playlists(Vec::new())),
        Command::Preview(_) => {
            let plan = transfer::fixture();
            let total = plan.rows.len();
            for done in 0..total {
                progress(done, total);
                std::thread::sleep(Duration::from_millis(240));
                if cancel.load(Ordering::Relaxed) {
                    return Err(crate::tr!("transfer.paused").to_owned());
                }
            }
            Ok(Outcome::Preview(plan))
        }
        Command::Apply(plan) => Ok(Outcome::Applied {
            report: transfer::apply(&plan, cancel, progress),
            pending: None,
        }),
        Command::SetSync(direction) => Ok(Outcome::SyncSetting(direction)),
        Command::Sync => Ok(Outcome::Sync(Ok(None))),
    }
}

fn transfer_account_matches(expected: Option<&Accounts>) -> Result<bool, String> {
    let accounts = crate::storage::Store::open_default()
        .and_then(|store| store.accounts())
        .map_err(|error| error.to_string())?;
    let profile = |provider| {
        accounts
            .iter()
            .find(|account| account.provider == provider)
            .map(|account| account.profile.id.as_str())
    };
    Ok(expected.is_some_and(|(spotify, yandex)| {
        profile(ProviderId::Spotify) == Some(spotify.as_str())
            && profile(ProviderId::YandexMusic) == Some(yandex.as_str())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_selection_keeps_source_order_and_can_exclude_likes() {
        let mut setup = Setup {
            likes: false,
            playlists: Some(
                ["source-first", "other", "source-last"]
                    .into_iter()
                    .map(|id| Playlist {
                        id: id.into(),
                        title: id.into(),
                    })
                    .collect(),
            ),
            ..Setup::default()
        };
        assert!(setup.request().is_none());
        setup
            .selected
            .extend(["source-last".into(), "source-first".into()]);
        let request = setup.request().unwrap();
        assert_eq!(request.direction, FORWARD);
        assert!(!request.likes);
        assert_eq!(request.playlists, ["source-first", "source-last"]);
    }

    #[test]
    fn ambiguous_rows_block_confirmation_until_chosen_or_skipped() {
        let mut preview = Preview::new(transfer::fixture());
        let index = preview.row_index(0);
        assert_eq!(preview.plan.rows[index].status, Status::Ambiguous);
        assert!(!preview.can_confirm());
        preview.decide(index, Some(99));
        assert!(!preview.can_confirm());
        preview.decide(index, Some(1));
        assert!(preview.can_confirm());
        assert_eq!(preview.plan.rows[index].selected, Some(1));
        preview.decide(index, None);
        assert!(preview.can_confirm());
        assert_eq!(preview.plan.rows[index].selected, None);
    }
}
