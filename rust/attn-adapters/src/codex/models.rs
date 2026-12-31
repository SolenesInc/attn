use std::fmt;
use std::process::Stdio;
use std::time::Duration;

use attn_foundation::launchenv;
use attn_harness::Error;
use attn_harness::harness::{Host, ModelDiscoverer, Models, discover_models, user_env};
use attn_machine::supervise::START_DEADLINE;
use attn_protocol::HarnessModel;
use attn_rt::gojson::{self, Raw, from_json};
use attn_rt::golang::text::os_error;
use attn_rt::golang::{self, quote};
use attn_rt::{CancelCtx, CtxError, files, process};
use futures_util::future::BoxFuture;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::cli::{headless_env, resolve_executable};
use super::harness::CODEX_ID;
use super::oneshot::executable;

const LIMIT: Duration = Duration::from_mins(1);

pub struct CodexModelDiscoverer<'h>(pub &'h dyn Host);

impl ModelDiscoverer for CodexModelDiscoverer<'_> {
    fn discover_harness_models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        executable: &'a str,
        dir: &'a str,
    ) -> BoxFuture<'a, Result<Vec<HarnessModel>, Error>> {
        Box::pin(async move {
            let (ctx, _limit) = ctx.with_timeout(LIMIT);
            discover(self.0, &ctx, executable, dir).await
        })
    }
}

pub async fn models(host: &dyn Host, ctx: &CancelCtx) -> Result<Models, Error> {
    let executable = executable(host).await?;
    discover_models(ctx, &CodexModelDiscoverer(host), &executable).await
}

/// The context ended while Codex was asked.
#[derive(Debug)]
struct Interrupted(CtxError);

impl fmt::Display for Interrupted {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "codex model discovery: {}", self.0)
    }
}

impl std::error::Error for Interrupted {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

async fn discover(
    host: &dyn Host,
    ctx: &CancelCtx,
    executable: &str,
    dir: &str,
) -> Result<Vec<HarnessModel>, Error> {
    let (name, user) = (resolve_executable(executable), user_env(host).await);
    let asked = name.clone();
    let (program, env) = files::outside(move |fs| {
        let program = match asked.contains('/') {
            true => Some(asked),
            false => launchenv::look_path(fs, &asked),
        };
        (program, headless_env().environment(fs, &user))
    })
    .await;
    let unstarted = |why: String| Error::from(format!("start Codex model discovery: {why}"));
    let Some(program) = program else {
        let name = quote(&name);
        return Err(unstarted(format!(
            "exec: {name}: executable file not found in $PATH"
        )));
    };
    if let Some(ended) = ctx.err() {
        return Err(unstarted(ended.to_string()));
    }
    let mut command = process::command(&program);
    command
        .arg0(&name)
        .arg("app-server")
        .current_dir(dir)
        .env_clear()
        .envs(env.iter().filter_map(|entry| entry.split_once('=')))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = process::spawn(START_DEADLINE, command)
        .await
        .map_err(|err| unstarted(format!("fork/exec {program}: {}", os_error(&err))))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(unstarted("the program started without its pipes".into()));
    };
    let read = read_codex_models(ctx, stdout, stdin).await;
    let _ = child.start_kill();
    let _ = child.wait().await;
    read.map_err(|err| ctx.err().map_or(err, |ended| Interrupted(ended).into()))
}

from_json! {
    struct Reply {
        id: Option<i64>,
        error: Option<Refused>,
        |
        result,
    }

    struct Refused {
        message: String,
    }

    struct Page {
        data: Option<Vec<ListedModel>>,
        #[serde(rename = "nextCursor")]
        next_cursor: String,
    }

    struct ListedModel {
        id: String,
        model: String,
        #[serde(rename = "displayName")]
        display_name: String,
        description: String,
        #[serde(rename = "supportedReasoningEfforts")]
        efforts: Option<Vec<ListedEffort>>,
        #[serde(rename = "defaultReasoningEffort")]
        default_effort: Option<String>,
        #[serde(rename = "isDefault")]
        is_default: bool,
    }

    struct ListedEffort {
        #[serde(rename = "reasoningEffort")]
        effort: String,
    }

    struct ConfigRead {
        config: Configured,
    }

    struct Configured {
        model: String,
        #[serde(rename = "model_reasoning_effort")]
        effort: String,
    }
}

struct AppServer<R, W> {
    replies: R,
    calls: W,
    /// What was read and not yet taken as a reply.
    unread: Vec<u8>,
}

impl<R: AsyncRead + Unpin, W: AsyncWrite + Unpin> AppServer<R, W> {
    async fn send(&mut self, message: &Value) -> Result<(), Error> {
        let line = golang::json(message)? + "\n";
        let sent = async {
            self.calls.write_all(line.as_bytes()).await?;
            self.calls.flush().await
        };
        let sent = sent.await;
        sent.map_err(|err| format!("write |1: {}", os_error(&err)).into())
    }

    async fn call(&mut self, id: i64, method: &str, params: &Value) -> Result<Raw, Error> {
        self.send(&json!({"id": id, "method": method, "params": params}))
            .await?;
        loop {
            let reply: Reply = gojson::parse(&self.next_value().await?)?;
            if reply.id != Some(id) {
                continue;
            }
            return match reply.error {
                Some(refused) => Err(format!("codex {method}: {}", refused.message).into()),
                None => Ok(reply.result),
            };
        }
    }

