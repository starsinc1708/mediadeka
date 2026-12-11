use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) struct Preview<T> {
    epoch: u64,
    request: Option<Arc<AtomicBool>>,
    selected: Option<T>,
}

impl<T> Default for Preview<T> {
    fn default() -> Self {
        Self {
            epoch: 0,
            request: None,
            selected: None,
        }
    }
}

impl<T> Preview<T> {
    pub(super) fn begin(&mut self) -> (u64, Arc<AtomicBool>) {
        self.cancel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.request = Some(Arc::clone(&cancelled));
        (self.epoch, cancelled)
    }

    pub(super) fn epoch(&self) -> u64 {
        self.epoch
    }

    pub(super) fn finish(&mut self, epoch: u64) -> bool {
        self.epoch == epoch && self.request.take().is_some()
    }

    pub(super) fn selected(&self) -> Option<&T> {
        self.selected.as_ref()
    }

    pub(super) fn choose(&mut self, epoch: u64, target: T) {
        if self.epoch == epoch && self.request.is_none() && self.selected.is_none() {
            self.epoch += 1;
            self.selected = Some(target);
        }
    }

    pub(super) fn take(&mut self, epoch: u64) -> Option<T> {
        if self.epoch != epoch {
            return None;
        }
        let target = self.selected.take()?;
        self.epoch += 1;
        Some(target)
    }

    pub(super) fn cancel(&mut self) {
        self.epoch += 1;
        self.selected = None;
        if let Some(request) = self.request.take() {
            request.store(true, Ordering::Release);
        }
    }
}

impl<T> Drop for Preview<T> {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismissed_and_replaced_lookups_are_cancelled_and_cannot_finish_late() {
        let mut preview = Preview::<()>::default();
        let (old, old_cancelled) = preview.begin();
        let (current, cancelled) = preview.begin();
        assert!(old_cancelled.load(Ordering::Acquire));
        assert!(!preview.finish(old));
        assert!(!cancelled.load(Ordering::Acquire));
        preview.cancel();
        assert!(cancelled.load(Ordering::Acquire));
        assert!(!preview.finish(current));
        let (_, cancelled) = preview.begin();
        drop(preview);
        assert!(cancelled.load(Ordering::Acquire));
    }

    #[test]
    fn only_a_current_explicit_confirmation_can_consume_the_selected_destination() {
        let mut preview = Preview::default();
        let (old, _) = preview.begin();
        assert!(preview.finish(old));
        preview.choose(old, 1);
        assert_eq!(preview.selected(), Some(&1));
        let (current, _) = preview.begin();
        assert!(preview.finish(current));
        preview.choose(old, 2);
        assert_eq!(preview.selected(), None);
        preview.choose(current, 3);
        let cancelled = preview.epoch();
        assert_eq!(preview.take(cancelled), Some(3));
        preview.choose(preview.epoch(), 4);
        let confirmation = preview.epoch();
        assert_eq!(preview.take(cancelled), None);
        assert_eq!(preview.take(confirmation), Some(4));
        assert_eq!(preview.take(confirmation), None);
    }
}
