use super::*;
use crate::{
    playback::video::source::VideoSource,
    providers::{
        ErrorKind, ProviderId,
        jellyfin_video::{self as api, Collection, Page},
    },
    storage::Account,
    video::jellyfin_locator_item,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(super) struct Shelf {
    profile: String,
    path: Vec<(Collection, usize)>,
    data: Option<(Account, Page)>,
    pending: Option<Cancel>,
    error: Option<String>,
}

struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl MainView {
    fn jellyfin_profile(&self) -> Option<String> {
        let (provider, profile) = self.video_scope();
        (provider == ProviderId::Jellyfin.as_str() && !profile.is_empty()).then_some(profile)
    }

    pub(super) fn open_saved_jellyfin(
        &mut self,
        locator: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.jellyfin_profile() else {
            return;
        };
        let Some(item) = jellyfin_locator_item(&profile, locator).map(str::to_owned) else {
            return;
        };
        let expected = profile.clone();
        cx.spawn_in(window, async move |view, cx| {
            let account = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default().ok()?;
                    store
                        .account(ProviderId::Jellyfin, &expected)
                        .ok()
                        .flatten()
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                if view.jellyfin_profile().as_deref() != Some(profile.as_str()) {
                    return;
                }
                if let Some(account) = account {
                    view.open_video_source(
                        VideoSource::Jellyfin {
                            account,
                            item,
                            resume_ms: 0,
                        },
                        window,
                        cx,
                    );
                } else {
                    view.video_library.error = Some(tr!("playlist.source-disconnected").to_owned());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn fetch_jellyfin_shelf(&mut self, path: Vec<(Collection, usize)>, cx: &mut Context<Self>) {
        let Some(profile) = self.jellyfin_profile() else {
            return;
        };
        let (collection, offset) = path.last().cloned().unwrap_or_default();
        let shelf = &mut self.video_library.remote;
        if shelf.path != path || shelf.profile != profile {
            shelf.data = None;
        }
        shelf.profile = profile.clone();
        shelf.path = path;
        shelf.error = None;
        let cancelled = Arc::new(AtomicBool::new(false));
        shelf.pending = Some(Cancel(cancelled.clone()));
        cx.notify();
        cx.spawn(async move |view, cx| {
            let expected = profile.clone();
            let cancel = cancelled.clone();
            let result = crate::runtime::network()
                .spawn(move || {
                    let store = Store::open_default().map_err(|e| (true, e.to_string()))?;
                    let disconnected = || (true, tr!("playlist.source-disconnected").to_owned());
                    let account = store
                        .account(ProviderId::Jellyfin, &expected)
                        .map_err(|e| (true, e.to_string()))?
                        .ok_or_else(disconnected)?;
                    let credentials = store
                        .credentials(&account)
                        .map_err(|e| (true, e.to_string()))?
                        .ok_or_else(disconnected)?;
                    if !store.account_binding_is_current(&account).unwrap_or(false) {
                        return Err(disconnected());
                    }
                    let page = api::page(&credentials, &expected, &collection, offset, &cancel)
                        .map_err(|e| {
                            (
                                matches!(
                                    e.kind,
                                    ErrorKind::Expired | ErrorKind::Revoked | ErrorKind::Rejected
                                ),
                                e.message,
                            )
                        })?;
                    if !store.account_binding_is_current(&account).unwrap_or(false) {
                        return Err(disconnected());
                    }
                    Ok((account, page))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if cancelled.load(Ordering::Acquire) {
                    return;
                }
                if view.jellyfin_profile().as_deref() != Some(profile.as_str()) {
                    view.video_library.remote = Shelf::default();
                    return;
                }
                let shelf = &mut view.video_library.remote;
                shelf.pending = None;
                match result {
                    Ok(data) => shelf.data = Some(data),
                    Err((discard, message)) => {
                        if discard {
                            shelf.data = None;
                        }
                        shelf.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn jellyfin_shelf(&self, cx: &Context<Self>) -> Option<Div> {
        let profile = self.jellyfin_profile()?;
        let shelf = &self.video_library.remote;
        let scoped = shelf.profile == profile;
        let nav = if scoped {
            shelf.path.clone()
        } else {
            Vec::new()
        };
        let refresh = nav.clone();
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .pt(px(space::LG))
            .child(
                button("video-jellyfin-browse", tr!("video.remote.jellyfin"), 30)
                    .text_size(px(text::SECTION_TITLE))
                    .child(tr!("video.remote.jellyfin"))
                    .on_activate(cx.listener(move |view, _, _, cx| {
                        view.fetch_jellyfin_shelf(refresh.clone(), cx)
                    })),
            );
        if !scoped {
            return Some(block);
        }
        if !nav.is_empty() {
            let mut parent = nav.clone();
            parent.pop();
            block = block.child(
                button("video-jellyfin-back", tr!("video.library.back"), 31)
                    .child(tr!("video.library.back"))
                    .on_activate(cx.listener(move |view, _, _, cx| {
                        view.fetch_jellyfin_shelf(parent.clone(), cx)
                    })),
            );
        }
        if shelf.pending.is_some() {
            block = block.child(
                div()
                    .id("video-jellyfin-loading")
                    .role(Role::Status)
                    .child(tr!("video.library.loading")),
            );
        }
        if let Some(error) = &shelf.error {
            block = block.child(
                div()
                    .id("video-jellyfin-error")
                    .role(Role::Status)
                    .text_color(rgb(tokens::ERROR))
                    .child(error.clone()),
            );
        }
        if let Some((account, page)) = &shelf.data {
            if remote_shelf_is_empty(
                page.entries.len(),
                shelf.pending.is_some(),
                shelf.error.is_some(),
                page.skipped > 0 || page.next.is_some(),
            ) {
                block = block.child(tr!("video.library.empty"));
            }
            for (index, row) in page.entries.iter().enumerate() {
                let mut label = row.name.clone();
                if let Some(year) = row.year {
                    label.push_str(&format!(" ({year})"));
                }
                if let (Some(s), Some(e)) = (row.season, row.index) {
                    label = format!("S{s:02}E{e:02} · {label}");
                }
                if row.played {
                    label.push_str(&format!(" · {}", tr!("video.library.watched")));
                } else if let Some(duration) = row.duration_ms
                    && row.position_ms > 0
                {
                    label.push_str(&format!(
                        " · {}",
                        remaining_label(row.position_ms, duration)
                    ));
                }
                let line = button(("jellyfin-item", index), label.clone(), 32 + index as isize)
                    .px(px(space::SM))
                    .py(px(space::XS))
                    .child(label);
                if let Some(children) = row.children() {
                    let mut next = nav.clone();
                    next.push((children, 0));
                    block = block.child(line.on_activate(cx.listener(move |view, _, _, cx| {
                        view.fetch_jellyfin_shelf(next.clone(), cx)
                    })));
                } else if row.playable {
                    let account = account.clone();
                    let item = row.id.clone();
                    let resume_ms = if row.played { 0 } else { row.position_ms };
                    block =
                        block.child(line.on_activate(cx.listener(move |view, _, window, cx| {
                            if view.jellyfin_profile().as_deref()
                                == Some(account.profile.id.as_str())
                            {
                                view.open_video_source(
                                    VideoSource::Jellyfin {
                                        account: account.clone(),
                                        item: item.clone(),
                                        resume_ms,
                                    },
                                    window,
                                    cx,
                                );
                            }
                        })));
                } else {
                    block = block.child(div().text_color(secondary()).child(format!(
                        "{} · {}",
                        row.name,
                        tr!("video.library.unavailable")
                    )));
                }
                if let Some(description) = row.overview.as_ref() {
                    block = block.child(
                        div()
                            .text_size(px(text::CAPTION))
                            .text_color(secondary())
                            .truncate()
                            .child(description.clone()),
                    );
                }
            }
            if page.skipped > 0 {
                block = block.child(tr!("video.remote.partial"));
            }
            if let Some(offset) = page.next {
                let mut next = nav;
                let collection = next.last().map(|(c, _)| c.clone()).unwrap_or_default();
                next.push((collection, offset));
                block = block.child(
                    button("jellyfin-next", tr!("video.remote.next"), 100)
                        .child(tr!("video.remote.next"))
                        .on_activate(cx.listener(move |view, _, _, cx| {
                            view.fetch_jellyfin_shelf(next.clone(), cx)
                        })),
                );
            }
        }
        Some(block)
    }
}
