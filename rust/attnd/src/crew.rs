mod awaited;
mod unconverted;

pub use awaited::{NAMESPACE, crew_handoff_time, validate_crew_letter_path};
use serde_json::{Map, json};

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    f.first_screen(|_, _| async { Ok(Map::from_iter([("crew".into(), json!([]))])) });
    f.left_out(&unconverted::UNCONVERTED);
}
