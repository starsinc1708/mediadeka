use gpui::Context;

use std::time::Duration;

use crate::storage::{LocalChange, LocalChangeReceipt, LocalChangeState, NewPin, StoreError};

use super::{MainView, PinId, PinnedKind, PinnedObject, Pins, Store, pin_span};

const PIN_FAILURE: &str = "navigation.pin-failed";
const PIN_PENDING: &str = "navigation.pin-pending";

#[derive(Clone)]
pub(in crate::ui) struct PinRequest {
    pub(in crate::ui) id: PinId,
    pub(super) title: String,
    pub(super) artwork: Option<String>,
    pub(super) link: Option<String>,
}

impl PinRequest {
    pub(in crate::ui) fn with_title(mut self, title: &str) -> Self {
        self.title = title.to_owned();
        self
    }

    pub(in crate::ui::workspace) fn into_storage(self) -> NewPin {
        let remote = self.id.provider.is_some();
        NewPin {
            id: self.id,
            title: remote.then_some(self.title),
            artwork: if remote { self.artwork } else { None },
            link: if remote { self.link } else { None },
        }
    }
}

#[derive(Clone)]
pub(super) enum PinCommand {
    Pin(PinRequest),
    Unpin(PinId),
    Move(PinId, bool),
    MoveTo(PinId, i64),
}

impl PinCommand {
    fn toggle_id(&self) -> Option<&PinId> {
        match self {
            Self::Pin(pin) => Some(&pin.id),
            Self::Unpin(id) => Some(id),
            Self::Move(..) | Self::MoveTo(..) => None,
        }
    }

    fn project(&self, items: &mut Vec<PinnedObject>) {
        match self {
            Self::Pin(pin) if items.iter().all(|item| item.id != pin.id) => {
                items.push(PinnedObject {
                    id: pin.id.clone(),
                    title: pin.title.clone(),
                    artwork: pin.artwork.clone(),
                    link: pin.link.clone(),
                    position: items.len() as i64,
                });
            }
            Self::Unpin(id) => items.retain(|pin| &pin.id != id),
            _ => {}
        }
    }

    fn execute(
        self,
        receipt: Option<LocalChangeReceipt>,
    ) -> (
        Result<LocalChangeState, StoreError>,
        Option<Vec<PinnedObject>>,
    ) {
        let (store, receipt) = match (Store::open_default(), receipt) {
            (Ok(store), receipt) => (store, receipt),
            (Err(error), Some(receipt)) => {
                eprintln!("Не удалось открыть журнал закреплённого Mediadeka: {error}");
                return (Ok(LocalChangeState::Pending(receipt)), None);
            }
            (Err(error), None) => return (Err(error), None),
        };
        let result = if let Some(receipt) = receipt {
            store.resume_local_change(receipt)
        } else {
            let change = match self {
                Self::Pin(pin) => LocalChange::Pin(pin.into_storage()),
                Self::Unpin(id) => LocalChange::Unpin(id),
                Self::Move(id, up) => LocalChange::MovePin(id, up),
                Self::MoveTo(id, position) => LocalChange::MovePinTo(id, position),
            };
            store.write_local_change(change)
        };
        if matches!(result, Ok(LocalChangeState::Pending(_))) {
            return (result, None);
        }
        let items = match store.pinned_objects() {
            Ok(items) => Some(items),
            Err(error) => {
                eprintln!("Не удалось прочитать закреплённое Mediadeka: {error}");
                None
            }
        };
        (result, items)
    }
}

impl Pins {
    fn projected(&self) -> Vec<PinnedObject> {
        let mut items = self.committed.clone();
        for command in self.pending.iter().chain(self.failed.iter()) {
            command.project(&mut items);
        }
        for (index, pin) in items.iter_mut().enumerate() {
            pin.position = index as i64;
        }
        items
    }
}

impl MainView {
    pub(in crate::ui) fn toggle_pin(&mut self, pin: PinRequest, cx: &mut Context<Self>) {
        if self.pin_pending(&pin.id) {
            return;
        }
        let command = if self.pins.contains(&pin.id) {
            PinCommand::Unpin(pin.id)
        } else {
            PinCommand::Pin(pin)
        };
        self.queue_pin(command, cx);
    }

    fn pin_pending(&self, id: &PinId) -> bool {
        self.pins
            .pending
            .iter()
            .any(|command| command.toggle_id() == Some(id))
    }

