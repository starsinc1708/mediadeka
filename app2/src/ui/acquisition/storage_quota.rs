use gpui::{Context, Div, Task, prelude::*};
use guise::{Chip, Size};

use crate::{
    acquisition::{StorageQuota, StorageQuotaError, load_storage_quota, save_storage_quota},
    runtime,
    ui::MainView,
};

use super::{
    presentation::{self, Tone},
    profile,
    view::action,
};

#[derive(Default)]
pub(super) struct StorageQuotaUi {
    current: Option<StorageQuota>,
    task: Option<Task<()>>,
    failure: Option<StorageQuotaError>,
}

impl MainView {
    pub(super) fn ensure_acquisition_storage_quota(&mut self, cx: &mut Context<Self>) {
        if self.acquisition.storage_quota.current.is_none() {
            self.update_acquisition_storage_quota(None, cx);
        }
    }

    fn update_acquisition_storage_quota(
        &mut self,
        choice: Option<StorageQuota>,
        cx: &mut Context<Self>,
    ) {
        let settings = &mut self.acquisition.storage_quota;
        if settings.task.is_some() || choice.is_some_and(|choice| settings.current == Some(choice))
        {
            return;
        }
        settings.failure = None;
        settings.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::database()
                .spawn(move || {
                    let profile = profile().map_err(StorageQuotaError::Journal)?;
                    if let Some(choice) = choice {
                        save_storage_quota(&profile, choice)?;
                        Ok(choice)
                    } else {
                        load_storage_quota(&profile).map_err(StorageQuotaError::Journal)
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let settings = &mut view.acquisition.storage_quota;
                settings.task = None;
                match result {
                    Ok(choice) => settings.current = Some(choice),
                    Err(error) => settings.failure = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn acquisition_storage_quota(&self, editable: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let settings = &pane.storage_quota;
        let changeable = editable && settings.task.is_none() && settings.current.is_some();
        let mut section = presentation::stack().child(presentation::intro(
            crate::tr!("acq.quota-title"),
            crate::tr!("acq.quota-hint"),
            cx,
        ));
        if let Some(current) = settings.current {
            section = section.child(
                presentation::actions().children(
                    StorageQuota::OPTIONS
                        .into_iter()
                        .enumerate()
                        .map(|(index, choice)| {
                            Chip::new(
                                format!("acq-quota-{}", choice.gib()),
                                crate::trf!("units.gib", value = choice.gib()),
                            )
                            .size(Size::Xs)
                            .checked(current == choice)
                            .tab_order(1_396 + index as isize)
                            .when(changeable, |chip| {
                                chip.on_change(cx.listener(move |view, _, _, cx| {
                                    view.update_acquisition_storage_quota(Some(choice), cx);
                                }))
                            })
                        }),
                ),
            );
        }
        section
            .when(settings.task.is_some(), |section| {
                section.child(presentation::note(crate::tr!("acq.quota-pending"), cx))
            })
            .when_some(settings.failure.as_ref(), |section, failure| {
                let message = match failure {
                    StorageQuotaError::BelowCurrentReservation => {
                        crate::tr!("acq.quota-below-current")
                    }
                    StorageQuotaError::Journal(_) => crate::tr!("acq.quota-error"),
                };
                section
                    .child(presentation::state(
                        "acq-quota-status",
                        message,
                        Tone::Error,
                        cx,
                    ))
                    .when(pane.technical_details, |section| {
                        if let StorageQuotaError::Journal(cause) = failure {
                            section.child(presentation::note(cause.clone(), cx))
                        } else {
                            section
                        }
                    })
                    .when(settings.current.is_none(), |section| {
                        section.child(
                            action(
                                self.glass_controls(cx),
                                "acq-quota-retry".into(),
                                crate::tr!("acq.retry"),
                                1_396,
                                editable,
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.ensure_acquisition_storage_quota(cx);
                            })),
                        )
                    })
            })
    }
}
