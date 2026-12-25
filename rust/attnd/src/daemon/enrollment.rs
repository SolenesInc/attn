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
    /// Go's installEnrollmentLocked. The caller holds `machines.outpost.recording` since it read or wrote the record.
    pub fn install_enrollment(&self, status: Status) {
        *self.enrollment.lock() = status;
    }

    /// Keys what this machine keeps of a home that had no id on the id it has now.
    pub async fn adopt_home_id(&self, status: &Status) -> Result<(), String> {
        let (from, to) = (&status.home_daemon_id, &status.home_id);
        let copies = self.store.mirror().adopt_copy_source(from, to).await;
        let copies = copies.map_err(|err| {
            format!("store the copies from home {from} under its home id {to}: {err}")
        })?;
        let notebook = self.adopt_notebook_sync_home(from, to).await;
        let notebook = notebook.map_err(|err| {
            format!("key the Notebook sync state of home {from} on its home id {to}: {err}")
        })?;
        if copies || notebook {
            self.logf(&format!(
                "enrollment: state stored under home {from} is now keyed on {to}"
            ));
        }
        Ok(())
    }

    pub fn enrollment_status(&self) -> Status {
        self.enrollment.lock().clone()
    }
}
