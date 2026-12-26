use crate::{
    music::independent::Shelf,
    ui::{MainView, music::Request},
};
use gpui::Context;
use std::{
    future::{Future, poll_fn},
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
    time::{Duration, Instant},
};

pub(super) const BUDGET: Duration = Duration::from_secs(8);

pub(super) async fn until<T>(
    deadline: Instant,
    timer: impl Future,
    work: impl Future<Output = T>,
) -> Option<T> {
    let mut timer = pin!(timer);
    let mut work = pin!(work);
    poll_fn(|cx| {
        if Instant::now() >= deadline || timer.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        work.as_mut()
            .poll(cx)
            .map(|value| (Instant::now() < deadline).then_some(value))
    })
    .await
}

impl MainView {
    pub(super) fn start_public_shelves(&mut self, deadline: Instant, cx: &mut Context<Self>) {
        let Some(Ok(page)) = &self.music.public_detail else {
            return;
        };
        let shelves = Shelf::for_page(page).collect::<Vec<_>>();
        for shelf in shelves {
            self.start_public_shelf(shelf, deadline, false, cx);
        }
    }

    pub(super) fn retry_public_shelf(&mut self, shelf: Shelf, cx: &mut Context<Self>) {
        if self.fresh_public_display() {
            self.start_public_shelf(shelf, Instant::now() + BUDGET, true, cx);
            cx.notify();
        }
    }

    fn start_public_shelf(
        &mut self,
        shelf: Shelf,
        deadline: Instant,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let index = shelf as usize;
        if self.music.native_page.shelves[index].is_some() {
            return;
        }
        let Some(Ok(page)) = &mut self.music.public_detail else {
            return;
        };
        if Instant::now() >= deadline {
            shelf.apply(page, None);
            return;
        }
        let mut input = shelf.input(page);
        let selection = self.workspace.routes.selection().0;
        let epoch = crate::runtime::services::epoch();
        let cancelled = Arc::new(AtomicBool::new(false));
        let check = cancelled.clone();
        let stop = cancelled.clone();
        let timer = cx
            .background_executor()
            .timer(deadline.saturating_duration_since(Instant::now()));
        let work = cx.background_executor().spawn(async move {
            crate::runtime::network()
                .spawn(move || {
                    if Instant::now() < deadline && !stop.load(Ordering::Acquire) {
                        shelf.load(&mut input, force, &stop);
                    }
                    input
                })
                .await
        });
        let task = cx.spawn(async move |view, cx| {
            let result = until(deadline, timer, work).await;
            let _ = view.update(cx, |view, cx| {
                let slot = &mut view.music.native_page.shelves[index];
                if !slot
                    .as_ref()
                    .is_some_and(|job| Arc::ptr_eq(&job.cancelled, &check))
                {
                    return;
                }
                slot.take();
                if view.workspace.routes.selection().0 == selection
                    && crate::runtime::services::epoch() == epoch
                    && view.fresh_public_display()
                    && let Some(Ok(current)) = &mut view.music.public_detail
                {
                    shelf.apply(current, result);
                }
                cx.notify();
            });
        });
        self.music.native_page.shelves[index] = Some(Request {
            cancelled,
            _task: task,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::{pending, ready},
        task::{Context, Waker},
    };
    #[test]
    fn discovery_stalled_top_cannot_hold_another_shelf_or_extend_the_budget() {
        let mut cx = Context::from_waker(Waker::noop());
        let deadline = Instant::now() + BUDGET;
        let mut top = pin!(until(deadline, pending::<()>(), pending::<()>()));
        assert!(top.as_mut().poll(&mut cx).is_pending());
        for section in ["similar", "artwork", "albums", "retry"] {
            let mut work = pin!(until(deadline, pending::<()>(), ready(section)));
            assert_eq!(work.as_mut().poll(&mut cx), Poll::Ready(Some(section)));
        }
        let mut stalled = pin!(until(deadline, ready(()), pending::<()>()));
        assert_eq!(stalled.as_mut().poll(&mut cx), Poll::Ready(None));
        let mut expired = pin!(until(Instant::now(), pending::<()>(), ready(1)));
        assert_eq!(expired.as_mut().poll(&mut cx), Poll::Ready(None));
        assert_eq!(BUDGET, Duration::from_secs(8));
    }
}
