mod awaited;
mod unconverted;

use crate::daemon::Features;
pub use awaited::{ModuleCall, module_tile_of, parse_module_screen, parse_surface_tile_params};

pub fn register(f: &mut Features) {
    f.left_out(&unconverted::UNCONVERTED);
}
