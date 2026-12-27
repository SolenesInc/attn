use tokio::sync::MutexGuard;

/// Held while the garden's roles change or a bell looks them up. The bells of every event up to the seq are rung.
pub type GardenRoles<'a> = MutexGuard<'a, i64>;
