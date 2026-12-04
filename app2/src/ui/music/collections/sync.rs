#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Sync {
    done: usize,
    total: usize,
    pub(super) updated: bool,
}

impl Sync {
    pub(super) fn begin(&mut self) {
        *self = Self::default();
    }

    pub(super) fn progress(&mut self, done: usize, total: usize) {
        self.done = done;
        self.total = total;
    }

    pub(super) fn complete(&mut self) -> bool {
        let synced = self.total > 0;
        self.done = 0;
        self.total = 0;
        self.updated = synced;
        synced
    }

    pub(super) fn clear(&mut self) {
        self.updated = false;
    }

    pub(super) fn caption(&self) -> Option<String> {
        self.counts()
            .map(|(done, total)| crate::trf!("library.sync-count", done = done, total = total))
    }

    pub(super) fn loading_label(&self) -> String {
        labelled(crate::tr!("library.loading-collections"), self.caption())
    }

    pub(super) fn refreshing_label(&self) -> String {
        labelled(crate::tr!("library.refreshing-collections"), self.caption())
    }

    fn counts(&self) -> Option<(usize, usize)> {
        (self.total > 1).then_some((self.done, self.total))
    }
}

fn labelled(base: &str, caption: Option<String>) -> String {
    match caption {
        Some(count) => format!("{base} · {count}"),
        None => base.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::Sync;

    #[test]
    fn progress_bursts_keep_only_the_latest_completed_count() {
        let mut sync = Sync::default();
        for done in 0..=2 {
            sync.progress(done, 3);
        }
        assert_eq!(sync.caption().as_deref(), Some("2 из 3"));
        assert_eq!(sync.refreshing_label(), "Обновляем коллекции… · 2 из 3");
    }

    #[test]
    fn unknown_or_single_source_shows_no_count() {
        let mut sync = Sync::default();
        assert_eq!(sync.caption(), None);
        assert_eq!(sync.loading_label(), "Загружаем коллекции…");
        sync.progress(0, 0);
        assert_eq!(sync.caption(), None);
        sync.progress(0, 1);
        assert_eq!(sync.loading_label(), "Загружаем коллекции…");
        sync.progress(1, 1);
        assert_eq!(sync.caption(), None);
    }
}
