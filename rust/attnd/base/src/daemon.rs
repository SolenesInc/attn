pub mod bus;
pub mod command_scope;
pub mod ephemeral_fact;
pub mod facts;
pub mod features;
pub mod freed_memory;
pub mod home_name;
pub mod home_role;
pub mod job_queue;
pub mod login_env;
pub mod machine_names;
pub mod machine_path;
pub mod profile_action;
pub mod projections;
pub mod recovery;
pub mod route;
pub mod settings_registry;
pub mod websocket;
pub mod ws_settings;

use serde::Serialize;
use serde_json::{Map, Value};

use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// The fields of a message, for a snapshot.
pub fn fields_of(message: &impl Serialize) -> Result<Map<String, Value>, String> {
    match serde_json::to_value(message) {
        Ok(Value::Object(fields)) => Ok(fields),
        Ok(_) => Err("the message is no object".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[methods]
impl Daemon {
    pub fn logf(&self, message: &str) {
        self.log.info(message);
    }
}
