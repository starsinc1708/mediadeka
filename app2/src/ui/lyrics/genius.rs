use crate::{tr, trf};

use gpui::{
    App, Context, Div, FontWeight, IntoElement, Role, Stateful, Task, Window, div, prelude::*, px,
    rgb,
};
use guise::{Icon, IconName};

use crate::{
    music::lyrics::{
        Line, Recording, Source,
        genius::{self, Access, Annotation, Song},
    },
    storage::Store,
    ui::{
        components::{Activate, button},
        design_system::controls::{self, ControlState, ControlVariant},
        fluid_glass::tokens::{size, space, text},
        theme::{ELEVATED, primary, secondary},
    },
};

use super::{Job, LyricsView};

#[derive(Default)]
pub(super) struct Genius {
    pub(super) song: Option<Song>,
    pub(super) open_note: Option<(usize, u64)>,
    pub(super) rows: Vec<Vec<usize>>,
    job: Option<Job>,
    writing: Option<Task<()>>,
    started: bool,
    failed: bool,
    pending_access: Option<Access>,
}

impl Genius {
    pub(in crate::ui) fn is_writing(&self) -> bool {
        self.writing.is_some()
    }

    pub(super) fn is_pending(&self) -> bool {
        self.job.is_some() || self.writing.is_some()
    }

    #[cfg(feature = "capture")]
    pub(super) fn failed(&self) -> bool {
        self.failed
    }
}

impl LyricsView {
    pub(super) fn start_genius(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.genius.started || self.genius.is_pending() {
            return;
        }
        let Some(entry) = self.entry.as_ref() else {
            return;
        };
        let recording = Recording::from_entry(entry);
        self.genius.started = true;
        self.genius.failed = false;
        self.genius.job = Some(Job::run(
            cx,
            move |flag, sender| {
                let store = Store::open_default().map_err(|error| error.to_string())?;
                let song = genius::load(&store, &recording, flag, |cached| {
                    if cached.is_current(&store) {
                        let _ = sender.send_blocking(Some(cached));
                    }
                })?;
                let _ = sender.send_blocking(song.filter(|song| song.is_current(&store)));
                Ok(())
            },
            |view, song, cx| {
                view.genius.song = song;
                view.indices_changed(cx);
            },
            |view, result, _| {
                view.genius.job = None;
                view.genius.failed = result.is_err();
            },
        ));
    }

    fn change_access(&mut self, access: Access, cx: &mut Context<Self>) {
        let Some(song) = self.genius.song.clone() else {
            return;
        };
        if access == Access::Link {
            if let Some(current) = self.genius.song.as_mut() {
                current.access = Access::Link;
                current.revoked = true;
                current.lyrics = None;
                current.annotations.clear();
            }
            self.genius.open_note = None;
            self.indices_changed(cx);
        }
        self.genius.job = None;
        self.genius.pending_access = None;
        self.genius.failed = false;
        let (sender, receiver) = async_channel::bounded(1);
        // An explicit permission change must persist even if the user closes
        // the panel before SQLite completes it. Only delivery to the old view
        // is cancelled when the track changes.
        cx.foreground_executor()
            .spawn(schedule_access(move || {
                let result = Store::open_default()
                    .map_err(|error| error.to_string())
                    .and_then(|store| genius::set_access(&store, &song, access));
                let _ = sender.send_blocking(result);
            }))
            .detach();
        self.genius.writing = Some(cx.spawn(async move |view, cx| {
            if let Ok(result) = receiver.recv().await {
                let _ = view.update(cx, |view, cx| {
                    view.genius.writing = None;
                    view.genius.failed = result.is_err();
                    if result.is_ok() {
                        view.genius.started = false;
                        view.start_genius(cx);
                    }
                    cx.notify();
                });
            }
        }));
        cx.notify();
    }

    pub(super) fn remap_annotations(&mut self) {
        self.genius.rows = match (self.current_text(), self.genius.song.as_ref()) {
            (Some(text), Some(song)) => annotation_rows(&text.lines, &song.annotations),
            _ => Vec::new(),
        };
        if let Some((row, id)) = self.genius.open_note
            && !self
                .genius
                .rows
                .get(row)
                .into_iter()
                .flatten()
                .any(|&index| {
                    self.genius
                        .song
                        .as_ref()
                        .is_some_and(|song| song.annotations[index].id == id)
                })
        {
            self.genius.open_note = None;
        }
    }

