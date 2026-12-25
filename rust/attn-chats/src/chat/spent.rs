use std::collections::HashMap;

use attn_foundation::config;
use attn_harness::chatlog::{Call, Data, Entry, NEWEST, ToolKind};
use attn_harness::harness::ToolUse;
use attn_network::tooldetect;
use attn_transcript::sessioncost::{Observation, PURPOSE_AGENT, Usage};

use super::Chat;

/// The one source of a chat's cost, whichever harness runs it, so a report of any of them replaces the last.
const USAGE_SOURCE: &str = "chat";

pub(super) fn spent_by(entries: &[Entry]) -> Vec<Observation> {
    let mut spent = Vec::new();
    let mut models: HashMap<&str, &str> = HashMap::new();
    let mut paid_by: HashMap<&str, f64> = HashMap::new();
    for entry in entries {
        let Data::End(end) = &*entry.data else {
            continue;
        };
        let harness = &end.harness[..];
        if !end.model.is_empty() {
            models.insert(harness, &end.model);
        }
        let model = models.get(harness).copied().unwrap_or_default();
        let paid = paid_by.get(harness).copied().unwrap_or_default();
        let mut usage = Usage::default();
        if let Some(used) = &end.usage {
            usage.input_tokens = used.input;
            usage.output_tokens = used.output;
            usage.cache_read_input_tokens = used.cached_read;
            match end.cost {
                None => usage.cache_write_5m_input_tokens = used.cached_write,
                Some(_) => usage.unclassified_cache_write_tokens = used.cached_write,
            }
        }
        let mut counted = paid;
        if let Some(cost) = end.cost.as_ref().filter(|cost| cost.currency == "USD") {
            counted = cost.amount;
            usage.reported_cost_usd = match cost.amount < paid {
                true => cost.amount,
                false => cost.amount - paid,
            };
        }
        if model.is_empty() || !usage.has_usage() {
            continue;
        }
        paid_by.insert(harness, counted);
        spent.push(Observation {
            observation_id: entry.id.clone(),
            model: model.into(),
            purpose: PURPOSE_AGENT.into(),
            usage,
            ..Observation::default()
        });
    }
    spent
}

impl Chat {
    pub async fn report_usage(&self) {
        let marks = match self.log.marks(NEWEST).await {
            Ok(marks) => marks,
            Err(err) => return self.logf(&format!("read what its runs spent: {err}")),
        };
        let spent = spent_by(&marks.entries);
        if !spent.is_empty() {
            let events = self.host().events();
            events.usage(&self.id, USAGE_SOURCE, true, spent).await;
        }
    }

    pub async fn report_tool(&self, call: &Call) {
        let home = config::user_home_dir().unwrap_or_default();
        let host = self.host();
        let session = host.sessions().get(&self.id).await;
        let cwd = session.map(|session| session.directory).unwrap_or_default();
        let input = call.input.text().as_bytes();
        let mut used = ToolUse::default();
        if call.tool == ToolKind::EDIT {
            used.edited_files = match call.paths.is_empty() {
                true => tooldetect::markdown_edits("edit", input, &cwd, &home),
                false => tooldetect::markdown_files(&call.paths, &cwd, &home),
            };
        } else if call.tool == ToolKind::EXECUTE {
            used.pull_requests =
                tooldetect::pull_requests_created("shell", input, &call.output.text);
        }
        if used == ToolUse::default() {
            return;
        }
        if let Err(err) = host.events().tool(&self.id, used).await {
            self.logf(&format!("record what call {} did: {err}", call.name));
        }
    }
}
