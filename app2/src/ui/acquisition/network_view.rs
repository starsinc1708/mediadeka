use gpui::{Context, Div, prelude::*};

use crate::ui::MainView;

use super::presentation;

impl MainView {
    pub(super) fn acquisition_network_catalogs(
        &self,
        _interactive: bool,
        cx: &Context<Self>,
    ) -> Div {
        presentation::stack().child(presentation::intro(
            crate::tr!("acq.open-sources-title"),
            crate::tr!("acq.open-sources-scope"),
            cx,
        ))
    }
}
