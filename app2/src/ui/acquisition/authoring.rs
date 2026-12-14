use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{
    AppContext as _, ClipboardItem, Context, Div, PathPromptOptions, SharedString, prelude::*,
};
use guise::{Chip, Size, TextInput};

use crate::{
    acquisition::{ExportedCatalog, export_owned_catalog},
    runtime,
    ui::MainView,
};

use super::{Tone, presentation, view::action};

pub(super) struct AuthoringUi {
    holder: gpui::Entity<TextInput>,
    peer: gpui::Entity<TextInput>,
    expanded: bool,
    confirmed: bool,
    torrent: Option<PathBuf>,
    originals: Option<PathBuf>,
    exported: Option<ExportedCatalog>,
    stop: Option<Arc<AtomicBool>>,
}

impl AuthoringUi {
    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        let input = |cx: &mut Context<MainView>, id, label, order, max| {
            cx.new(|cx| {
                TextInput::new(cx)
                    .id(id)
                    .label(label)
                    .accessible_name(label)
                    .tab_order(order)
                    .size(Size::Sm)
                    .max_length(max)
            })
        };
        Self {
            holder: input(
                cx,
                "acq-owned-holder",
                crate::tr!("acq.owned-holder"),
                1302,
                256,
            ),
            peer: input(cx, "acq-owned-peer", crate::tr!("acq.owned-peer"), 1303, 64),
            expanded: false,
            confirmed: false,
            torrent: None,
            originals: None,
            exported: None,
            stop: None,
        }
    }

    pub(super) fn clear(&mut self, cx: &mut Context<MainView>) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Release);
        }
        self.expanded = false;
        self.confirmed = false;
        self.torrent = None;
        self.originals = None;
        self.exported = None;
        self.holder.update(cx, |field, cx| field.set_text("", cx));
        self.peer.update(cx, |field, cx| field.set_text("", cx));
    }
}

