pub(crate) mod durable;

use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::SystemTime,
};

use crate::storage::Store;

use super::{
    AccountStatus, Service,
    personalization::Consent,
    scrobble::{LastFmAccount, ListenBrainzAccount, Play},
};

const QUEUE_CAPACITY: usize = 16;

#[derive(Clone)]
pub(crate) enum Account {
    LastFm(LastFmAccount),
    ListenBrainz(ListenBrainzAccount),
}

impl Account {
    pub(crate) fn load(store: &Store, service: Service) -> Result<Option<Self>, String> {
        match service {
            Service::LastFm => store
                .listening_account(service)
                .map(|account| account.map(Self::LastFm)),
            Service::ListenBrainz => store
                .bound_listening_account::<ListenBrainzAccount>(service)
                .and_then(|account| {
                    account
                        .map(|(revision, mut account)| {
                            account.durable =
                                store.prepare_listenbrainz_outbox(&revision, &account.name)?;
                            account.revision = revision;
                            Ok(Self::ListenBrainz(account))
                        })
                        .transpose()
                }),
        }
        .map_err(|error| error.to_string())
    }

    pub(crate) fn save(
        store: &Store,
        service: Service,
        account: Option<&Self>,
    ) -> Result<(), String> {
        match (service, account) {
            (Service::LastFm, Some(Self::LastFm(account))) => {
                store.set_listening_account(service, Some(account))
            }
            (Service::ListenBrainz, Some(Self::ListenBrainz(account))) => {
                store.set_listening_account(service, Some(account))
            }
            (_, None) => store.set_listening_account::<()>(service, None),
            _ => return Err(crate::tr!("account.mismatched-integration").into()),
        }
        .map_err(|error| error.to_string())
    }

    fn name(&self) -> &str {
        match self {
            Self::LastFm(account) => &account.name,
            Self::ListenBrainz(account) => &account.name,
        }
    }

