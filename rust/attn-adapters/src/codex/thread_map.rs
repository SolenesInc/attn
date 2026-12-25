//! attn's tools in a conversation of the shared server, and the map of attn that goes with them.

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read};
use std::sync::LazyLock;

use attn_harness::Error;
use attn_harness::harness::{AgentTools, user_env};
use attn_network::codexshared::{CallError, Client};
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::{CancelCtx, gojson};
use attn_transcript::transcript::{find_codex_transcript_for_resume, resolve_codex_rollout_path};
use regex::bytes::Regex;
use serde::de::DeserializeOwned;
use serde_json::json;

use super::caller::SHARED_CODEX_SERVER_PREFIX;
use super::hooks::{CodexSetting, codex_agent_tool_server};
use super::shared::{CodexShared, Params, SERVER_CALL_LIMIT, read_thread, set, text};
use super::trust::codex_home;

/// What the server gives a conversation of attn.
#[derive(Default)]
pub struct Tools {
    pub offered: bool,
    /// The map of attn that the launch's instructions carry.
    pub launch_map: String,
}

pub(super) fn serve_codex_tools(config: &mut Params, offered: Option<AgentTools>) -> Tools {
    let Some(offered) = offered else {
        return Tools::default();
    };
    let (served, launch_map) = offered.map_at_launch();
    let bearer = format!("Bearer {}", served.credential);
    let auth = CodexSetting::new("http_headers.Authorization", bearer);
    for CodexSetting { key, value } in codex_agent_tool_server(&served.url, auth) {
        set(config, &key, &value);
    }
    Tools {
        offered: true,
        launch_map,
    }
}

pub(super) async fn inject_developer_text(
    ctx: &CancelCtx,
    client: &Client,
    conversation: &str,
    text: &str,
) -> Result<(), CallError> {
    let params = json!({
        "threadId": conversation,
        "items": [{
            "type": "message",
            "role": "developer",
            "content": [{"type": "input_text", "text": text}],
        }],
    });
    let injected = client.call(ctx, "thread/inject_items", &params).await;
    injected.map(drop)
}

impl CodexShared {
    /// Puts attn's instructions for the launched session after those that the request or the user's config has.
    pub(super) async fn instruct(
        &self,
        ctx: &CancelCtx,
        params: &mut Params,
        launch_as: &str,
        tools: &Tools,
        profile: &str,
        dir: &str,
    ) -> Result<(), Error> {
        const FIELD: &str = "developerInstructions";
        let sessions = self.host.sessions();
        let instructions = sessions.instructions(launch_as, tools.offered, &tools.launch_map, "");
        let (instructions, _) = instructions.await;
        if instructions.is_empty() {
            return Ok(());
        }
        let prior = match text(params, FIELD) {
            Some(prior) => prior,
            None => {
                let user = self.user_config(ctx, profile, dir).await;
                user.map_err(|err| {
                    format!(
                        "read your Codex developer_instructions to keep them beside attn's: {err}"
                    )
                })?
                .developer_instructions
            }
        };
        let instructions = format!("{prior}\n\n{instructions}");
        set(params, FIELD, instructions.trim());
        Ok(())
    }

    /// Gives a conversation the map again when Codex compacted it away.
    pub(super) async fn restore_map(
        &self,
        ctx: &CancelCtx,
        client: Option<&Client>,
        profile: &str,
        conversation: &str,
    ) {
        let subject = format!("{SHARED_CODEX_SERVER_PREFIX}{profile}");
        let offered = self.host.server_tools(&subject).await;
        let (_, launch_map) = offered.unwrap_or_default().map_at_launch();
        let Some(client) = client else {
            return;
        };
        if launch_map.is_empty() || conversation.is_empty() {
            return;
        }
        let added = self.add_missing_map(ctx, client, conversation, &launch_map);
        if let Err(err) = added.await {
            self.logf(&format!(
                "checking conversation {conversation} for attn's intent map: {err}"
            ));
        }
    }

