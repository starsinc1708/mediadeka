use gpui::{Context, Div, Task, prelude::*};
use guise::{Chip, Size};

use crate::{
    acquisition::preferences::{
        QualityPreference, load_quality_preference, save_quality_preference,
    },
    runtime,
    ui::MainView,
};

use super::{
    presentation::{self, Tone},
    profile,
    view::action,
};

#[derive(Default)]
pub(super) struct QualityPreferenceUi {
    current: Option<QualityPreference>,
    task: Option<Task<()>>,
    failed: bool,
}

impl QualityPreferenceUi {
    pub(super) fn quality(&self) -> QualityPreference {
        self.current.unwrap_or_default()
    }
}

impl MainView {
    pub(super) fn ensure_acquisition_quality_preference(&mut self, cx: &mut Context<Self>) {
        if self.acquisition.quality_preference.current.is_none() {
            self.update_acquisition_quality_preference(None, cx);
        }
    }

    fn update_acquisition_quality_preference(
        &mut self,
        value: Option<QualityPreference>,
        cx: &mut Context<Self>,
    ) {
        let settings = &mut self.acquisition.quality_preference;
        if settings.task.is_some() || value.is_some_and(|value| settings.current == Some(value)) {
            return;
        }
        settings.failed = false;
        settings.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    let root = profile()?;
                    if let Some(value) = value {
                        save_quality_preference(&root, value)?;
                        Ok(value)
                    } else {
                        load_quality_preference(&root)
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let settings = &mut view.acquisition.quality_preference;
                settings.task = None;
                match result {
                    Ok(value) => settings.current = Some(value),
                    Err(_) => settings.failed = true,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn acquisition_quality_preferences(
        &self,
        editable: bool,
        cx: &Context<Self>,
    ) -> Div {
        let settings = &self.acquisition.quality_preference;
        let choices = [
            (QualityPreference::Ask, crate::tr!("acq.quality-choice-ask")),
            (
                QualityPreference::Maximum,
                crate::tr!("acq.quality-choice-maximum"),
            ),
            (
                QualityPreference::Lossless,
                crate::tr!("acq.quality-choice-lossless"),
            ),
            (
                QualityPreference::SpaceSaver,
                crate::tr!("acq.quality-choice-space"),
            ),
        ];
        let changeable = editable && settings.task.is_none() && settings.current.is_some();
        presentation::stack()
            .child(presentation::intro(
                crate::tr!("acq.quality-choice-title"),
                crate::tr!("acq.quality-choice-hint"),
                cx,
            ))
            .child(
                presentation::actions().children(choices.into_iter().enumerate().map(
                    |(index, (quality, label))| {
                        Chip::new(format!("acq-quality-preference-{index}"), label)
                            .size(Size::Xs)
                            .checked(settings.quality() == quality)
                            .tab_order(1_390 + index as isize)
                            .when(changeable, |chip| {
                                chip.on_change(cx.listener(move |view, _, _, cx| {
                                    view.update_acquisition_quality_preference(Some(quality), cx);
                                }))
                            })
                    },
                )),
            )
            .when(settings.failed, |section| {
                section
                    .child(presentation::state(
                        "acq-quality-preference-error",
                        crate::tr!("acq.quality-choice-error"),
                        Tone::Error,
                        cx,
                    ))
                    .when(settings.current.is_none(), |section| {
                        section.child(
                            action(
                                self.glass_controls(cx),
                                "acq-quality-preference-retry".into(),
                                crate::tr!("settings.storage.refresh"),
                                1_394,
                                editable,
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.ensure_acquisition_quality_preference(cx)
                            })),
                        )
                    })
            })
    }
}
