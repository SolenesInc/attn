//! Tells the asker that the user let a question's default come due.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_asks::ask::questions;
use attn_foundation::command::HandlerError;
use attn_garden::inbox::{Item, NOTICE};
use attn_machine::jobs::{Failure, HandlerConfig, Job};
use attn_protocol::{AskDefault, AskQuestion};
use attn_rt::CancelCtx;
use attn_rt::golang::{parse_rfc3339, quote};
use attn_transcript::prompts::render_text;
use uuid::Uuid;

use crate::prelude::*;
use attnd_base::asks::reading::ShownAsk;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const DUE: &str = "ask_default_due";

const EVERY: Duration = Duration::from_mins(1);

// Go's own number, unmeasured there too.
const TIMEOUT: Duration = Duration::from_mins(2);

const SOURCE: &str = "ask-default";

const HINT: &str = "ask default";

const KEY: &str = "ask-default/";

pub fn register(f: &mut Features) {
    let config = HandlerConfig {
        timeout: TIMEOUT,
        ..HandlerConfig::default()
    };
    f.cron(
        DUE,
        Runs::AtHome,
        |_| Some(EVERY),
        config,
        Daemon::ask_defaults_due,
    );
}

fn defaulted(asked: &attn_protocol::Ask) -> Option<(&AskQuestion, &AskDefault)> {
    questions(&asked.parts).find_map(|question| Some((question, question.default.as_ref()?)))
}

pub fn default_due_at(asked: &attn_protocol::Ask) -> Option<SystemTime> {
    parse_rfc3339(&defaulted(asked)?.1.due_at)
}

fn default_notice(shown: &ShownAsk) -> Result<Item, HandlerError> {
    let asked = &shown.wire;
    let (question, default) = defaulted(asked).ok_or("its markdown no longer names a default")?;
    let text = render_text(
        "ask",
        "default-due",
        &[
            ("subject", &quote(&asked.subject)),
            ("ask_id", &asked.id),
            ("prompt", &question.prompt),
            ("choice", &default.choice),
        ],
    );
    let name = format!("{SOURCE}\0{}", asked.id);
    Ok(Item {
        id: Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes()).to_string(),
        to: shown.stored.to.clone(),
        kind: NOTICE.into(),
        source: SOURCE.into(),
        key: format!("{KEY}{}", asked.id),
        hint: HINT.into(),
        text,
        notice: None,
    })
}

#[methods]
impl Daemon {
    async fn ask_defaults_due(self: Arc<Self>, _: CancelCtx, _: Job) -> Result<String, Failure> {
        if !self.is_recovering() {
            self.fire_due_ask_defaults(self.clock.wall()).await;
        }
        Ok(String::new())
    }

    async fn fire_due_ask_defaults(&self, now: SystemTime) {
        let due = match self.store.asks_with_default_due(now).await {
            Ok(due) => due,
            Err(err) => return self.logf(&format!("asks: list due defaults: {err}")),
        };
        for stored in due {
            let id = stored.id.clone();
            let shown = self.read_ask(stored).await;
            let notice = match shown.and_then(|shown| default_notice(&shown)) {
                Ok(notice) => notice,
                Err(err) => {
                    self.logf(&format!("asks: {id}: {err}"));
                    continue;
                }
            };
            let to = notice.to.clone();
            match self.store.fire_ask_default(&id, notice, now).await {
                Ok(true) => self.kick_inbox(&to),
                Ok(false) => {}
                Err(err) => self.logf(&format!("asks: firing the default of {id}: {err}")),
            }
        }
    }
}