    pub(super) fn notes_for_line(&self, row: usize, cx: &Context<Self>) -> impl IntoElement {
        let Some(song) = &self.genius.song else {
            return div();
        };
        div().flex_none().flex().items_start().children(
            self.genius
                .rows
                .get(row)
                .into_iter()
                .flatten()
                .filter_map(|&index| {
                    let note = song.annotations.get(index)?;
                    let id = note.id;
                    let opens = self.genius.open_note != Some((row, id));
                    let toggle = cx.listener(move |view, _: &(), _, cx| {
                        view.genius.open_note = opens.then_some((row, id));
                        cx.notify();
                    });
                    let element_id = format!("lyrics-note-{row}-{id}");
                    let label = tr!("lyrics.genius.annotation");
                    Some(
                        ControlVariant::GhostIcon
                            .paint(
                                button(element_id, label, 570)
                                    .size(px(size::XS))
                                    .justify_center()
                                    .tooltip(guise::tooltip(label)),
                                controls::material(cx),
                                ControlState {
                                    active: !opens,
                                    ..Default::default()
                                },
                            )
                            .child(Icon::new(IconName::MessageSquareText).pixel_size(px(space::LG)))
                            .on_toggle(!opens, toggle)
                            .into_any_element(),
                    )
                }),
        )
    }

