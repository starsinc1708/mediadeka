use gpui::Window;

use super::controls::ControlKind;
use crate::ui::fluid_glass::{
    Geometry,
    tokens::{self, space},
};

const COMPACT_HEIGHT: f32 = 600.;
const COMPACT_WIDTH: f32 = 1100.;
const TRANSPORT_FRACTION: f32 = 0.40;
const TRANSPORT_MIN: f32 = 196.;
const TRANSPORT_TIGHT_MIN: f32 = 176.;
const COMFORTABLE_WORKSPACE: f32 = 780.;
const TIGHT_WORKSPACE: f32 = 640.;
const CONSTRAINED_WORKSPACE: f32 = 480.;
const VOLUME_TIGHT: f32 = 48.;
const VOLUME_CONSTRAINED: f32 = 38.;
const TOOL_CONSTRAINED: f32 = 24.;
const GLYPH_CONSTRAINED: f32 = 14.;
const TRANSPORT_MAX: f32 = 620.;
const METADATA_MAX: f32 = 360.;
const METADATA_LABEL_MIN: f32 = 96.;
pub(super) const COVER_CONTROL_EXTRA: f32 = 2.;
const VOLUME_COMPACT: f32 = 64.;
const VOLUME_STANDARD: f32 = 96.;

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub compact: bool,
    pub transport_width: f32,
    pub labeled_metadata: bool,
    pub tight: bool,
    constrained: bool,
}

impl Layout {
    pub(super) fn for_window(window: &Window, preferred: Option<f32>) -> Self {
        let viewport = window.viewport_size();
        let viewport_width = f32::from(viewport.width);
        let shell = Geometry::for_window(window).with_rail(viewport_width, preferred);
        Self::resolve(
            viewport_width,
            f32::from(viewport.height),
            shell.rail() + shell.inset() * 2.,
        )
    }

    fn resolve(width: f32, height: f32, shell_inset: f32) -> Self {
        let working_width = (width - shell_inset).max(0.);
        let compact = height < COMPACT_HEIGHT
            || width < COMPACT_WIDTH
            || working_width < COMFORTABLE_WORKSPACE;
        let tight = working_width < TIGHT_WORKSPACE;
        let constrained = working_width < CONSTRAINED_WORKSPACE;
        let minimum = if tight {
            TRANSPORT_TIGHT_MIN
        } else {
            TRANSPORT_MIN
        };
        Self {
            compact,
            tight,
            constrained,
            transport_width: (working_width * TRANSPORT_FRACTION).clamp(minimum, TRANSPORT_MAX),
            labeled_metadata: width >= tokens::LISTENING_TOOL_MIN_WIDTH && !tight,
        }
    }

    pub(super) fn inset(self) -> f32 {
        if self.constrained {
            space::XS
        } else if self.tight {
            space::SM
        } else if self.compact {
            space::LG
        } else {
            space::XL
        }
    }

    pub(super) fn gap(self) -> f32 {
        if self.tight {
            space::XS
        } else if self.compact {
            space::SM
        } else {
            space::XL
        }
    }

    pub(super) fn metadata_width(self) -> f32 {
        METADATA_MAX
    }

    pub(super) fn metadata_gap(self) -> f32 {
        if self.compact { space::SM } else { space::MD }
    }

    pub(super) fn fit_workspace(mut self, width: f32, geometry: Geometry) -> (Self, f32) {
        if geometry.rail() < tokens::RAIL_LABEL_WIDTH {
            return (self, geometry.rail());
        }
        let body = width - geometry.rail() - 2. * (geometry.inset() + self.inset() + self.gap());
        let metadata = geometry.player_cover()
            + COVER_CONTROL_EXTRA
            + self.metadata_gap()
            + METADATA_LABEL_MIN;
        let tool_count = if width >= tokens::LISTENING_TOOL_MIN_WIDTH {
            5.
        } else {
            4.
        };
        let tool_width = ControlKind::Tool.dimensions(self.compact).0;
        let tools = tool_count * (tool_width + self.tool_gap()) + self.volume_width() + space::XS;
        self.transport_width = self
            .transport_width
            .min((body - metadata - tools).max(TRANSPORT_MIN));
        let sides = body - self.transport_width;
        let upper_basis = (sides - 2. * metadata).max(0.);
        let lower_basis = (2. * tools - sides).clamp(0., upper_basis);
        (self, geometry.rail().clamp(lower_basis, upper_basis))
    }

    pub(super) fn volume_width(self) -> f32 {
        if self.constrained {
            VOLUME_CONSTRAINED
        } else if self.tight {
            VOLUME_TIGHT
        } else if self.compact {
            VOLUME_COMPACT
        } else {
            VOLUME_STANDARD
        }
    }
    pub(super) fn tool_dimensions(self, normal: (f32, f32)) -> (f32, f32) {
        if self.constrained {
            (TOOL_CONSTRAINED, GLYPH_CONSTRAINED)
        } else {
            normal
        }
    }

    pub(super) fn tool_gap(self) -> f32 {
        if self.constrained {
            space::XS * 0.5
        } else if self.compact {
            space::XS
        } else {
            space::SM
        }
    }
}
