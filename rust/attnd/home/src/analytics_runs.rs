//! What analytics keeps of each run of an agent and of each model call that a harness reports.

use std::time::SystemTime;

use attn_harness::harness::ModelCall;
use attn_machine::analytics::{SessionTraits, Stream};
use attn_session_monitor::{Run, RunUsage};
use attn_transcript::sessioncost::{Ledger, Price, Usage, call_price, price};
use serde::Serialize;

use crate::analytics_bot_chat::BotChatProps;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[derive(Default, Serialize)]
pub(super) struct RunTokens {
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
}

#[derive(Serialize)]
struct AgentModelCall {
    harness: String,
    model: String,
    attempt: i64,
    outcome: &'static str,
    duration_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_token_ms: Option<i64>,
    tokens: RunTokens,
    #[serde(skip_serializing_if = "Option::is_none")]
    usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    payer: Option<&'static str>,
}

#[derive(Serialize)]
pub struct RunProps {
    started_by: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    notice_kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    notice_checkpoint: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    notice_verdict_at: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    notice_about: String,
    duration_ms: i64,
    ended: String,
    opened_turn: bool,
    quiet_stop: bool,
    turn_requested: bool,
    turn_after_stop: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_input_ms: Option<i64>,
    approvals: i64,
    usage: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<RunTokens>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<SessionTraits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bot_chat: Option<BotChatProps>,
}

/// Negative when `to` came first.
fn millis_between(from: Option<SystemTime>, to: Option<SystemTime>) -> i64 {
    let Some((from, to)) = from.zip(to) else {
        return 0;
    };
    let millis = |span: std::time::Duration| i64::try_from(span.as_millis()).unwrap_or(i64::MAX);
    to.duration_since(from)
        .map_or_else(|before| -millis(before.duration()), millis)
}

#[methods]
impl Daemon {
    pub async fn record_run_ended(self: &std::sync::Arc<Self>, session: &str, run: Run) {
        let captured = self.analytics_captured_since(run.started_at);
        let noticed = run.notice.is_some();
        if !noticed && !captured {
            return;
        }
        let ended_at = run.ended_at;
        let props = self.run_props(session, run).await;
        if noticed {
            self.keep_notice_run(session, ended_at, &props).await;
        }
        if !captured {
            return;
        }
        let at = ended_at.unwrap_or_else(|| self.clock.wall());
        let kept = self.append_analytics_at(Stream::RUN, "run", session, at, &props);
        if let Err(err) = kept.await {
            self.logf(&format!("analytics: {err}"));
        }
    }

    async fn run_props(&self, session: &str, run: Run) -> RunProps {
        let bot_chat = self.bot_chat_props(session, &run).await;
        let notice = run.notice.unwrap_or_default();
        let mut props = RunProps {
            started_by: run.started_by.as_str(),
            notice_kind: notice.kind.as_str().to_owned(),
            notice_checkpoint: notice.checkpoint,
            notice_verdict_at: notice.verdict_at,
            notice_about: notice.about.into_inner(),
            duration_ms: millis_between(run.started_at, run.ended_at),
            ended: run.ended,
            opened_turn: run.opened_turn,
            quiet_stop: run.quiet_stop,
            turn_requested: run.turn_requested,
            turn_after_stop: run.turn_after_stop.as_str(),
            user_input_ms: run
                .user_input_at
                .map(|input| millis_between(run.started_at, Some(input))),
            approvals: run.approvals,
            usage: run.usage.as_str(),
            tokens: None,
            usd: None,
            session: self
                .session_traits(session)
                .await
                .map(|traits| SessionTraits {
                    state: String::new(),
                    ..traits
                }),
            bot_chat,
        };
        if run.usage != RunUsage::Known {
            return props;
        }
        let mut tokens = RunTokens::default();
        for usage in run.tokens.values() {
            tokens.input += usage.input_tokens;
            tokens.output += usage.output_tokens;
            tokens.cache_read += usage.cache_read_input_tokens;
            tokens.cache_write += usage.cache_write_5m_input_tokens
                + usage.cache_write_1h_input_tokens
                + usage.unclassified_cache_write_tokens;
        }
        props.tokens = Some(tokens);
        props.usd = self.known_price(&run.tokens);
        props
    }

    fn known_price(&self, used: &Ledger) -> Option<f64> {
        match price(used, &self.setting_values()) {
            Price::Known(usd) => Some(usd),
            Price::NoUsage | Price::Unknown => None,
        }
    }

    pub async fn model_called(&self, session: &str, at: SystemTime, call: ModelCall) {
        if !self.analytics_captured_since(at.checked_sub(call.took)) {
            return;
        }
        let millis =
            |span: std::time::Duration| i64::try_from(span.as_millis()).unwrap_or(i64::MAX);
        let usage: &Usage = &call.usage;
        let usd = call_price(
            &call.model,
            usage,
            call.list_cost.or(call.cost),
            &self.setting_values(),
        );
        let traits = self.session_traits(session).await;
        let props = AgentModelCall {
            harness: traits.map(|traits| traits.harness).unwrap_or_default(),
            model: format!("{}/{}", call.provider, call.model),
            attempt: call.attempt,
            outcome: if call.answered { "answered" } else { "failed" },
            duration_ms: millis(call.took),
            first_token_ms: call.first_token.map(millis),
            tokens: RunTokens {
                input: usage.input_tokens,
                output: usage.output_tokens,
                cache_read: usage.cache_read_input_tokens,
                cache_write: usage.cache_write_5m_input_tokens,
            },
            usd,
            provider_usd: call.cost,
            payer: call.payer,
        };
        let kept = self.append_analytics_at(Stream::RUN, "agent_model_call", session, at, &props);
        if let Err(err) = kept.await {
            self.logf(&format!("analytics: {err}"));
        }
    }
}
