use std::time::Duration;

use gpui::{Context, Task};

use crate::{
    music::recommendations::wave::{self, DiscoveryBalance},
    ui::MainView,
};

const WRITE_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(super) struct BalanceUi {
    pub(super) value: DiscoveryBalance,
    pub(super) ready: bool,
    pub(super) failed: bool,
    pending: Option<DiscoveryBalance>,
    writer: Option<Task<()>>,
}

impl BalanceUi {
    pub(super) fn saving(&self) -> bool {
        self.writer.is_some()
    }
}

impl MainView {
    pub(in crate::ui) fn load_local_wave_balance(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| {
            let value = crate::runtime::disk().spawn(wave::balance::load).await;
            let _ = view.update(cx, |view, cx| {
                let mix = &mut view.home.mix;
                mix.local_wave_balance.value = value.unwrap_or_else(|error| {
                    eprintln!("Не удалось прочитать баланс локальной волны Mediadeka: {error}");
                    DiscoveryBalance::default()
                });
                mix.local_wave_balance.ready = true;
                mix.wave
                    .update_preferences(mix.mode, mix.local_wave_balance.value);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn set_local_wave_balance(&mut self, value: f64, cx: &mut Context<Self>) {
        let mix = &mut self.home.mix;
        if !mix.local_wave_balance.ready || mix.starting.is_some() || !value.is_finite() {
            return;
        }
        let level = value.round().clamp(0., f64::from(DiscoveryBalance::MAX)) as u8;
        let balance = DiscoveryBalance::new(level);
        if mix.local_wave_balance.value != balance {
            mix.local_wave_balance.value = balance;
            mix.wave.update_preferences(mix.mode, balance);
            self.queue_local_wave_balance(cx);
        }
    }

    pub(super) fn retry_local_wave_balance(&mut self, cx: &mut Context<Self>) {
        if self.home.mix.local_wave_balance.failed {
            self.queue_local_wave_balance(cx);
        }
    }

    fn queue_local_wave_balance(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.home.mix.local_wave_balance;
        state.pending = Some(state.value);
        state.failed = false;
        if state.writer.is_none() {
            state.writer = Some(cx.spawn(async move |view, cx| {
                loop {
                    cx.background_executor().timer(WRITE_INTERVAL).await;
                    let Ok(Some(value)) = view.update(cx, |view, _| {
                        view.home.mix.local_wave_balance.pending.take()
                    }) else {
                        break;
                    };
                    let result = crate::runtime::disk()
                        .spawn(move || wave::balance::save(value))
                        .await;
                    if let Err(error) = &result {
                        eprintln!("Не удалось сохранить баланс локальной волны Mediadeka: {error}");
                    }
                    let more = view.update(cx, |view, cx| {
                        let state = &mut view.home.mix.local_wave_balance;
                        if state.pending.is_some() {
                            return true;
                        }
                        state.failed = result.is_err();
                        state.writer = None;
                        view.finish_shutdown(cx);
                        cx.notify();
                        false
                    });
                    if !matches!(more, Ok(true)) {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }
}
