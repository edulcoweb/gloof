//! Native capture and materials shared between the Windows shell hosts.

pub mod capture;
pub mod capture_exclusion;
pub mod composition_path;
pub mod glass_log;
mod glass_pass;
pub use glass_pass::{SharedContent, SharedStats, working as glass_pass_working};
pub mod material_geometry;
pub mod material_surface;
pub mod offscreen_glass;
pub mod system_material;
#[cfg(test)]
mod thumbnail_capture_spike;
/// The clock of the wind of Windy, which lives with the styles so that Settings plays it too.
pub use loof_style::wind;

mod composition {
    pub(crate) use crate::material_geometry::GlassGeometry;
}
