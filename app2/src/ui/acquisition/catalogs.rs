use std::sync::Arc;

use gpui::{Context, PathPromptOptions};

use crate::{
    acquisition::{self, RegisteredLocator},
    runtime,
    ui::MainView,
};

use super::{PAGE, Tone, approved_pin, profile};

impl MainView {
    pub(super) fn refresh_acquisition_catalogs(&mut self, cx: &mut Context<Self>) {
        if self.acquisition.catalogs_task.is_some() {
            return;
        }
        self.acquisition.catalogs_task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(|| acquisition::list_catalogs(&profile()?))
                .await;
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                pane.catalogs_task = None;
                match result {
                    Ok(catalogs) => {
                        pane.catalog_page = pane
                            .catalog_page
                            .min(catalogs.len().saturating_sub(1) / PAGE);
                        pane.catalogs = catalogs;
                        pane.catalogs_loaded = true;
                    }
                    Err(error) => {
                        pane.notice = Some((error, Tone::Error));
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn use_acquisition_catalog(
        &mut self,
        pin: String,
        revoke: bool,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.acquisition;
        if pane.task.is_some() || (revoke && pane.revoke_pending.as_deref() != Some(pin.as_str())) {
            return;
        }
        pane.revoke_pending = None;
        pane.notice = None;
        let epoch = pane.search_epoch;
        pane.task = Some(cx.spawn(async move |view, cx| {
            let requested_pin = pin.clone();
            let result = runtime::disk()
                .spawn(move || {
                    let profile = profile()?;
                    if revoke {
                        acquisition::revoke_catalog(&profile, &requested_pin).map(|()| None)
                    } else {
                        acquisition::load_catalog(&profile, &requested_pin).map(Some)
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let visible = view.music_page() == crate::ui::workspace::Page::Settings;
                let pane = &mut view.acquisition;
                pane.task = None;
                if visible && pane.search_epoch == epoch {
                    match result {
                        Ok(Some(preview)) => {
                            pane.preview = Some(Arc::new(preview));
                            pane.preview_pin = Some(pin);
                            pane.reset_selection(0);
                            pane.selection_jump = true;
                            pane.pin.update(cx, |input, cx| input.set_text("", cx));
                        }
                        Ok(None) => {
                            pane.search_memo = None;
                            if pane.preview_pin.as_deref() == Some(pin.as_str()) {
                                pane.clear_preview();
                            }
                            pane.notice =
                                Some((crate::tr!("acq.catalog-revoked").into(), Tone::Good));
                            view.refresh_acquisition_catalogs(cx);
                        }
                        Err(error) => pane.notice = Some((error, Tone::Error)),
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn store_acquisition_catalog(&mut self, cx: &mut Context<Self>) {
        let pane = &mut self.acquisition;
        if pane.task.is_some() || pane.preview_pin.is_some() {
            return;
        }
        let Some(preview) = pane.preview.clone() else {
            return;
        };
        let Some(pin) = approved_pin(&preview.catalog_digest, None, &pane.pin.read(cx).text())
        else {
            pane.notice = Some((crate::tr!("acq.bad-pin").into(), Tone::ValidationError));
            pane.selection_jump = true;
            cx.notify();
            return;
        };
        pane.notice = None;
        let epoch = pane.search_epoch;
        pane.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    let profile = profile()?;
                    let catalog = acquisition::install_catalog(&profile, &preview, &pin)?;
                    acquisition::load_catalog(&profile, &catalog.pin).map(|saved| (catalog, saved))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let visible = view.music_page() == crate::ui::workspace::Page::Settings;
                let pane = &mut view.acquisition;
                pane.task = None;
                if visible && pane.search_epoch == epoch {
                    match result {
                        Ok((catalog, saved)) => {
                            pane.search_memo = None;
                            pane.preview = Some(Arc::new(saved));
                            pane.preview_pin = Some(catalog.pin);
                            pane.reset_selection(0);
                            pane.selection_jump = true;
                            pane.pin.update(cx, |input, cx| input.set_text("", cx));
                            pane.notice =
                                Some((crate::tr!("acq.catalog-saved").into(), Tone::Good));
                            view.refresh_acquisition_catalogs(cx);
                        }
                        Err(error) => pane.notice = Some((error, Tone::Error)),
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn intake_registered_source(&mut self, torrent_file: bool, cx: &mut Context<Self>) {
        if self.acquisition.task.is_some() {
            return;
        }
        let magnet = self.acquisition.locator.read(cx).text().trim().to_owned();
        if !torrent_file && !magnet.to_ascii_lowercase().starts_with("magnet:") {
            if let Some(request) = super::OriginalRequest::new(super::ObjectKind::Track, &magnet)
                && request.exact_metadata
            {
                self.show_registered_originals(request, cx);
                return;
            }
            self.acquisition.clear_preview();
            self.acquisition.notice = Some((crate::tr!("acq.magnet-empty").into(), Tone::Error));
            cx.notify();
            return;
        }
        let prompt = torrent_file.then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(crate::tr!("acq.choose-torrent").into()),
            })
        });
        self.acquisition.notice = None;
        let epoch = self.acquisition.search_epoch;
        self.acquisition.task = Some(cx.spawn(async move |view, cx| {
            let result = async {
                let file = match prompt {
                    Some(prompt) => match prompt.await {
                        Ok(Ok(Some(paths))) if paths.len() == 1 => paths.into_iter().next(),
                        Ok(Ok(_)) => return Ok(None),
                        _ => return Err(crate::tr!("settings.backup.dialog-failed").to_owned()),
                    },
                    None => None,
                };
                runtime::disk()
                    .spawn(move || {
                        let profile = profile()?;
                        let locator = match file.as_deref() {
                            Some(path) => RegisteredLocator::TorrentFile(path),
                            None => RegisteredLocator::Magnet(&magnet),
                        };
                        let preview = acquisition::preview_registered_source(&profile, locator)?
                            .ok_or_else(|| crate::tr!("acq.unregistered-source").to_owned())?;
                        Ok(Some(preview))
                    })
                    .await
            }
            .await;
            let _ = view.update(cx, |view, cx| {
                let visible = view.music_page() == crate::ui::workspace::Page::Settings;
                let pane = &mut view.acquisition;
                pane.task = None;
                if visible && pane.search_epoch == epoch {
                    match result {
                        Ok(Some(preview)) => {
                            pane.preview_pin = Some(preview.catalog_digest.clone());
                            pane.preview = Some(Arc::new(preview));
                            pane.reset_selection(0);
                            pane.selection_jump = true;
                            pane.locator.update(cx, |input, cx| input.set_text("", cx));
                        }
                        Ok(None) => {}
                        Err(error) => {
                            pane.clear_preview();
                            pane.pin.update(cx, |input, cx| input.set_text("", cx));
                            pane.notice = Some((error, Tone::Error));
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn choose_acquisition(&mut self, cx: &mut Context<Self>) {
        if self.acquisition.task.is_some() {
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::tr!("acq.choose").into()),
        });
        self.acquisition.notice = None;
        let epoch = self.acquisition.search_epoch;
        self.acquisition.task = Some(cx.spawn(async move |view, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(paths))) if paths.len() == 1 => {
                    let path = paths.into_iter().next().unwrap();
                    runtime::disk()
                        .spawn(move || acquisition::preview(&path))
                        .await
                        .map(Some)
                }
                Ok(Ok(_)) => Ok(None),
                _ => Err(crate::tr!("settings.backup.dialog-failed").to_owned()),
            };
            let _ = view.update(cx, |view, cx| {
                let visible = view.music_page() == crate::ui::workspace::Page::Settings;
                let pane = &mut view.acquisition;
                pane.task = None;
                if visible && pane.search_epoch == epoch {
                    match result {
                        Ok(None) => {}
                        Ok(Some(preview)) => {
                            pane.preview = Some(Arc::new(preview));
                            pane.preview_pin = None;
                            pane.reset_selection(0);
                            pane.selection_jump = true;
                            pane.pin.update(cx, |input, cx| input.set_text("", cx));
                        }
                        Err(error) => {
                            pane.clear_preview();
                            pane.notice = Some((error, Tone::Error));
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