    async fn add_missing_map(
        &self,
        ctx: &CancelCtx,
        client: &Client,
        conversation: &str,
        launch_map: &str,
    ) -> Result<(), Error> {
        let (ctx, _limit) = ctx.with_timeout(SERVER_CALL_LIMIT);
        let thread = read_thread(&ctx, client, conversation).await?;
        if thread.path.is_empty() || thread.status.active() {
            return Ok(());
        }
        let env = user_env(&*self.host).await;
        let rows = map_rows(launch_map);
        let held = files::outside(move |fs| {
            let codex_home = codex_home(&env);
            let rollouts = MapRollouts {
                fs,
                rows,
                codex_home,
            };
            rollouts.hold(&resolve_codex_rollout_path(fs, &thread.path), None)
        });
        if !held.await? {
            inject_developer_text(&ctx, client, conversation, launch_map).await?;
        }
        Ok(())
    }
}

pub fn map_rows(launch_map: &str) -> Vec<String> {
    let rows = launch_map.split('\n').filter(|line| line.starts_with("- "));
    rows.map(String::from).collect()
}

/// Whether the files that Codex keeps of a conversation still hold the map in what the model reads.
pub struct MapRollouts<'a> {
    pub fs: &'a Fs,
    pub rows: Vec<String>,
    pub codex_home: String,
}

gojson::from_json! {
    struct Record {
        #[serde(rename = "type")]
        kind: String,
        | payload,
    }

    struct SessionMeta {
        #[serde(rename = "history_base")]
        base: Option<HistoryBase>,
    }

    struct HistoryBase {
        #[serde(rename = "thread_id")]
        conversation: String,
        #[serde(rename = "end_byte_offset")]
        end: i64,
    }

    struct Compacted {
        #[serde(rename = "replacement_history")]
        history: Vec<HistoryItem>,
    }

    struct HistoryItem {
        #[serde(rename = "type")]
        kind: String,
        role: String,
        content: Vec<Content>,
    }

    struct Content {
        text: String,
    }
}

const WHOLE_ROLLOUT: i64 = -1;

static TELLING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""(?:session_meta|compacted|developer)""#).expect("the pattern is valid")
});

fn payload<T: DeserializeOwned>(record: &Record) -> Result<T, String> {
    gojson::parse(record.payload.text().as_bytes()).map_err(|err| err.to_string())
}

impl MapRollouts<'_> {
    fn is_in(&self, item: &HistoryItem) -> bool {
        let has_row = |text: &str| self.rows.iter().any(|row| text.contains(&row[..]));
        item.kind == "message"
            && item.role == "developer"
            && item.content.iter().any(|content| has_row(&content.text))
    }

    /// Reads the rollout up to `end`, or all of it. Its last line counts once it is ended.
    pub fn hold(&self, path: &str, end: Option<u64>) -> Result<bool, String> {
        let failed = |op, err| PathError::new(op, path, err).to_string();
        let file = self.fs.open(OpenOptions::new().read(true), path);
        let file = file.map_err(|err| failed("open", err))?;
        let mut lines = BufReader::with_capacity(1 << 20, file.take(end.unwrap_or(u64::MAX)));
        let (mut held, mut line) = (false, Vec::new());
        loop {
            line.clear();
            let read = lines.read_until(b'\n', &mut line);
            read.map_err(|err| failed("read", err))?;
            if line.last() != Some(&b'\n') {
                return Ok(held);
            }
            held = self.after(&line, held)?;
        }
    }

    fn after(&self, line: &[u8], held: bool) -> Result<bool, String> {
        if !TELLING.is_match(line) {
            return Ok(held);
        }
        let record: Record = gojson::parse(line).map_err(|err| err.to_string())?;
        match &record.kind[..] {
            "session_meta" => {
                let meta: SessionMeta = payload(&record)?;
                let Some(HistoryBase { conversation, end }) = meta.base else {
                    return Ok(held);
                };
                let home = &self.codex_home;
                let base = find_codex_transcript_for_resume(self.fs, home, &conversation);
                if base.is_empty() {
                    return Err(format!(
                        "the conversation {conversation} it was forked from has no rollout"
                    ));
                }
                let end = (end != WHOLE_ROLLOUT).then(|| u64::try_from(end).unwrap_or_default());
                self.hold(&base, end)
            }
            "compacted" => {
                let compacted: Compacted = payload(&record)?;
                Ok(compacted.history.iter().any(|item| self.is_in(item)))
            }
            "response_item" => {
                let item: HistoryItem = payload(&record)?;
                Ok(held || self.is_in(&item))
            }
            _ => Ok(held),
        }
    }
}
