pub(in crate::ui) mod yandex;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{Context, Task, Window};
use guise::Button;

use crate::{providers::ProviderId, state::ConnectionMaintenance, storage::Store};

use super::MainView;

pub(in crate::ui) struct SourceFailure {
    pub(in crate::ui) message: String,
    pub(in crate::ui) needs_sign_in: bool,
}

impl MainView {
    pub(in crate::ui) fn open_provider_recovery(
        &mut self,
        provider: ProviderId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_connections_settings(window, cx);
        self.open_settings_connection(provider, window, cx);
    }

    pub(in crate::ui) fn provider_recovery_action(
        &self,
        id: &'static str,
        provider: ProviderId,
        order: isize,
        cx: &Context<Self>,
    ) -> Button {
        let name = match provider {
            ProviderId::YandexMusic => crate::tr!("connection.yandex-object"),
            provider => provider.display_name(),
        };
        if !crate::providers::sign_in_available(provider) {
            return Button::new(id, crate::tr!("home.unavailable"))
                .accessible_name(format!(
                    "{name} · {}",
                    crate::tr!("provider.service-unconfigured")
                ))
                .disabled(true);
        }
        Button::new(id, crate::trf!("connection.connect-provider", name = name))
            .tab_order(order)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.open_provider_recovery(provider, window, cx);
            }))
    }

    pub(in crate::ui) fn connected_provider_profile(&self, provider: ProviderId) -> Option<&str> {
        self.state
            .home_view()?
            .0
            .accounts
            .iter()
            .find(|account| account.provider == provider)
            .map(|account| account.profile.id.as_str())
    }
}

const CHECK_TICK: Duration = Duration::from_secs(30);

pub(super) struct ConnectionWorker {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl ConnectionWorker {
    pub(super) fn start(cx: &mut Context<MainView>) -> Self {
        let cancelled = Arc::new(AtomicBool::new(false));
        let running = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let mut maintenance = ConnectionMaintenance::default();
            loop {
                if running.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(generation) =
                    view.update(cx, |view, _| view.state.connection_check_generation())
                else {
                    break;
                };
                let updates = match crate::runtime::database()
                    .spawn_with(crate::runtime::Priority::Background, Store::open_default)
                    .await
                {
                    Ok(store) => maintenance.poll_async(&store, running.clone()).await,
                    Err(error) => Err(error),
                };
                if let (Some(generation), Ok(updates)) = (generation, updates)
                    && view
                        .update(cx, |view, cx| {
                            view.apply_connection_checks(generation, updates, cx)
                        })
                        .is_err()
                {
                    break;
                }
                cx.background_executor().timer(CHECK_TICK).await;
            }
        });
        Self {
            cancelled,
            _task: task,
        }
    }
}

impl Drop for ConnectionWorker {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}
