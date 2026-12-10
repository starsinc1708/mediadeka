use gpui::{Context, Div, div, prelude::*, px};
use guise::{Button, Size, Variant};

use crate::{
    music::ObjectKind,
    ui::{
        MainView,
        components::content_state::{
            ContentActivity, ContentAvailability, ContentPresentation, NoticeTone,
        },
        fluid_glass::tokens::space,
    },
};

use super::{Detail, quiet_action};

pub(super) fn uses_shared_presentation(kind: ObjectKind) -> bool {
    matches!(kind, ObjectKind::Album | ObjectKind::Artist)
}

impl Detail {
    pub(super) fn content_presentation(&self, pending: bool) -> ContentPresentation {
        let has_content = !self.hidden && self.data.is_some();
        let notice = self.error.as_ref().map(|error| {
            if has_content || error.needs_sign_in {
                NoticeTone::Warning
            } else {
                NoticeTone::Error
            }
        });
        ContentPresentation::resolve(
            ContentAvailability::from(has_content),
            ContentActivity::new(pending && notice.is_none(), notice),
        )
    }
}

impl MainView {
    pub(super) fn artist_release_status(&self, detail: &Detail, cx: &Context<Self>) -> Option<Div> {
        let state = detail.content_presentation(self.music_request_pending());
        let Some(error) = &detail.error else {
            return (state == ContentPresentation::ColdLoading)
                .then(|| {
                    state.render_status(
                        "music-object-loading",
                        crate::tr!("catalog.loading-page"),
                        None,
                        cx,
                    )
                })
                .flatten()
                .map(|loading| div().child(loading));
        };
        let message = state.render_status("music-object-error", error.message.clone(), None, cx)?;
        let target = &detail.target;
        let action = if error.needs_sign_in {
            self.provider_recovery_action("music-object-connect", target.object.provider, 39, cx)
                .variant(Variant::Light)
        } else {
            let target = target.clone();
            quiet_action(Button::new(
                "music-object-retry",
                crate::tr!("action.retry"),
            ))
            .tab_order(39)
            .on_click(cx.listener(move |view, _, _, cx| {
                crate::music::clear_page_failure(&target.object);
                view.load_music_object(target.clone(), cx);
            }))
        }
        .size(Size::Xs);
        Some(if matches!(state, ContentPresentation::Retained(_)) {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::SM))
                .child(message)
                .child(action)
        } else {
            div().child(message.child(action))
        })
    }
}
