mod awaited;
mod unconverted;

pub use awaited::{GARDEN_SEEDS_CHANGED, NAMESPACE, SeedBodyEdit, seed_file_name};
use serde_json::{Map, json};

use crate::daemon::Features;

const GARDEN_SEED_BELLS: &str = "garden-seed-bells";

pub fn register(f: &mut Features) {
    f.snapshot_also_without_profile(GARDEN_SEEDS_CHANGED, |_, profile| async move {
        Ok(Map::from_iter([
            ("closed_counts".into(), awaited::closed_counts()),
            ("order".into(), json!(null)),
            ("profile_id".into(), json!(profile)),
            ("seeds".into(), json!([])),
            ("total".into(), json!(0)),
        ]))
    });
    f.first_screen(|_, _| async {
        Ok(Map::from_iter([
            ("garden_closed_counts".into(), awaited::closed_counts()),
            ("seeds_total".into(), json!(0)),
        ]))
    });
    // The consumer keeps its place in the log and refuses what it is handed, so nothing passes it by and the bus status
    // shows it as stalled.
    f.consumer(
        GARDEN_SEED_BELLS,
        ["garden.seed.*"],
        |_, _, gap| async move {
            gap.map_or(Ok(()), |gap| {
                Err(format!(
                    "garden seed event history is incomplete: consumer cursor={}, earliest={}, head={}, missed={}",
                    gap.cursor, gap.earliest, gap.head, gap.missed
                ))
            })
        },
        |_, _, _| async { Err("the garden is not converted, so this daemon rings no seed bells".into()) },
    );
    f.left_out(&unconverted::UNCONVERTED);
}
