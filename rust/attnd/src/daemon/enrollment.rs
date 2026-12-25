use attn_network::enrollment::{self, Status};
use attn_rt::files::Fs;

use super::Daemon;

/// Whether this machine is a home or the outpost of one, made now when nothing says.
pub fn ensure(
    fs: &Fs,
    data_root: &str,
    daemon_id: &str,
    machine_id: &str,
) -> Result<Status, String> {
    enrollment::ensure(fs, data_root, daemon_id)
        .and_then(|_| enrollment::record_machine_id(fs, data_root, machine_id))
        .map_err(|err| format!("ensure enrollment record: {err}"))
}

impl Daemon {
    pub fn enrollment_status(&self) -> Status {
        self.enrollment.lock().clone()
    }
}
