use std::collections::BTreeMap;
use std::sync::Arc;

use attn_protocol::*;
use attn_rt::golang::quote;
use serde_json::Value;

use crate::prelude::*;
use attnd_base::phones::home_gateway_card_commands::{Said, TWO_TO_63};
use attnd_state::daemon::Daemon;

pub struct CardCall {
    pub d: Arc<Daemon>,
    pub profile: String,
    pub name: String,
    pub request: String,
    pub args: BTreeMap<String, Value>,
}

impl CardCall {
    pub fn text(&self, name: &str) -> &str {
        self.args
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub fn whole(&self, name: &str) -> Option<i64> {
        let number = self.args.get(name)?.as_f64()?;
        let whole = number.trunc() == number && (-TWO_TO_63..TWO_TO_63).contains(&number);
        whole.then_some(number as i64)
    }

    pub fn call(&self) -> String {
        format!("attn.run({})", quote(&self.name))
    }

    pub fn needs(&self, name: &str, what: &str) -> Said<String> {
        match self.text(name) {
            "" => Err(format!("{} needs {name}, {what}", self.call()).into()),
            value => Ok(value.into()),
        }
    }

    pub async fn agent(&self) -> Said<Session> {
        let id = self.needs("id", "the agent's id")?;
        let store = self.d.store.for_profile(&self.profile);
        let Some(stored) = store.session(&id).await else {
            return Err(format!("no agent {id} in this profile").into());
        };
        let session = self.d.session_for_broadcast(stored).await;
        let recovers = self.name == "session.close"
            && session.state == attn_protocol::SessionState::Recoverable;
        let host = session.host.as_deref().unwrap_or_default();
        if !host.is_empty() && !recovers && self.d.outpost_conn(host).await.is_err() {
            let name = self.d.harness_names().display_name(&session);
            return Err(format!("{name} is on a machine attn cannot reach").into());
        }
        Ok(session)
    }
}
