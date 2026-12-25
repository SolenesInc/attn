pub mod awaited;
mod session_monitor;
mod unconverted;

pub use session_monitor::Monitors;

use crate::daemon::{Features, Step};

pub fn register(f: &mut Features) {
    f.step(Step::ResolveDueMonitors, |d, _| async move {
        d.monitors.registry().resolve_due(d.clock.wall()).await;
        Ok(())
    });
    f.step(Step::RunSessionResolver, |d, _| async move {
        let monitors = d.monitors.registry().clone();
        d.life
            .go("runSessionResolver", async move { monitors.run().await });
        Ok(())
    });
    f.left_out(&unconverted::UNCONVERTED);
}
