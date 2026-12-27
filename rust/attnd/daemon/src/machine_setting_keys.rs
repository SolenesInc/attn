//! Settings that belong to one machine keep its id in their key. The app and the agents say `local` for the machine they ask.

use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const MACHINE_SETTING_KEY_PREFIXES: [&str; 2] =
    ["code_review_setup_offer_", "new_session_destination_"];

const NEW_SESSION_YOLO_PREFIX: &str = "new_session_yolo_";

const LOCAL: &str = "local";

/// The key with the name of one machine in the place of the name of another.
fn renamed(key: &str, from: &str, to: &str) -> String {
    if key.strip_prefix(NEW_SESSION_YOLO_PREFIX) == Some(from) {
        return format!("{NEW_SESSION_YOLO_PREFIX}{to}");
    }
    let rest = MACHINE_SETTING_KEY_PREFIXES.iter().find_map(|prefix| {
        let rest = key.strip_prefix(prefix)?.strip_prefix(from)?;
        Some((prefix, rest.strip_prefix('_')?))
    });
    match rest {
        Some((prefix, rest)) => format!("{prefix}{to}_{rest}"),
        None => key.into(),
    }
}

#[methods]
impl Daemon {
    pub fn stored_setting_key(&self, key: &str) -> String {
        renamed(key, LOCAL, &self.settings_machine_id())
    }

    pub fn wire_setting_key(&self, key: &str) -> String {
        renamed(key, &self.settings_machine_id(), LOCAL)
    }

    fn settings_machine_id(&self) -> String {
        let status = self.enrollment_status();
        if status.is_outpost() && !status.home_machine_id.is_empty() {
            return status.home_machine_id;
        }
        self.store.machine_id().into()
    }
}
