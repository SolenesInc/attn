use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use attn_harness::harness::{
    Bound, Host, Kind, OneShotFailure, OneShotRequest, OneShotResult, user_env,
};
use attn_harness::headless::{classify_failure, run_one_shot as run_task};
use attn_harness::{Error, Scratch};
use attn_modules::toml_read::{self, Decoder};
use attn_network::codexshared::{Client, ClientInfo, Message, Observe};
use attn_rt::gojson::{self, from_json};
use attn_rt::{CancelCtx, files};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::cli::{CodexCli, codex_tool_free_config};
use super::harness::{CODEX_ID, facts};
use super::trust::{codex_config_path, read_config};

const CALL_LIMIT: Duration = Duration::from_secs(5);

/// The names of the MCP servers in the user's own Codex config.
pub async fn codex_user_mcp_servers(config_path: &str) -> Result<BTreeSet<String>, Error> {
    let path = config_path.to_string();
    let read = files::outside(move |fs| read_config(fs, &path)).await?;
    let raw = read.unwrap_or_default();
    user_mcp_servers(&raw).map_err(|why| {
        let why = why.go_message();
        format!("read the MCP servers in {config_path}: {why}").into()
    })
}

pub fn user_mcp_servers(raw: &[u8]) -> Result<BTreeSet<String>, toml_read::Failed> {
    let mut names = BTreeSet::new();
    let parsed = toml_read::parse_bytes(raw)?;
    let mut decoder = Decoder::default();
    decoder.table_fields(
        &parsed.root,
        &["mcp_servers"],
        &mut |decoder, _, servers| {
            decoder.map(servers, |_, name, _| {
                names.insert(name.to_string());
                Ok(())
            })
        },
    )?;
    Ok(names)
}

pub async fn executable(host: &dyn Host) -> Result<String, Error> {
    host.executable(CODEX_ID, Kind::Terminal, &facts().executable, "")
        .await
}

/// Asks the shared app-server when it runs and can take the question, and a Codex of its own otherwise. The socket is that
/// of the profile's running server, or empty.
pub async fn run_one_shot(
    host: &dyn Host,
    running_socket: &str,
    ctx: &CancelCtx,
    req: OneShotRequest,
) -> Result<OneShotResult, OneShotFailure> {
    let user = user_env(host).await;
    if !running_socket.is_empty() && shared_server_takes(&req) {
        let config = codex_config_path(&user);
        return Ok(run_on_shared_codex(host, ctx, running_socket, &config, req).await?);
    }
    let executable = executable(host).await;
    let executable =
        executable.map_err(|err| Error::from(format!("resolve codex executable: {err}")))?;
    run_task(ctx, &CodexCli, &executable, user, req).await
}

fn shared_server_takes(req: &OneShotRequest) -> bool {
    req.schema.is_empty() && req.bound == Bound::default()
}

from_json! {
    struct ThreadStarted {
        thread: Named,
    }

    struct TurnStarted {
        turn: Named,
    }

    struct Named {
        id: String,
    }

    struct TurnEvent {
        #[serde(rename = "threadId")]
        thread: String,
        item: Item,
        #[serde(rename = "tokenUsage")]
        usage: TokenUsage,
        turn: Turn,
        error: Failure,
        #[serde(rename = "willRetry")]
        will_retry: bool,
    }

    struct Item {
        #[serde(rename = "type")]
        kind: String,
        text: String,
    }

    struct TokenUsage {
        last: LastUsage,
    }

    struct LastUsage {
        #[serde(rename = "inputTokens")]
        input: i64,
        #[serde(rename = "cachedInputTokens")]
        cached_input: i64,
        #[serde(rename = "cacheWriteInputTokens")]
        cache_write_input: i64,
        #[serde(rename = "outputTokens")]
        output: i64,
    }

    struct Turn {
        status: String,
        error: Failure,
    }

    struct Failure {
        message: String,
    }
}

/// Closes the connection with the call it was made for.
struct Connection(Arc<Client>);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.close();
    }
}

const FOLLOWED: [&str; 4] = [
    "item/completed",
    "thread/tokenUsage/updated",
    "turn/completed",
    "error",
];

