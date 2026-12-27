pub mod analytics;
pub mod analytics_ship;
pub mod brout;
pub mod home_move;
pub mod home_paths;
pub mod move_check_terminals;
pub mod update_outposts;
pub mod update_run;
pub mod update_status;

use parking_lot::Mutex;

/// What the daemon keeps for this feature.
#[derive(Default)]
pub struct Home {
    pub brout: brout::Brout,
    pub analytics: analytics::Analytics,
    pub updates: update_run::Updates,
    pub paths_push: Mutex<home_paths::Push>,
    pub moves: home_move::HomeMoves,
    pub move_check_terminals: move_check_terminals::MoveCheckTerminals,
}