    async fn ask<T: DeserializeOwned + Default>(
        &mut self,
        id: i64,
        method: &str,
        params: &Value,
    ) -> Result<T, Error> {
        let result = self.call(id, method, params).await?;
        match result.is_present() {
            true => Ok(gojson::parse(result.text().as_bytes())?),
            false => Err("unexpected end of JSON input".into()),
        }
    }

    /// The bytes of the next JSON value, whether or not a line ends after it.
    async fn next_value(&mut self) -> Result<Vec<u8>, Error> {
        loop {
            let mut values = serde_json::Deserializer::from_slice(&self.unread).into_iter();
            match values.next() {
                Some(Ok(IgnoredAny)) => {
                    let end = values.byte_offset();
                    return Ok(self.unread.drain(..end).collect());
                }
                Some(Err(err)) if !err.is_eof() => return Err(err.into()),
                Some(Err(_)) | None => {}
            }
            if self.replies.read_buf(&mut self.unread).await? > 0 {
                continue;
            }
            return Err(match self.unread.trim_ascii().is_empty() {
                true => "EOF".into(),
                false => "unexpected EOF".into(),
            });
        }
    }

    /// The models, the first that Codex marks as its default, and the id of the next call.
    async fn list(&mut self) -> Result<(Vec<HarnessModel>, String, i64), Error> {
        let client = json!({"clientInfo": {"name": "attn_model_discovery", "version": "1"}});
        self.call(1, "initialize", &client).await?;
        self.send(&json!({"method": "initialized"})).await?;
        let mut models = Vec::new();
        let mut listed_default = String::new();
        let mut cursors: Vec<String> = Vec::new();
        let mut id = 2;
        loop {
            let params = match cursors.last() {
                Some(cursor) => json!({"cursor": cursor}),
                None => json!({}),
            };
            let page: Page = self.ask(id, "model/list", &params).await?;
            id += 1;
            let Some(data) = page.data else {
                return Err("codex did not supply a model catalog".into());
            };
            for listed in data {
                let is_default = listed.is_default;
                let model = listed.offered()?;
                if is_default && listed_default.is_empty() {
                    listed_default.clone_from(&model.id);
                }
                models.push(model);
            }
            if page.next_cursor.is_empty() {
                break;
            }
            if cursors.contains(&page.next_cursor) {
                return Err("codex model catalog repeated its pagination cursor".into());
            }
            cursors.push(page.next_cursor);
        }
        Ok((models, listed_default, id))
    }
}

/// The models that an app-server lists, which it still gives when Codex does not tell its configuration in time.
pub async fn read_codex_models(
    ctx: &CancelCtx,
    stdout: impl AsyncRead + Unpin,
    stdin: impl AsyncWrite + Unpin,
) -> Result<Vec<HarnessModel>, Error> {
    let mut server = AppServer {
        replies: stdout,
        calls: stdin,
        unread: Vec::new(),
    };
    let (mut models, listed_default, id) = ctx.wait(server.list()).await??;
    let config = json!({});
    let read = ctx.wait(server.ask::<ConfigRead>(id, "config/read", &config));
    let read = read.await.ok().and_then(Result::ok);
    let configured = read.unwrap_or_default().config;
    mark_defaults(&mut models, &listed_default, &configured);
    Ok(models)
}

impl ListedModel {
    fn offered(self) -> Result<HarnessModel, Error> {
        let id = match self.model.is_empty() {
            true => self.id,
            false => self.model,
        };
        if id.is_empty() {
            return Err("codex catalog contains a missing model ID".into());
        }
        let says_efforts = self.efforts.is_some();
        let efforts = self.efforts.unwrap_or_default().into_iter();
        let efforts: Vec<String> = efforts
            .map(|listed| listed.effort)
            .filter(|effort| !effort.is_empty())
            .collect();
        let effort_support = match (says_efforts, efforts.is_empty()) {
            (false, _) => attn_protocol::ModelCapabilitySupport::Unknown,
            (true, true) => attn_protocol::ModelCapabilitySupport::Unsupported,
            (true, false) => attn_protocol::ModelCapabilitySupport::Supported,
        };
        Ok(HarnessModel {
            harness: CODEX_ID.into(),
            id,
            name: self.display_name,
            description: self.description,
            effort_support,
            effort_levels: efforts,
            default_effort: self.default_effort,
            access: attn_protocol::ModelCapabilitySupport::Unknown,
            ..HarnessModel::default()
        })
    }
}

fn mark_defaults(models: &mut [HarnessModel], listed: &str, configured: &Configured) {
    let runs = match &configured.model[..] {
        "" => listed,
        configured => configured,
    };
    if let Some(model) = models.iter_mut().find(|model| model.id == runs) {
        model.default = Some(true);
    }
    if configured.effort.is_empty() {
        return;
    }
    for model in models {
        if model.effort_levels.contains(&configured.effort) {
            model.default_effort = Some(configured.effort.clone());
        }
    }
}
