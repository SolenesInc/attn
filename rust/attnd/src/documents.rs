mod awaited;
mod store_commands;
mod unconverted;

pub use awaited::expand_notebook_root;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    store_commands::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