    pub(super) fn annotation_body(&self, row: usize) -> Option<Div> {
        let (open_row, id) = self.genius.open_note?;
        if open_row != row {
            return None;
        }
        let note = self
            .genius
            .song
            .as_ref()?
            .annotations
            .iter()
            .find(|note| note.id == id)?;
        Some(
            div().w_full().child(
                div()
                    .id(format!("lyrics-note-body-{row}"))
                    .accessibility_id(format!("lyrics-note-body-{row}"))
                    .role(Role::Group)
                    .aria_label(tr!("lyrics.genius.annotation"))
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .m(px(3.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(rgb(ELEVATED))
                    .text_color(primary())
                    .child(note.text.clone()),
            ),
        )
    }

    pub(super) fn genius_footer(&self, cx: &Context<Self>) -> Option<Div> {
        let Some(song) = &self.genius.song else {
            return (self.genius.failed && self.selection == Some(Source::Genius)).then(|| {
                div()
                    .text_color(secondary())
                    .child(tr!("lyrics.genius.unavailable"))
            });
        };
        let href = song.url.as_ref().filter(|url| {
            url::Url::parse(url).is_ok_and(|url| {
                url.scheme() == "https"
                    && matches!(url.host_str(), Some("genius.com" | "www.genius.com"))
            })
        });
        let busy = self.genius.is_pending();
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(5.))
                .mt(px(12.))
                .p(px(10.))
                .rounded(px(8.))
                .bg(rgb(ELEVATED))
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(secondary())
                .child(
                    div()
                        .text_color(primary())
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr!("lyrics.genius.details")),
                )
                .when(!song.writers.is_empty(), |section| {
                    section.child(trf!(
                        "lyrics.genius.writers",
                        names = song.writers.join(", ")
                    ))
                })
                .when(!song.producers.is_empty(), |section| {
                    section.child(trf!(
                        "lyrics.genius.producers",
                        names = song.producers.join(", ")
                    ))
                })
                .children(href.map(|url| {
                    let url = url.clone();
                    let label = trf!(
                        "lyrics.genius.open-song",
                        title = song.title,
                        artist = song.artist
                    );
                    self.paint_genius_action(button("lyrics-genius-url", label, 575), cx)
                        .child(tr!("lyrics.genius.open"))
                        .on_activate(move |_, _, cx| cx.open_url(&url))
                }))
                .when(busy, |section| section.child(tr!("lyrics.genius.refresh")))
                .when(self.genius.failed || song.issue.is_some(), |section| {
                    section.child(tr!("lyrics.genius.refresh-error"))
                })
                .when(!busy && href.is_some(), |section| {
                    section.child(self.access_controls(song, cx))
                }),
        )
    }

    fn access_controls(&self, song: &Song, cx: &Context<Self>) -> Div {
        if let Some(access) = self.genius.pending_access {
            let description = match access {
                Access::Read => tr!("lyrics.genius.confirm-read"),
                Access::Save => tr!("lyrics.genius.confirm-save"),
                Access::Link => unreachable!("revocation requires no confirmation"),
            };
            return div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(description)
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(self.access_button(
                            "lyrics-genius-confirm",
                            tr!("lyrics.genius.confirm"),
                            cx.listener(move |view, _, _, cx| view.change_access(access, cx)),
                            cx,
                        ))
                        .child(self.access_button(
                            "lyrics-genius-cancel",
                            tr!("lyrics.genius.cancel"),
                            cx.listener(|view, _, _, cx| {
                                view.genius.pending_access = None;
                                cx.notify();
                            }),
                            cx,
                        )),
                );
        }
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(8.))
            .gap_y(px(2.))
            .when(song.access != Access::Read, |row| {
                row.child(self.access_button(
                    "lyrics-genius-read",
                    tr!("lyrics.genius.allow-reading"),
                    cx.listener(|view, _, _, cx| {
                        view.genius.pending_access = Some(Access::Read);
                        cx.notify();
                    }),
                    cx,
                ))
            })
            .when(song.access != Access::Save, |row| {
                row.child(self.access_button(
                    "lyrics-genius-save",
                    tr!("lyrics.genius.allow-saving"),
                    cx.listener(|view, _, _, cx| {
                        view.genius.pending_access = Some(Access::Save);
                        cx.notify();
                    }),
                    cx,
                ))
            })
            .when(
                !song.revoked && (song.access != Access::Link || !song.annotations.is_empty()),
                |row| {
                    row.child(self.access_button(
                        "lyrics-genius-revoke",
                        tr!("lyrics.genius.revoke"),
                        cx.listener(|view, _, _, cx| view.change_access(Access::Link, cx)),
                        cx,
                    ))
                },
            )
    }

    fn access_button(
        &self,
        id: &'static str,
        label: &'static str,
        listener: impl Fn(&(), &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> Stateful<Div> {
        self.paint_genius_action(button(id, label, 576), cx)
            .child(label)
            .on_activate(listener)
    }

    fn paint_genius_action(&self, action: Stateful<Div>, cx: &App) -> Stateful<Div> {
        ControlVariant::TextAction.paint(
            action
                .flex_none()
                .self_start()
                .h(px(size::XS))
                .px(px(space::SM))
                .text_size(px(text::CAPTION)),
            controls::material(cx),
            ControlState::default(),
        )
    }
}

fn schedule_access(
    work: impl FnOnce() + Send + 'static,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    crate::runtime::database().spawn(work)
}

fn normalize(text: &str) -> String {
    let mut out = String::new();
    for part in text
        .split(|character: char| !character.is_alphanumeric())
        .filter(|part| !part.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(part.chars().flat_map(char::to_lowercase));
    }
    out
}

/// The note stays beside the start of its fragment even when the fragment spans
/// several lyric rows. Exact word boundaries distinguish a word from a suffix.
fn annotation_rows(lines: &[Line], annotations: &[Annotation]) -> Vec<Vec<usize>> {
    let mut body = String::new();
    let mut positions = Vec::with_capacity(lines.len());
    for line in lines {
        body.push(' ');
        positions.push(body.len());
        body.push_str(&normalize(&line.text));
    }
    let mut rows = vec![Vec::new(); lines.len()];
    for (index, annotation) in annotations.iter().enumerate() {
        let fragment = normalize(&annotation.fragment);
        if fragment.is_empty() {
            continue;
        }
        for (start, _) in body.match_indices(&fragment) {
            let end = start + fragment.len();
            if body.as_bytes().get(start - 1) != Some(&b' ')
                || body.as_bytes().get(end).is_some_and(|&byte| byte != b' ')
            {
                continue;
            }
            let row = positions.partition_point(|&position| position <= start) - 1;
            if rows[row].last() != Some(&index) {
                rows[row].push(index);
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_write_does_not_consume_network_capacity_under_sqlite_contention() {
        use rusqlite::Connection;
        use std::{
            process::Command,
            sync::{atomic::Ordering, mpsc},
            thread,
            time::{Duration, Instant},
        };

        const CHILD: &str = "MEDIADEKA_TEST_GENIUS_ACCESS_POOLS";
        const TEST: &str = "ui::lyrics::genius::tests::access_write_does_not_consume_network_capacity_under_sqlite_contention";
        if std::env::var_os(CHILD).is_none() {
            let profile = tempfile::tempdir().unwrap();
            let stdout = std::fs::File::create(profile.path().join("stdout")).unwrap();
            let stderr = std::fs::File::create(profile.path().join("stderr")).unwrap();
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([TEST, "--exact", "--nocapture"])
                .env(CHILD, "1")
                .env("MEDIADEKA_NATIVE_E2E", "1")
                .env("MEDIADEKA_PROFILE_DIR", profile.path().join("profile"))
                .stdout(stdout)
                .stderr(stderr)
                .spawn()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break Some(status);
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    child.wait().unwrap();
                    break None;
                }
                thread::sleep(Duration::from_millis(10));
            };
            assert!(
                status.is_some_and(|status| status.success()),
                "child failed or timed out: {}{}",
                std::fs::read_to_string(profile.path().join("stdout")).unwrap_or_default(),
                std::fs::read_to_string(profile.path().join("stderr")).unwrap_or_default()
            );
            return;
        }
        let store = Store::open_default().unwrap();
        let db_path = store.directory().join("mediadeka.sqlite3");
        let writer = Connection::open(db_path).unwrap();
        writer
            .execute(
                "UPDATE genius_connection SET credential_ref = 'synthetic' WHERE singleton = 1",
                [],
            )
            .unwrap();
        let url = "https://genius.com/Synthetic-fixture-lyrics";
        store.set_genius_access(0, url, 2).unwrap();
        store
            .save_genius_snapshot(
                1,
                "fixture",
                crate::storage::GeniusSnapshotKind::Lyrics,
                url,
                &"fixture",
                Some(1000),
            )
            .unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let (ready, ready_rx) = mpsc::channel();
        let (release, releases) = async_channel::bounded::<()>(3);
        let mut blockers = Vec::new();
        for _ in 0..3 {
            let ready = ready.clone();
            let releases = releases.clone();
            blockers.push(thread::spawn(move || {
                crate::runtime::wait(crate::runtime::network().spawn(move || {
                    ready.send(()).unwrap();
                    let _ = releases.recv_blocking();
                }))
            }));
        }
        for _ in 0..3 {
            ready_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        crate::storage::GENIUS_BUSY_OBSERVED.store(false, Ordering::Release);
        let (done, done_rx) = mpsc::channel();
        let (sender, receiver) = async_channel::bounded::<()>(1);
        drop(receiver);
        let work_store = store.clone();
        let worker = thread::spawn(move || {
            crate::runtime::wait(schedule_access(move || {
                let result = work_store.set_genius_access_probed(1, url, 0);
                let _ = sender.send_blocking(());
                done.send(result).unwrap();
            }))
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while !crate::storage::GENIUS_BUSY_OBSERVED.load(Ordering::Acquire)
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(
            crate::storage::GENIUS_BUSY_OBSERVED.load(Ordering::Acquire),
            "write must reach SQLite busy handler"
        );
        let (marker, observed) = mpsc::channel();
        let marker_thread = thread::spawn(move || {
            crate::runtime::wait(crate::runtime::network().spawn(move || {
                marker.send(()).unwrap();
            }))
        });
        observed
            .recv_timeout(Duration::from_secs(1))
            .expect("SQLite wait must not occupy the network worker");
        assert!(matches!(done_rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        writer.execute_batch("ROLLBACK").unwrap();
        done_rx
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        let epoch: i64 = writer
            .query_row(
                "SELECT epoch FROM genius_connection WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let access: i64 = writer
            .query_row(
                "SELECT access FROM genius_access WHERE url = ?1",
                [url],
                |row| row.get(0),
            )
            .unwrap();
        let remaining: i64 = writer
            .query_row(
                "SELECT count(*) FROM genius_snapshot WHERE url = ?1 AND kind = 'lyrics'",
                [url],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!((epoch, access, remaining), (2, 0, 0));
        assert!(
            store
                .genius_snapshot::<String>(2, "fixture", crate::storage::GeniusSnapshotKind::Lyrics)
                .unwrap()
                .is_none()
        );
        assert!(store.set_genius_access(1, url, 2).is_err());
        for _ in 0..3 {
            release.send_blocking(()).unwrap();
        }
        for blocker in blockers {
            blocker.join().unwrap();
        }
        marker_thread.join().unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn a_note_can_match_the_start_of_a_multi_line_fragment() {
        let lines =
            ["Сначала свет.", "Горят огни", "🎵 Снова свет", "светлячок"].map(|text| Line {
                text: text.into(),
                time_ms: None,
                romanization: None,
                words: Vec::new(),
            });
        let notes = ["СВЕТ\nгорят огни", "свет"].map(|fragment| Annotation {
            id: 1,
            fragment: fragment.into(),
            text: "Пояснение".into(),
        });
        assert_eq!(
            annotation_rows(&lines, &notes),
            [vec![0, 1], vec![], vec![1], vec![]]
        );
    }
}