    pub(in crate::ui) fn pin_status(&self, id: &PinId) -> Option<&'static str> {
        self.pin_pending(id)
            .then_some(crate::tr!("navigation.pin-saving"))
    }

    pub(super) fn queue_pin(&mut self, command: PinCommand, cx: &mut Context<Self>) {
        if self.pins.waiting_for_replay
            && matches!(
                (&command, self.pins.pending.front()),
                (PinCommand::Move(id, up), Some(PinCommand::Move(pending, direction)))
                    if id == pending && up == direction
            )
        {
            return;
        }
        self.player.update(cx, |player, cx| {
            player.clear_localized_notice(PIN_FAILURE, cx)
        });
        self.pins.failed = None;
        self.settings_saved = false;
        let departing = match &command {
            PinCommand::Unpin(id) if id.kind == PinnedKind::Playlist => Some(id.clone()),
            _ => None,
        };
        let toggle = command.toggle_id().is_some();
        self.pins.pending.push_back(command);
        if toggle {
            let items = self.pins.projected();
            if let Some(id) = departing.as_ref()
                && !self.reduced_motion
                && !cx.reduce_motion()
            {
                self.pins.animate_departure(id, &items);
            }
            self.pins.replace(items, cx);
            cx.notify();
        }
        if self.pins.write.is_some() {
            return;
        }
        self.start_pin_writer(cx);
    }

    pub(in crate::ui) fn start_pin_writer(&mut self, cx: &mut Context<Self>) {
        if self.pins.write.is_some() || self.pins.pending.is_empty() {
            return;
        }
        // A startup read must not overwrite a more recent committed change.
        self.pins.load = None;
        let task = cx.spawn(async move |view, cx| {
            let mut receipt = None;
            while let Ok(Some(next)) = view.update(cx, |view, _| view.pins.pending.front().cloned())
            {
                let retry = receipt.take();
                let (result, items) = crate::runtime::database()
                    .spawn(move || next.execute(retry))
                    .await;
                let result = match result {
                    Ok(LocalChangeState::Applied) => Ok(()),
                    Ok(LocalChangeState::Pending(pending)) => {
                        receipt = Some(pending);
                        if view
                            .update(cx, |view, cx| {
                                if !view.pins.waiting_for_replay {
                                    view.pins.waiting_for_replay = true;
                                    view.player.update(cx, |bar, cx| {
                                        bar.show_notice(
                                            crate::localization::text(PIN_PENDING).into(),
                                            cx,
                                        );
                                    });
                                    view.finish_shutdown(cx);
                                }
                            })
                            .is_err()
                        {
                            return;
                        }
                        cx.background_executor().timer(Duration::from_secs(2)).await;
                        continue;
                    }
                    Err(error) => Err(error),
                };
                if view
                    .update(cx, |view, cx| view.finish_pin_change(result, items, cx))
                    .is_err()
                {
                    return;
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.pins.write = None;
                if std::mem::take(&mut view.pins.refresh_after_write) {
                    view.refresh_pins(cx);
                }
                view.start_pin_writer(cx);
                view.finish_shutdown(cx);
            });
        });
        self.pins.write = Some(task);
    }

    fn finish_pin_change(
        &mut self,
        result: Result<(), StoreError>,
        items: Option<Vec<PinnedObject>>,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = self.pins.pending.pop_front() else {
            return;
        };
        if std::mem::take(&mut self.pins.waiting_for_replay) {
            self.player
                .update(cx, |bar, cx| bar.clear_localized_notice(PIN_PENDING, cx));
        }
        if let Some(items) = items {
            self.pins.committed = items;
        } else {
            if result.is_ok() {
                // The write committed. Reuse that known change until the full snapshot can be read.
                command.project(&mut self.pins.committed);
            }
            self.pins.refresh_after_write = true;
        }
        if let Err(error) = result {
            eprintln!("Не удалось изменить закреплённое Mediadeka: {error}");
            if let PinCommand::Unpin(id) = &command {
                self.pins.exits.forget(pin_span(id));
            }
            self.pins.failed = Some(command);
            self.player.update(cx, |player, cx| {
                player.show_notice(crate::localization::text(PIN_FAILURE).into(), cx);
            });
        } else {
            self.settings_saved = true;
        }
        self.pins.replace(self.pins.projected(), cx);
        cx.notify();
    }

    pub(in crate::ui) fn retry_pin_save(&mut self, cx: &mut Context<Self>) {
        if self.pins.write.is_some() {
            return;
        }
        if let Some(command) = self.pins.failed.take() {
            self.pins.pending.push_front(command);
            self.start_pin_writer(cx);
            cx.notify();
        }
    }
}