impl MainView {
    fn select_owned_input(&mut self, originals: bool, cx: &mut Context<Self>) {
        if self.acquisition.task.is_some() {
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: !originals,
            directories: originals,
            multiple: false,
            prompt: Some(
                if originals {
                    crate::tr!("acq.owned-select-originals")
                } else {
                    crate::tr!("acq.choose-torrent")
                }
                .into(),
            ),
        });
        let epoch = self.acquisition.search_epoch;
        self.acquisition.task = Some(cx.spawn(async move |view, cx| {
            let result = prompt.await;
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                pane.task = None;
                if pane.search_epoch != epoch {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) if paths.len() == 1 => {
                        let source = &mut pane.authoring;
                        if originals {
                            source.originals = paths.into_iter().next();
                        } else {
                            source.torrent = paths.into_iter().next();
                        }
                        source.confirmed = false;
                        source.exported = None;
                        pane.notice = None;
                    }
                    Ok(Ok(_)) => {}
                    _ => {
                        pane.notice = Some((
                            crate::tr!("settings.backup.dialog-failed").to_owned(),
                            Tone::Error,
                        ))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn export_owned_source(&mut self, cx: &mut Context<Self>) {
        let pane = &mut self.acquisition;
        let source = &mut pane.authoring;
        let (Some(torrent), Some(originals)) = (source.torrent.clone(), source.originals.clone())
        else {
            return;
        };
        let holder = source.holder.read(cx).text().trim().to_owned();
        if pane.task.is_some() || !source.confirmed {
            return;
        }
        if holder.is_empty() {
            pane.notice = Some((crate::tr!("acq.owned-holder-required").into(), Tone::Error));
            cx.notify();
            return;
        }
        let Ok(peer) = source.peer.read(cx).text().trim().parse::<SocketAddr>() else {
            pane.notice = Some((crate::tr!("acq.owned-invalid-peer").into(), Tone::Error));
            cx.notify();
            return;
        };
        if !matches!(peer, SocketAddr::V4(address) if address.ip().is_loopback() && address.port() != 0)
        {
            pane.notice = Some((crate::tr!("acq.owned-invalid-peer").into(), Tone::Error));
            cx.notify();
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::tr!("acq.owned-destination").into()),
        });
        let stop = Arc::new(AtomicBool::new(false));
        source.stop = Some(Arc::clone(&stop));
        source.exported = None;
        pane.notice = None;
        let epoch = pane.search_epoch;
        pane.task = Some(cx.spawn(async move |view, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(paths))) if paths.len() == 1 => {
                    let destination = paths.into_iter().next();
                    runtime::disk()
                        .spawn(move || {
                            destination
                                .map(|destination| {
                                    export_owned_catalog(
                                        &torrent,
                                        &originals,
                                        &destination,
                                        peer,
                                        &holder,
                                        true,
                                        &stop,
                                    )
                                })
                                .transpose()
                        })
                        .await
                }
                Ok(Ok(_)) => Ok(None),
                _ => Err(crate::tr!("settings.backup.dialog-failed").to_owned()),
            };
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                pane.task = None;
                pane.authoring.stop = None;
                if pane.search_epoch == epoch {
                    match result {
                        Ok(exported) => pane.authoring.exported = exported,
                        Err(error) => pane.notice = Some((error, Tone::Error)),
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn acquisition_catalog_export(&self, editable: bool, cx: &Context<Self>) -> Div {
        let ui = &self.acquisition.authoring;
        let glass = self.glass_controls(cx);
        presentation::stack()
            .child(
                Chip::new("acq-owned-source", crate::tr!("acq.owned-source"))
                    .tab_order(1300)
                    .size(Size::Sm)
                    .checked(ui.expanded)
                    .when(editable, |chip| {
                        chip.on_change(cx.listener(|view, _, _, cx| {
                            let ui = &mut view.acquisition.authoring;
                            ui.expanded = !ui.expanded;
                            cx.notify();
                        }))
                    }),
            )
            .when(ui.expanded, |section| {
                section
                    .child(presentation::note(crate::tr!("acq.owned-hint"), cx))
                    .child(ui.holder.clone())
                    .child(ui.peer.clone())
                    .child(
                        presentation::actions()
                            .child(
                                action(
                                    glass,
                                    "acq-owned-torrent".into(),
                                    crate::tr!("acq.choose-torrent"),
                                    1304,
                                    editable,
                                )
                                .on_click(
                                    cx.listener(|view, _, _, cx| {
                                        view.select_owned_input(false, cx)
                                    }),
                                ),
                            )
                            .child(
                                action(
                                    glass,
                                    "acq-owned-originals".into(),
                                    crate::tr!("acq.owned-select-originals"),
                                    1305,
                                    editable,
                                )
                                .on_click(
                                    cx.listener(|view, _, _, cx| view.select_owned_input(true, cx)),
                                ),
                            ),
                    )
                    .children(
                        [ui.torrent.as_ref(), ui.originals.as_ref()]
                            .into_iter()
                            .flatten()
                            .map(|path| {
                                presentation::note(
                                    SharedString::from(path.to_string_lossy().into_owned()),
                                    cx,
                                )
                            }),
                    )
                    .child(
                        Chip::new("acq-owned-confirm", crate::tr!("acq.owned-confirm"))
                            .tab_order(1306)
                            .size(Size::Sm)
                            .checked(ui.confirmed)
                            .when(editable, |chip| {
                                chip.on_change(cx.listener(|view, _, _, cx| {
                                    let ui = &mut view.acquisition.authoring;
                                    ui.confirmed = !ui.confirmed;
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(
                        action(
                            glass,
                            "acq-owned-export".into(),
                            crate::tr!("acq.owned-export"),
                            1307,
                            editable
                                && ui.confirmed
                                && ui.originals.is_some()
                                && ui.torrent.is_some(),
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.export_owned_source(cx))),
                    )
                    .when(ui.stop.is_some(), |section| {
                        section.child(presentation::note(crate::tr!("acq.owned-verifying"), cx))
                    })
                    .when_some(ui.exported.as_ref(), |section, exported| {
                        let pin = exported.pin.clone();
                        section
                            .child(presentation::note(
                                crate::trf!(
                                    "acq.owned-exported",
                                    path = exported.directory.display()
                                ),
                                cx,
                            ))
                            .child(presentation::note(
                                crate::trf!("acq.digest", hash = &exported.pin),
                                cx,
                            ))
                            .child(
                                action(
                                    glass,
                                    "acq-owned-copy-pin".into(),
                                    crate::tr!("acq.owned-copy-pin"),
                                    1308,
                                    editable,
                                )
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(pin.clone()))
                                }),
                            )
                    })
            })
    }
}
