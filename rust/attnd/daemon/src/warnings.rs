//! What the app is told to warn of as it connects.

use attn_protocol::DaemonWarning;
use serde_json::{Map, json};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.first_screen(|d, _| async move {
        let warnings = d.warnings();
        Ok(match warnings.is_empty() {
            true => Map::new(),
            false => Map::from_iter([("warnings".into(), json!(warnings))]),
        })
    });
}

#[methods]
impl Daemon {
    pub fn warnings(&self) -> Vec<DaemonWarning> {
        self.warnings.lock().clone()
    }

    pub fn clear_warnings(&self) {
        self.warnings.lock().clear();
    }

    pub fn add_warning(&self, code: &str, message: &str) {
        let warning = DaemonWarning {
            code: code.into(),
            message: message.into(),
        };
        let mut warnings = self.warnings.lock();
        let same = |known: &DaemonWarning| known.code == code && known.message == message;
        if !warnings.iter().any(same) {
            warnings.push(warning);
        }
    }
}
