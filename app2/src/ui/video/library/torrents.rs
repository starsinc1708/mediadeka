use super::*;
use crate::{
    playback::video::source::TorrServerStream,
    providers::torrserver::{Catalog, Server, Target},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const PAGE_SIZE: usize = 40;

#[derive(Default)]
pub(super) struct Shelf {
    server: Option<Server>,
    hash: Option<String>,
    scope: (String, String),
    data: Option<Catalog>,
    pending: Option<Cancel>,
    error: Option<String>,
    offset: usize,
}

struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl MainView {
    pub(in crate::ui) fn browse_torrserver(
        &mut self,
        server: Server,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.show_video_page(window, cx);
        self.video_library
            .select_section(VideoSection::Overview, cx);
        self.read_torrent_page(server, None, cx);
    }

    fn read_torrent_page(&mut self, server: Server, hash: Option<String>, cx: &mut Context<Self>) {
        let scope = self.video_scope();
        let shelf = &mut self.video_library.torrents;
        if shelf.scope != scope || shelf.server.as_ref() != Some(&server) || shelf.hash != hash {
            *shelf = Shelf::default();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        shelf.pending = Some(Cancel(cancel.clone()));
        shelf.scope = scope.clone();
        shelf.server = Some(server.clone());
        shelf.hash = hash.clone();
        shelf.error = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let token = cancel.clone();
            let result = crate::runtime::network()
                .spawn(move || server.read(hash.as_deref(), &token))
                .await;
            let _ = view.update(cx, |view, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                if view.video_scope() != scope {
                    view.video_library.torrents = Shelf::default();
                    return;
                }
                let shelf = &mut view.video_library.torrents;
                shelf.pending = None;
                match result {
                    Ok(data) => {
                        shelf.offset = shelf.offset.min(data.rows.len().saturating_sub(1))
                            / PAGE_SIZE
                            * PAGE_SIZE;
                        shelf.data = Some(data);
                    }
                    Err(error) => {
                        if error == tr!("video.remote.forbidden") {
                            shelf.data = None;
                        }
                        shelf.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn torrents_shelf(&self, cx: &Context<Self>) -> Option<Div> {
        let shelf = &self.video_library.torrents;
        if self.video_scope() != shelf.scope {
            return None;
        }
        let server = shelf.server.clone()?;
        let refresh = server.clone();
        let hash = shelf.hash.clone();
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .pt(px(space::LG))
            .child(
                button("torrserver-reload", tr!("video.remote.torrserver"), 102)
                    .text_size(px(text::SECTION_TITLE))
                    .child(tr!("video.remote.torrserver"))
                    .on_activate(cx.listener(move |view, _, _, cx| {
                        view.read_torrent_page(refresh.clone(), hash.clone(), cx)
                    })),
            );
        if shelf.hash.is_some() {
            let parent = server.clone();
            block = block.child(
                button("torrserver-back", tr!("video.library.back"), 103)
                    .child(tr!("video.library.back"))
                    .on_activate(cx.listener(move |view, _, _, cx| {
                        view.read_torrent_page(parent.clone(), None, cx)
                    })),
            );
        }
        if shelf.pending.is_some() {
            block = block.child(
                div()
                    .id("video-torrserver-loading")
                    .role(Role::Status)
                    .child(tr!("video.library.loading")),
            );
        }
        if let Some(error) = &shelf.error {
            block = block.child(
                div()
                    .id("video-torrserver-error")
                    .role(Role::Status)
                    .text_color(rgb(tokens::ERROR))
                    .child(error.clone()),
            );
        }
        if let Some(data) = &shelf.data {
            if remote_shelf_is_empty(
                data.rows.len(),
                shelf.pending.is_some(),
                shelf.error.is_some(),
                data.partial,
            ) {
                block = block.child(tr!("video.library.empty"));
            }
            for (index, row) in data
                .rows
                .iter()
                .skip(shelf.offset)
                .take(PAGE_SIZE)
                .enumerate()
            {
                let target = row.target.clone();
                let origin = server.clone();
                let scope = shelf.scope.clone();
                block = block.child(
                    button(
                        ("torrserver-entry", index),
                        row.label.clone(),
                        104 + index as isize,
                    )
                    .px(px(space::SM))
                    .py(px(space::XS))
                    .child(row.label.clone())
                    .on_activate(cx.listener(move |view, _, window, cx| {
                        if view.video_scope() != scope {
                            return;
                        }
                        match &target {
                            Target::Torrent(hash) => {
                                view.read_torrent_page(origin.clone(), Some(hash.clone()), cx)
                            }
                            Target::File(url) => {
                                if let Some(stream) = TorrServerStream::parse(url) {
                                    view.open_torrserver_video(stream, window, cx);
                                }
                            }
                        }
                    })),
                );
            }
            if data.partial {
                block = block.child(tr!("video.remote.partial"));
            }
            if shelf.offset > 0 {
                block = block.child(
                    button("torrserver-prev", tr!("video.remote.previous"), 145)
                        .child(tr!("video.remote.previous"))
                        .on_activate(cx.listener(|view, _, _, cx| {
                            view.video_library.torrents.offset =
                                view.video_library.torrents.offset.saturating_sub(PAGE_SIZE);
                            cx.notify();
                        })),
                );
            }
            if data.rows.len() > shelf.offset + PAGE_SIZE {
                block = block.child(
                    button("torrserver-next", tr!("video.remote.next"), 146)
                        .child(tr!("video.remote.next"))
                        .on_activate(cx.listener(|view, _, _, cx| {
                            view.video_library.torrents.offset += PAGE_SIZE;
                            cx.notify();
                        })),
                );
            }
        }
        Some(block)
    }
}