    fn submit(&self, kind: Kind, play: &Play, stop: &AtomicBool) -> Result<(), String> {
        if let (Self::ListenBrainz(account), Kind::NowPlaying) = (self, kind)
            && account.durable
        {
            let store = Store::open_default().map_err(|e| e.to_string())?;
            if !store
                .listenbrainz_now_playing_allowed(&account.revision)
                .map_err(|e| e.to_string())?
            {
                return Err(crate::tr!("account.listenbrainz-delivery-paused").into());
            }
            let item = super::scrobble::listenbrainz::listen(play);
            let result = account.client().submit(
                super::personalization::Report::NowPlaying,
                &[item],
                Some(stop),
            );
            if let Err(failure) = &result {
                store
                    .listenbrainz_transient_failure(&account.revision, failure)
                    .map_err(|e| e.to_string())?;
            }
            return result.map_err(super::scrobble::listenbrainz_error);
        }
        match (self, kind) {
            (Self::LastFm(account), Kind::NowPlaying) => account.now_playing(play),
            (Self::LastFm(account), Kind::Scrobble) => account.scrobble(play),
            (Self::ListenBrainz(account), Kind::NowPlaying) => account.now_playing(play),
            (Self::ListenBrainz(account), Kind::Scrobble) => account.scrobble(play),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    NowPlaying,
    Scrobble,
}

struct ConsentGate {
    consent: Consent,
    revision: u64,
}

struct SharedConsent {
    gate: Mutex<ConsentGate>,
}

impl SharedConsent {
    fn new() -> Self {
        Self {
            gate: Mutex::new(ConsentGate {
                consent: Consent::default(),
                revision: 0,
            }),
        }
    }

    fn set(&self, consent: Consent) {
        let mut gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        if gate.consent != consent {
            gate.consent = consent;
            gate.revision = gate.revision.wrapping_add(1);
        }
    }

    fn revision(&self) -> u64 {
        self.gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .revision
    }

    fn allows(&self, kind: Kind) -> bool {
        let gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        consent_allows(gate.consent, kind)
    }

    fn allows_at(&self, kind: Kind, revision: u64) -> bool {
        let gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        gate.revision == revision && consent_allows(gate.consent, kind)
    }
}

fn consent_allows(consent: Consent, kind: Kind) -> bool {
    match kind {
        Kind::NowPlaying => consent.now_playing,
        Kind::Scrobble => consent.scrobble,
    }
}

struct Submission {
    account: Account,
    permit: Arc<AtomicBool>,
    consent: Arc<SharedConsent>,
    revision: u64,
    stop: Arc<AtomicBool>,
    kind: Kind,
    play: Play,
}

pub(crate) struct Delivery {
    pub service: Service,
    permit: Arc<AtomicBool>,
    result: Result<(), String>,
}

pub(crate) struct Row {
    pub service: Service,
    pub status: AccountStatus,
    pub account: Option<Account>,
    pub cancelled: Option<Arc<AtomicBool>>,
    permit: Option<Arc<AtomicBool>>,
    consent: Arc<SharedConsent>,
    worker: Option<async_channel::Sender<Submission>>,
    outbox: Option<durable::Worker>,
    scrobble_since: Option<SystemTime>,
    stop: Arc<AtomicBool>,
}

impl Row {
    pub(crate) fn new(service: Service) -> Self {
        Self {
            service,
            status: AccountStatus::Disconnected,
            account: None,
            cancelled: None,
            permit: None,
            consent: Arc::new(SharedConsent::new()),
            worker: None,
            outbox: None,
            scrobble_since: None,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn connected_status(&self) -> AccountStatus {
        self.account
            .as_ref()
            .map_or(AccountStatus::Disconnected, |account| {
                AccountStatus::Connected(account.name().to_owned())
            })
    }

    pub(crate) fn set_account(&mut self, account: Option<Account>) {
        self.set_enabled(false);
        self.scrobble_since = Some(SystemTime::now());
        self.account = account;
        self.status = self.connected_status();
    }

    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        if enabled && self.account.is_some() {
            self.permit
                .get_or_insert_with(|| Arc::new(AtomicBool::new(true)));
        } else if let Some(permit) = self.permit.take() {
            permit.store(false, Ordering::Release);
            self.stop.store(true, Ordering::Release);
            self.stop = Arc::new(AtomicBool::new(false));
            self.outbox = None;
        }
    }

    pub(crate) fn set_consent(&mut self, consent: Consent) {
        let previous = self
            .consent
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .consent;
        if consent.scrobble && !previous.scrobble {
            self.scrobble_since = Some(SystemTime::now());
        }
        if previous != consent {
            self.stop.store(true, Ordering::Release);
            self.stop = Arc::new(AtomicBool::new(false));
            self.outbox = None;
        }
        self.consent.set(consent);
    }

    pub(crate) fn supports_history(&self) -> bool {
        matches!(&self.account, Some(Account::ListenBrainz(account)) if account.durable)
    }

    pub(crate) fn sync_outbox(&mut self, deliveries: &async_channel::Sender<Delivery>) {
        let (Some(permit), Some(Account::ListenBrainz(account))) = (&self.permit, &self.account)
        else {
            return;
        };
        let consent = self
            .consent
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .consent;
        if !account.durable
            || !(consent.scrobble || consent.publish_history)
            || self.outbox.is_some()
        {
            return;
        }
        match durable::Worker::start(account.clone(), permit.clone(), deliveries.clone()) {
            Ok(worker) => self.outbox = Some(worker),
            Err(error) => self.status = AccountStatus::Failed(error),
        }
    }

    pub(crate) fn wake_outbox(&self) {
        if let Some(worker) = &self.outbox {
            worker.wake();
        }
    }

    pub(crate) fn export_context(&self) -> Option<String> {
        let Some(Account::ListenBrainz(account)) = &self.account else {
            return None;
        };
        account.durable.then(|| account.revision.clone())
    }

    pub(crate) fn read_context(&self) -> Option<(String, String)> {
        let Some(Account::ListenBrainz(account)) = &self.account else {
            return None;
        };
        (!account.name.is_empty()).then(|| (account.revision.clone(), account.name.clone()))
    }

    pub(super) fn enabled(&self) -> bool {
        self.permit.is_some()
    }

    pub(super) fn allows(&self, kind: Kind) -> bool {
        self.consent.allows(kind)
    }

    pub(super) fn dispatch(
        &mut self,
        kind: Kind,
        play: &Play,
        deliveries: &async_channel::Sender<Delivery>,
    ) -> bool {
        if !self.allows(kind) {
            return false;
        }
        let (Some(permit), Some(account)) = (&self.permit, &self.account) else {
            return false;
        };
        let durable = matches!(account, Account::ListenBrainz(lb) if lb.durable);
        if matches!(kind, Kind::Scrobble)
            && self.scrobble_since.is_some_and(|since| play.at < since)
        {
            return false;
        }
        if matches!(kind, Kind::Scrobble) && durable {
            return self
                .outbox
                .as_mut()
                .is_some_and(|worker| worker.enqueue(play, self.consent.clone()));
        }
        let submission = Submission {
            account: account.clone(),
            permit: Arc::clone(permit),
            consent: Arc::clone(&self.consent),
            revision: self.consent.revision(),
            stop: self.stop.clone(),
            kind,
            play: play.clone(),
        };
        let worker = if let Some(worker) = &self.worker {
            worker
        } else {
            match start_worker(self.service, deliveries.clone()) {
                Ok(worker) => self.worker.insert(worker),
                Err(error) => {
                    let _ = deliveries.try_send(Delivery {
                        service: self.service,
                        permit: Arc::clone(permit),
                        result: Err(error),
                    });
                    return false;
                }
            }
        };
        if worker.try_send(submission).is_err() {
            let _ = deliveries.try_send(Delivery {
                service: self.service,
                permit: Arc::clone(permit),
                result: Err(crate::tr!("scrobble.queue-failed").into()),
            });
            return false;
        }
        true
    }

    pub(crate) fn delivered(&mut self, delivery: Delivery) -> bool {
        if self
            .permit
            .as_ref()
            .is_none_or(|permit| !Arc::ptr_eq(permit, &delivery.permit))
        {
            return false;
        }
        let status = match delivery.result {
            Ok(()) => self.connected_status(),
            Err(error) => AccountStatus::Failed(error),
        };
        let changed = self.status != status;
        self.status = status;
        changed
    }
}

impl Drop for Row {
    fn drop(&mut self) {
        self.set_enabled(false);
        if let Some(cancelled) = self.cancelled.take() {
            cancelled.store(true, Ordering::Release);
        }
    }
}

fn start_worker(
    service: Service,
    deliveries: async_channel::Sender<Delivery>,
) -> Result<async_channel::Sender<Submission>, String> {
    let (worker, queued) = async_channel::bounded::<Submission>(QUEUE_CAPACITY);
    thread::Builder::new()
        .name(format!("mediadeka-{}", service.id()))
        .spawn(move || {
            while let Ok(submission) = queued.recv_blocking() {
                if !submission.permit.load(Ordering::Acquire)
                    || !submission
                        .consent
                        .allows_at(submission.kind, submission.revision)
                {
                    continue;
                }
                let result =
                    submission
                        .account
                        .submit(submission.kind, &submission.play, &submission.stop);
                if deliveries
                    .try_send(Delivery {
                        service,
                        permit: submission.permit,
                        result,
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .map_err(|_| crate::tr!("scrobble.worker-failed").to_owned())?;
    Ok(worker)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consent_gates_now_playing_and_scrobble_independently() {
        let mut row = Row::new(Service::ListenBrainz);
        assert!(!row.allows(Kind::NowPlaying));
        assert!(!row.allows(Kind::Scrobble));

        row.set_consent(Consent {
            scrobble: true,
            ..Consent::default()
        });
        assert!(!row.allows(Kind::NowPlaying));
        assert!(row.allows(Kind::Scrobble));

        row.set_consent(Consent {
            now_playing: true,
            ..Consent::default()
        });
        assert!(row.allows(Kind::NowPlaying));
        assert!(!row.allows(Kind::Scrobble));
    }

    #[test]
    fn both_sinks_reject_scrobbles_started_before_their_own_opt_in_or_rebinding() {
        let (deliveries, delivered) = async_channel::unbounded();
        let (lastfm_worker, lastfm_queue) = async_channel::bounded(4);
        let (listenbrainz_worker, listenbrainz_queue) = async_channel::bounded(4);
        let consent = Consent {
            scrobble: true,
            now_playing: true,
            ..Consent::default()
        };
        let mut lastfm = Row::new(Service::LastFm);
        lastfm.worker = Some(lastfm_worker);
        let account = Account::LastFm(LastFmAccount::test_at(String::new()));
        lastfm.set_account(Some(account.clone()));
        lastfm.set_enabled(true);
        let play = Play {
            artist: "Fixture artist".into(),
            title: "Fixture track".into(),
            album: None,
            duration: std::time::Duration::from_secs(90),
            at: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1),
        };
        assert!(!lastfm.dispatch(Kind::Scrobble, &play, &deliveries));

        let mut listenbrainz = Row::new(Service::ListenBrainz);
        listenbrainz.worker = Some(listenbrainz_worker);
        listenbrainz.set_account(Some(Account::ListenBrainz(ListenBrainzAccount::test_at(
            String::new(),
        ))));
        listenbrainz.set_consent(consent);
        listenbrainz.set_enabled(true);
        let mut current = play.clone();
        assert!(!listenbrainz.dispatch(Kind::Scrobble, &play, &deliveries));
        assert!(listenbrainz_queue.is_empty());
        listenbrainz.scrobble_since = Some(play.at);

        lastfm.set_consent(consent);
        assert!(!lastfm.dispatch(Kind::Scrobble, &play, &deliveries));
        assert!(lastfm_queue.is_empty());
        assert!(lastfm.dispatch(Kind::NowPlaying, &play, &deliveries));
        assert!(matches!(
            lastfm_queue.try_recv().unwrap().kind,
            Kind::NowPlaying
        ));

        current.at = lastfm.scrobble_since.unwrap().max(current.at);
        assert!(lastfm.dispatch(Kind::Scrobble, &current, &deliveries));
        let queued = lastfm_queue.try_recv().unwrap();
        assert_eq!(queued.play.at, current.at);

        lastfm.set_account(Some(account));
        let rebound = lastfm.scrobble_since.unwrap();
        current.at = rebound - std::time::Duration::from_millis(1);
        lastfm.set_enabled(true);
        assert!(!lastfm.dispatch(Kind::Scrobble, &current, &deliveries));
        assert!(!queued.permit.load(Ordering::Acquire));
        assert!(lastfm_queue.is_empty());
        assert!(listenbrainz.dispatch(Kind::Scrobble, &current, &deliveries));
        assert!(matches!(
            listenbrainz_queue.try_recv().unwrap().kind,
            Kind::Scrobble
        ));
        assert!(delivered.is_empty());
    }

    #[test]
    fn a_consent_change_invalidates_already_queued_items() {
        let gate = SharedConsent::new();
        gate.set(Consent {
            scrobble: true,
            ..Consent::default()
        });
        let revision = gate.revision();
        assert!(gate.allows_at(Kind::Scrobble, revision));

        gate.set(Consent {
            now_playing: true,
            ..Consent::default()
        });
        assert!(!gate.allows_at(Kind::Scrobble, revision));
        assert!(!gate.allows_at(Kind::NowPlaying, revision));
        assert!(gate.allows_at(Kind::NowPlaying, gate.revision()));
    }
}
