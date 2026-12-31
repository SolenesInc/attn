//! How a machine does, as it goes over the wire.

use std::sync::Arc;

use attn_foundation::setting::PROJECTS_DIRECTORY;
use attn_git::git::expand_path;
use attn_machine::machinevitals::Vitals;
use attn_protocol::{
    MachineCapacity, MachineDisk, MachinePressure, MachineVitals, MachineVitalsMessage,
};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.machine(true, Daemon::vitals_here);
}

#[methods]
impl Daemon {
    async fn vitals_here(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: MachineVitalsMessage,
    ) -> Result<MachineVitals, PartError> {
        let folders = [
            expand_path(&self.setting(&PROJECTS_DIRECTORY)),
            self.data_root.to_string_lossy().into_owned(),
        ];
        let at_once = m.at_once.unwrap_or_default();
        let vitals = self.machines.vitals.read(&ctx, &folders, at_once).await?;
        Ok(on_wire(vitals))
    }
}

pub fn on_wire(v: Vitals) -> MachineVitals {
    let disk = |disk: attn_machine::machinevitals::Disk| MachineDisk {
        free: disk.free as i64,
        path: disk.path,
        total: disk.total as i64,
    };
    MachineVitals {
        capacity: MachineCapacity {
            arch: v.capacity.arch,
            cores: v.capacity.cores,
            memory: v.capacity.memory as i64,
            os: v.capacity.os,
        },
        cpu_busy_cores: v.busy_cores,
        cpu_window_ms: v.window.as_millis() as i64,
        disks: v.disks.into_iter().map(disk).collect(),
        load1: v.load1,
        memory_available: v.memory_available as i64,
        pressure: MachinePressure {
            cpu: v.pressure.cpu,
            io: v.pressure.io,
            memory: v.pressure.memory,
            memory_level: v
                .pressure
                .memory_level
                .map(|level| attn_protocol::MachineMemoryLevel::from_wire(level.as_str())),
        },
    }
}
