mod history;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Task};

use crate::{
    integrations::{
        AccountStatus, InvalidDiscordId, Preferences, Service,
        playback::Listening,
        scrobble,
        submission::{Account, Delivery, Row},
    },
    playback::{ListeningSample, SoundStarted},
    storage::{LocalChange, LocalChangeState, Store},
};

pub(in crate::ui) struct Integrations {
    preferences: Preferences,
    preferences_validation_error: Option<InvalidDiscordId>,
    preferences_storage_error: Option<String>,
    preferences_task: Option<Task<()>>,
    pending_preferences: Option<Preferences>,
    saved: bool,
    initialized: bool,
    rows: [Row; Service::ALL.len()],
    account_tasks: [Option<Task<()>>; Service::ALL.len()],
    history: history::History,
    listening: Listening,
    deliveries: async_channel::Sender<Delivery>,
    _delivery_task: Task<()>,
}

enum LoadPreferencesError {
    Validation(InvalidDiscordId),
    Storage(String),
}

impl Integrations {
    pub(in crate::ui) fn new(load_profile: bool, cx: &mut Context<Self>) -> Self {
        let (deliveries, results) = async_channel::unbounded();
        let _delivery_task = cx.spawn(async move |this, cx| {
            while let Ok(delivery) = results.recv().await {
                if this
                    .update(cx, |this, cx| this.delivered(delivery, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut this = Self {
            preferences: Preferences::default(),
            preferences_validation_error: None,
            preferences_storage_error: None,
            preferences_task: None,
            pending_preferences: None,
            saved: false,
            initialized: !load_profile,
            rows: Service::ALL.map(Row::new),
            account_tasks: Default::default(),
            history: Default::default(),
            listening: Listening::default(),
            deliveries,
            _delivery_task,
        };
        if load_profile {
            this.load(cx);
        }
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.preferences_busy() || self.pending_preferences.is_some() {
            return;
        }
        self.initialized = false;
        self.saved = false;
        for row in &mut self.rows {
            row.status = AccountStatus::Loading;
        }
        self.preferences_task = Some(cx.spawn(async move |this, cx| {
            let (preferences, accounts) = crate::runtime::database()
                .spawn(|| {
                    let store = Store::open_default();
                    let preferences = store
                        .as_ref()
                        .map_err(|error| LoadPreferencesError::Storage(error.to_string()))
                        .and_then(|store| {
                            let mut preferences =
                                store.listening_preferences().map_err(|error| {
                                    LoadPreferencesError::Storage(error.to_string())
                                })?;
                            preferences
                                .validate()
                                .map_err(LoadPreferencesError::Validation)?;
                            Ok(preferences)
                        });
                    let accounts = Service::ALL.map(|service| {
                        store
                            .as_ref()
                            .map_err(ToString::to_string)
                            .and_then(|store| Account::load(store, service))
                    });
                    (preferences, accounts)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.preferences_task = None;
                this.initialized = true;
                match preferences {
                    Ok(preferences) => {
                        this.preferences = preferences;
                        this.preferences_storage_error = None;
                    }
                    Err(LoadPreferencesError::Validation(error)) => {
                        this.preferences_storage_error = None;
                        this.preferences_validation_error = Some(error);
                    }
                    Err(LoadPreferencesError::Storage(error)) => {
                        this.preferences_storage_error = Some(error);
                    }
                }
                for (row, account) in this.rows.iter_mut().zip(accounts) {
                    match account {
                        Ok(account) => row.set_account(account),
                        Err(error) => row.status = AccountStatus::Failed(error),
                    }
                }
                this.apply_preferences();
                this.restore_remote_history(cx);
                cx.notify();
            });
        }));
    }

    #[cfg(feature = "capture")]
    pub(in crate::ui) fn load_for_capture(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
    }

    pub(in crate::ui) fn preferences(&self) -> &Preferences {
        self.pending_preferences
            .as_ref()
            .unwrap_or(&self.preferences)
    }

    pub(in crate::ui) fn preferences_busy(&self) -> bool {
        self.preferences_task.is_some()
    }

    pub(in crate::ui) fn is_saving(&self) -> bool {
        (self.initialized && self.preferences_busy())
            || self.account_tasks.iter().any(Option::is_some)
    }

    pub(in crate::ui) fn preferences_saving(&self) -> bool {
        self.initialized && self.preferences_busy()
    }

    pub(in crate::ui) fn save_failed(&self) -> bool {
        self.preferences_storage_error.is_some()
    }

    pub(in crate::ui) fn saved(&self) -> bool {
        self.saved
    }

    pub(in crate::ui) fn retry_preferences(&mut self, cx: &mut Context<Self>) {
        if self.preferences_busy() || self.account_tasks.iter().any(Option::is_some) {
            return;
        }
        if let Some(preferences) = self.pending_preferences.clone() {
            self.persist_preferences(preferences, cx);
        } else if self.save_failed() {
            self.load(cx);
            cx.notify();
        }
    }

    pub(in crate::ui) fn preferences_validation_error(&self) -> Option<&'static str> {
        self.preferences_validation_error
            .as_ref()
            .map(InvalidDiscordId::message)
    }

    pub(in crate::ui) fn preferences_storage_error(&self) -> Option<&str> {
        self.preferences_storage_error.as_deref()
    }

    pub(in crate::ui) fn set_preferences(
        &mut self,
        mut preferences: Preferences,
        cx: &mut Context<Self>,
    ) {
        if self.preferences_busy() || self.account_tasks.iter().any(Option::is_some) {
            return;
        }
        self.preferences_validation_error = preferences.validate().err();
        if self.preferences_validation_error.is_some()
            || (self.preferences == preferences && self.pending_preferences.is_none())
        {
            cx.notify();
            return;
        }
        self.persist_preferences(preferences, cx);
    }

    fn persist_preferences(&mut self, preferences: Preferences, cx: &mut Context<Self>) {
        let next = preferences.consent(Service::ListenBrainz);
        let old = self.preferences.consent(Service::ListenBrainz);
        if (old.scrobble && !next.scrobble)
            || (old.now_playing && !next.now_playing)
            || (old.publish_history && !next.publish_history)
            || (old.remote_reads && !next.remote_reads)
        {
            let row = &mut self.rows[Service::ListenBrainz as usize];
            row.set_consent(next);
            row.set_enabled(false);
            if !next.remote_reads || !self.history_reading() {
                self.history.cancel();
            }
            if !next.remote_reads {
                self.history.clear_remote();
            }
        }
        self.pending_preferences = Some(preferences.clone());
        self.saved = false;
        self.preferences_task = Some(cx.spawn(async move |this, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default().map_err(|error| error.to_string())?;
                    let state = store
                        .write_local_change(LocalChange::ListeningPreferences(preferences.clone()))
                        .map_err(|error| error.to_string())?;
                    match state {
                        LocalChangeState::Applied => Ok(preferences),
                        LocalChangeState::Pending(_) => {
                            Err(crate::tr!("settings.integration.permissions-pending").to_owned())
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.preferences_task = None;
                match result {
                    Ok(saved) => {
                        this.preferences = saved;
                        this.pending_preferences = None;
                        this.preferences_storage_error = None;
                        this.saved = true;
                        this.apply_preferences();
                    }
                    Err(error) => this.preferences_storage_error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn account(&self, service: Service) -> &AccountStatus {
        &self.rows[service as usize].status
    }

    pub(in crate::ui) fn is_connected(&self, service: Service) -> bool {
        self.rows[service as usize].account.is_some()
    }

    pub(in crate::ui) fn connect_lastfm(
        &mut self,
        key: String,
        secret: String,
        cx: &mut Context<Self>,
    ) {
        let (opener, urls) = async_channel::bounded::<String>(1);
        let browser = cx.spawn(async move |_, cx| {
            if let Ok(url) = urls.recv().await {
                cx.update(|cx| cx.open_url(&url));
            }
        });
        self.connect(
            Service::LastFm,
            cx,
            move |cancelled| {
                scrobble::last_fm_connect(key, secret, cancelled, |url| {
                    opener
                        .try_send(url.to_owned())
                        .map_err(|_| crate::tr!("account.lastfm-open-failed").into())
                })
                .map(Account::LastFm)
            },
            Some(browser),
        );
    }

    pub(in crate::ui) fn connect_listenbrainz(&mut self, token: String, cx: &mut Context<Self>) {
        self.connect(
            Service::ListenBrainz,
            cx,
            move |_| scrobble::listenbrainz_connect(token).map(Account::ListenBrainz),
            None,
        );
    }

    fn connect(
        &mut self,
        service: Service,
        cx: &mut Context<Self>,
        authorize: impl FnOnce(&AtomicBool) -> Result<Account, String> + Send + 'static,
        browser: Option<Task<()>>,
    ) {
        let index = service as usize;
        let row = &mut self.rows[index];
        if !self.initialized
            || self.preferences_task.is_some()
            || self.account_tasks[index].is_some()
        {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        row.cancelled = Some(Arc::clone(&cancelled));
        row.status = AccountStatus::Connecting;
        self.account_tasks[index] = Some(cx.spawn(async move |this, cx| {
            let worker_flag = Arc::clone(&cancelled);
            let authorized = crate::runtime::session()
                .spawn(move || authorize(&worker_flag))
                .await;
            drop(browser);
            if cancelled.load(Ordering::Acquire) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let row = &mut this.rows[index];
                row.cancelled = None;
                this.account_tasks[index] = None;
                match authorized {
                    Ok(account) => this.save_account(service, Some(account), cx),
                    Err(error) => {
                        row.status = AccountStatus::Failed(error);
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn cancel(&mut self, service: Service, cx: &mut Context<Self>) {
        let index = service as usize;
        let row = &mut self.rows[index];
        if let Some(flag) = row.cancelled.take() {
            flag.store(true, Ordering::Release);
            self.account_tasks[index] = None;
            row.status = row.connected_status();
            cx.notify();
        }
    }

    pub(in crate::ui) fn disconnect(&mut self, service: Service, cx: &mut Context<Self>) {
        self.save_account(service, None, cx);
    }

    fn save_account(&mut self, service: Service, account: Option<Account>, cx: &mut Context<Self>) {
        let index = service as usize;
        let row = &mut self.rows[index];
        if !self.initialized
            || self.preferences_task.is_some()
            || self.account_tasks[index].is_some()
        {
            return;
        }
        row.set_enabled(false);
        if service == Service::ListenBrainz {
            self.history.clear();
        }
        row.status = AccountStatus::Loading;
        self.account_tasks[index] = Some(cx.spawn(async move |this, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default().map_err(|error| error.to_string())?;
                    Account::save(&store, service, account.as_ref())?;
                    let bound = Account::load(&store, service)?;
                    let preferences = store
                        .listening_preferences()
                        .map_err(|error| error.to_string())?;
                    Ok::<_, String>((bound, preferences))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let row = &mut this.rows[index];
                this.account_tasks[index] = None;
                match result {
                    Ok((account, preferences)) => {
                        row.set_account(account);
                        if service == Service::ListenBrainz {
                            this.preferences.listenbrainz = preferences.listenbrainz;
                            this.preferences.listenbrainz_enabled =
                                preferences.listenbrainz_enabled;
                            if let Some(draft) = &mut this.pending_preferences {
                                draft.restrict_listenbrainz_draft_to(&preferences);
                            }
                        }
                    }
                    Err(error) => {
                        row.set_account(None);
                        row.status = AccountStatus::Failed(error);
                    }
                }
                this.apply_preferences();
                if service == Service::ListenBrainz {
                    this.restore_remote_history(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn apply_preferences(&mut self) {
        for row in &mut self.rows {
            let consent = self.preferences.consent(row.service);
            if row.service == Service::ListenBrainz
                && self.pending_preferences.as_ref().is_some_and(|draft| {
                    let requested = draft.consent(row.service);
                    (consent.scrobble && !requested.scrobble)
                        || (consent.now_playing && !requested.now_playing)
                        || (consent.publish_history && !requested.publish_history)
                })
            {
                row.set_enabled(false);
                continue;
            }
            let enabled = (consent.sends_any()
                || (row.supports_history() && consent.publish_history))
                && row.status != AccountStatus::Loading;
            row.set_consent(consent);
            row.set_enabled(enabled);
            row.sync_outbox(&self.deliveries);
        }
        self.reconcile_playback();
    }

    fn delivered(&mut self, delivery: Delivery, cx: &mut Context<Self>) {
        let index = delivery.service as usize;
        if self.account_tasks[index].is_none() && self.rows[index].delivered(delivery) {
            cx.notify();
        }
    }

    pub(in crate::ui) fn started(&mut self, sound: &SoundStarted) {
        self.listening.started(sound);
    }

    pub(in crate::ui) fn playback_changed(&mut self, sample: Option<ListeningSample>) {
        self.listening.sample(sample);
        self.reconcile_playback();
    }

    fn reconcile_playback(&mut self) {
        self.listening
            .reconcile(&self.preferences, &mut self.rows, &self.deliveries);
    }
}