async fn run_on_shared_codex(
    host: &dyn Host,
    ctx: &CancelCtx,
    socket: &str,
    config_path: &str,
    req: OneShotRequest,
) -> Result<OneShotResult, Error> {
    let servers = codex_user_mcp_servers(config_path).await?;
    let scratch = match req.dir.is_empty() {
        true => {
            let made = Scratch::dir("attn-one-shot-").await;
            Some(made.map_err(|err| format!("create the call's scratch directory: {err}"))?)
        }
        false => None,
    };
    let dir = scratch.as_ref().map_or(&req.dir[..], Scratch::path);
    let (tell, mut events) = mpsc::channel(16);
    let observe: Observe = Box::new(move |message| {
        let tell = tell.clone();
        Box::pin(async move {
            if FOLLOWED.contains(&&message.method[..]) {
                let _ = tell.send(message).await;
            }
        })
    });
    let info = ClientInfo {
        name: "attn_model_call".into(),
        version: "1".into(),
    };
    let client = Client::connect(ctx, host.life(), socket, &info, Some(observe)).await?;
    let client = Connection(client);
    let mut start = json!({
        "model": req.model,
        "ephemeral": true,
        "sandbox": "read-only",
        "approvalPolicy": "never",
        "cwd": dir,
        "config": codex_tool_free_config(&servers),
    });
    let system = req.system.trim();
    if !system.is_empty() {
        start["baseInstructions"] = system.into();
    }
    let started: ThreadStarted = shared_codex_call(ctx, &client.0, "thread/start", &start).await?;
    let thread = started.thread.id;
    let mut turn = json!({
        "threadId": thread,
        "input": [{"type": "text", "text": req.input}],
    });
    let effort = req.effort.trim();
    if !effort.is_empty() {
        turn["effort"] = effort.into();
    }
    let started = shared_codex_call(ctx, &client.0, "turn/start", &turn).await;
    let started: TurnStarted = started.map_err(|err| match ctx.err() {
        Some(_) => err,
        None => classify_failure(&err.to_string()).into(),
    })?;
    await_turn(ctx, &client.0, &mut events, &thread, &started.turn.id).await
}

pub async fn shared_codex_call<T: DeserializeOwned + Default>(
    ctx: &CancelCtx,
    client: &Client,
    method: &str,
    params: &Value,
) -> Result<T, Error> {
    let reply = client.call(ctx, method, params).await?;
    match reply.is_missing() {
        true => Err("unexpected end of JSON input".into()),
        false => Ok(gojson::parse(reply.text().as_bytes())?),
    }
}

async fn await_turn(
    ctx: &CancelCtx,
    client: &Client,
    events: &mut mpsc::Receiver<Message>,
    thread: &str,
    turn: &str,
) -> Result<OneShotResult, Error> {
    let mut result = OneShotResult::default();
    let (mut text, mut failure) = (String::new(), String::new());
    loop {
        let message = tokio::select! {
            biased;
            ended = ctx.done() => {
                let (interrupt, _limit) = CancelCtx::background().with_timeout(CALL_LIMIT);
                let params = json!({"threadId": thread, "turnId": turn});
                let _ = client.call(&interrupt, "turn/interrupt", &params).await;
                return Err(ended.into());
            }
            Some(message) = events.recv() => message,
            () = client.done().cancelled() => {
                return Err("the shared Codex app-server closed the call's connection".into());
            }
        };
        let event = gojson::read::<TurnEvent>(message.params.text().as_bytes());
        let Some(event) = event.filter(|event| event.thread == thread) else {
            continue;
        };
        match &message.method[..] {
            "item/completed" if event.item.kind == "agentMessage" => text = event.item.text,
            "thread/tokenUsage/updated" => {
                let last = event.usage.last;
                result.usage.tokens_in = last.input;
                result.usage.tokens_out = last.output;
                result.usage.cache_read = last.cached_input;
                result.usage.cache_write = last.cache_write_input;
            }
            "error" if !event.will_retry => failure = event.error.message,
            "turn/completed" => {
                let status = event.turn.status;
                if status != "completed" {
                    if !event.turn.error.message.is_empty() {
                        failure = event.turn.error.message;
                    }
                    let why = classify_failure(&failure);
                    return Err(format!("the turn ended {status}: {why}").into());
                }
                result.text = text.trim().into();
                if result.text.is_empty() {
                    return Err("the model returned no text".into());
                }
                return Ok(result);
            }
            _ => {}
        }
    }
}
