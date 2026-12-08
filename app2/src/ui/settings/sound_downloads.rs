use gpui::{Context, Div, Task, div, prelude::*, px};
use guise::{Button, Chip, Size, Variant, theme};

#[cfg(feature = "capture")]
use crate::providers::ProviderId;
use crate::{
    providers::downloads,
    storage::{LocalChange, Store, StoreError},
    ui::{MainView, assets::provider_mark, components::heading, music::status},
};

#[derive(Default)]
pub(in crate::ui) struct SoundDownloadSettings {
    enabled: Option<Vec<bool>>,
    error: Option<String>,
    task: Option<Task<()>>,
    pub(in crate::ui) saving: bool,
    #[cfg(feature = "capture")]
    capture_origin: std::rc::Rc<std::cell::Cell<gpui::Pixels>>,
}

impl MainView {
    pub(in crate::ui) fn load_sound_download_settings(&mut self, cx: &mut Context<Self>) {
        if self.sound_download_settings.enabled.is_none() {
            self.update_sound_download_settings(None, cx);
        }
    }

    fn update_sound_download_settings(&mut self, changed: Option<usize>, cx: &mut Context<Self>) {
        let settings = &mut self.sound_download_settings;
        if settings.task.is_some() {
            return;
        }
        settings.error = None;
        let previous = settings.enabled.clone();
        settings.saving = changed.is_some() && previous.is_some();
        settings.task = Some(cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default()?;
                    let providers = downloads::providers().collect::<Vec<_>>();
                    if let Some((index, mut enabled)) = changed.zip(previous) {
                        enabled[index] = !enabled[index];
                        store.write_local_change(LocalChange::SoundDownload(
                            providers[index],
                            enabled[index],
                        ))?;
                        return Ok(enabled);
                    }
                    let mut enabled = vec![false; providers.len()];
                    for (index, provider) in providers.into_iter().enumerate() {
                        enabled[index] = store.sound_download_enabled(provider)?;
                    }
                    Ok::<_, StoreError>(enabled)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let settings = &mut view.sound_download_settings;
                settings.task = None;
                settings.saving = false;
                match result {
                    Ok(enabled) => settings.enabled = Some(enabled),
                    Err(error) => settings.error = Some(error.to_string()),
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn sound_download_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let settings = &self.sound_download_settings;
        let section = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading(crate::tr!("settings.downloads.title"), 18.))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme(cx).dimmed())
                    .child(crate::tr!("settings.downloads.description")),
            )
            .when_some(settings.enabled.as_ref(), |group, enabled| {
                group.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .when(!interactive || settings.task.is_some(), |row| {
                            row.opacity(0.6)
                        })
                        .children(
                            downloads::providers()
                                .zip(enabled.iter().copied())
                                .enumerate()
                                .map(|(index, (provider, checked))| {
                                    Chip::new(
                                        format!("settings-audio-download-{}", provider.as_str()),
                                        provider.display_name(),
                                    )
                                    .accessible_name(crate::trf!(
                                        "settings.downloads.provider",
                                        provider = provider.display_name()
                                    ))
                                    .left_section(provider_mark(provider, 14.))
                                    .size(Size::Sm)
                                    .tab_order(700 + index as isize)
                                    .checked(checked)
                                    .when(
                                        interactive,
                                        |chip| {
                                            chip.on_change(cx.listener(move |view, _, _, cx| {
                                                view.update_sound_download_settings(
                                                    Some(index),
                                                    cx,
                                                );
                                            }))
                                        },
                                    )
                                }),
                        ),
                )
            });
        #[cfg(feature = "capture")]
        let section = {
            let origin = settings.capture_origin.clone();
            let scroll = self.scroll.clone();
            section.on_children_prepainted(move |children, _, _| {
                if let Some(heading) = children.first() {
                    origin.set(heading.origin.y - scroll.offset().y);
                }
            })
        };
        section
            .when(
                settings.enabled.is_none() && settings.error.is_none(),
                |group| {
                    group.child(status(
                        "settings-sound-download-loading",
                        crate::tr!("settings.downloads.loading"),
                    ))
                },
            )
            .when_some(settings.error.as_ref(), |group, error| {
                group
                    .child(status("settings-sound-download-error", error.clone()))
                    .when(settings.enabled.is_none(), |group| {
                        group.child(
                            Button::new(
                                "settings-sound-download-retry",
                                crate::tr!("settings.downloads.retry"),
                            )
                            .variant(Variant::Default)
                            .tab_order(700)
                            .disabled(!interactive)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.load_sound_download_settings(cx);
                            })),
                        )
                    })
            })
    }
}

#[cfg(feature = "capture")]
impl MainView {
    pub fn sound_download_enabled_for_capture(&self, provider: ProviderId) -> Option<bool> {
        let settings = &self.sound_download_settings;
        if settings.task.is_some() {
            return None;
        }
        let index = downloads::providers().position(|id| id == provider)?;
        Some(settings.enabled.as_ref()?[index])
    }

    pub fn toggle_sound_download_for_capture(
        &mut self,
        provider: ProviderId,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = downloads::providers().position(|id| id == provider) {
            self.update_sound_download_settings(Some(index), cx);
        }
    }

    pub fn reveal_sound_downloads_for_capture(&self, cx: &mut Context<Self>) {
        let top = self.sound_download_settings.capture_origin.get();
        let offset = self.scroll.bounds().origin.y + px(10.) - top;
        self.scroll.set_offset(gpui::point(
            px(0.),
            offset.clamp(-self.scroll.max_offset().y, px(0.)),
        ));
        cx.notify();
    }
}
