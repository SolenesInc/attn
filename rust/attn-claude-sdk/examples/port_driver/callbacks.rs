use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use attn_claude_sdk::claudesdk::query::{self, CreateSdkMcpServerOptions, create_sdk_mcp_server};
use attn_claude_sdk::claudesdk::*;
use attn_rt::{CancelCtx, golang};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::driver::{Channel, Driver, Release};
use crate::mcp::FakeMcpServer;
use crate::scenario::{CallAnswer, ToolAnswer};

/// The abort of a callback that waits for a resolve step is recorded. A callback that answers at once has answered, in
/// the reference, before the SDK reads anything that could abort it.
struct AbortWatch {
    stopped: Arc<AtomicBool>,
    recorded: CancelCtx,
    ctx: CancelCtx,
    watching: bool,
}

impl AbortWatch {
    async fn settle(&self) {
        if self.watching && self.ctx.err().is_some() {
            self.recorded.done().await;
        }
    }
}

impl Drop for AbortWatch {
    fn drop(&mut self) {
        if self.ctx.err().is_none() {
            self.stopped.store(true, Ordering::Release);
        }
    }
}

fn thrown(answer: &Value) -> Option<String> {
    answer["throw"].as_str().map(str::to_string)
}

impl Driver {
    async fn enter(&self, ctx: &CancelCtx) -> Arc<dyn Fn() + Send + Sync> {
        let mut release = match (query::ask_order(), self.current()) {
            (Some(asked), Some(run)) => run.enter(ctx, asked).await,
            _ => Release::none(),
        };
        release.arm(&self.life)
    }

    fn watch_abort(
        self: &Arc<Driver>,
        ctx: &CancelCtx,
        name: &str,
        wait: &str,
        input: &Value,
    ) -> AbortWatch {
        let watch = AbortWatch {
            stopped: Arc::default(),
            recorded: CancelCtx::background(),
            ctx: ctx.clone(),
            watching: !wait.is_empty(),
        };
        if watch.watching {
            let (d, ctx, name, input) =
                (self.clone(), ctx.clone(), name.to_string(), input.clone());
            let (stopped, recorded) = (watch.stopped.clone(), watch.recorded.clone());
            self.life.go("watch for an abort", async move {
                ctx.done().await;
                if !stopped.load(Ordering::Acquire) {
                    d.record(
                        Channel::Callbacks,
                        json!({ "callback": name, "event": "abort", "input": input }),
                    );
                    if let Some(run) = d.current() {
                        run.event(&format!("abort:{name}"));
                    }
                }
                recorded.cancel();
            });
        }
        watch
    }

    async fn callback(
        &self,
        ctx: &CancelCtx,
        name: &str,
        wait: &str,
        release: &(dyn Fn() + Send + Sync),
    ) -> Result<(), String> {
        let Some(run) = self.current() else {
            return Err(format!("{name} ran outside a query"));
        };
        if wait.is_empty() {
            run.event(&format!("callback:{name}"));
            return Ok(());
        }
        let waiter = run.waiter(wait);
        let (ended, taken) = (ctx.clone(), waiter.taken.clone());
        self.life.go("note a callback taken", async move {
            ended.done().await;
            taken.cancel();
        });
        run.event(&format!("callback:{name}"));
        release();
        run.wait_for(wait, &waiter).await
    }

    pub fn give_callbacks(self: &Arc<Driver>, o: &mut Options) {
        self.permissions_callbacks(o);
        self.hooks_callbacks(o);
        self.mcp_callbacks(o);
        if self.sc.callbacks.stderr {
            let d = self.clone();
            o.stderr = Some(Arc::new(move |data| {
                d.record(
                    Channel::Callbacks,
                    json!({ "callback": "stderr", "input": data }),
                );
            }));
        }
    }

    fn permissions_callbacks(self: &Arc<Driver>, o: &mut Options) {
        if self.sc.callbacks.can_use_tool.is_empty() {
            return;
        }
        let used = vec![false; self.sc.callbacks.can_use_tool.len()];
        let used = Arc::new(Mutex::new(used));
        let d = self.clone();
        o.can_use_tool = Some(Arc::new(move |ctx, tool_name, input, options| {
            let (d, used) = (d.clone(), used.clone());
            Box::pin(async move {
                let input_value: Value = serde_json::from_str(input.get()).unwrap_or_default();
                let args = json!({
                    "toolName": tool_name,
                    "input": input_value,
                    "options": serde_json::to_value(&options).unwrap_or_default(),
                });
                let release = d.enter(&ctx).await;
                let entry = take_tool_answer(&d.sc.callbacks.can_use_tool, &used, &tool_name)
                    .ok_or_else(|| {
                        format!("the scenario has no canUseTool answer left for {tool_name}")
                    })?;
                let aborted = d.watch_abort(&ctx, "canUseTool", &entry.wait, &args);
                d.callback(&ctx, "canUseTool", &entry.wait, &*release)
                    .await?;
                aborted.settle().await;
                let answer = replace_input(entry.answer, &input_value);
                d.record(
                    Channel::Callbacks,
                    json!({ "callback": "canUseTool", "input": args, "answer": answer }),
                );
                if let Some(error) = thrown(&answer) {
                    return Err(error);
                }
                serde_json::from_value::<Option<PermissionResult>>(answer)
                    .map_err(|e| format!("a canUseTool answer: {e}"))
            })
        }));
    }

    fn hooks_callbacks(self: &Arc<Driver>, o: &mut Options) {
        if self.sc.callbacks.hooks.is_empty() {
            return;
        }
        let mut hooks: Record<Vec<HookCallbackMatcher>> = Record::new();
        for (event, answers) in &self.sc.callbacks.hooks {
            let groups = answers
                .iter()
                .map(|h| HookCallbackMatcher {
                    matcher: (!h.matcher.is_empty()).then(|| h.matcher.clone()),
                    hooks: vec![self.hook_answer(event, &h.wait, &h.answer)],
                    timeout: h.timeout.and_then(|t| parse(&t.to_string()).ok()),
                    on_failure: (!h.on_failure.is_empty()).then(|| h.on_failure.clone()),
                })
                .collect();
            hooks.push(event.clone(), groups);
        }
        o.hooks = Some(hooks);
    }

    fn hook_answer(self: &Arc<Driver>, event: &str, wait: &str, answer: &Value) -> HookCallback {
        let (d, event, wait, answer) = (
            self.clone(),
            event.to_string(),
            wait.to_string(),
            answer.clone(),
        );
        Arc::new(move |ctx, input, tool_use_id| {
            let (d, event, wait, answer) = (d.clone(), event.clone(), wait.clone(), answer.clone());
            Box::pin(async move {
                let input: Value = serde_json::from_str(input.get()).unwrap_or_default();
                let mut arguments = json!({ "input": input });
                if let Some(id) = tool_use_id {
                    arguments["toolUseID"] = json!(id);
                }
                let release = d.enter(&ctx).await;
                let aborted = d.watch_abort(&ctx, &event, &wait, &arguments);
                d.callback(&ctx, &event, &wait, &*release).await?;
                aborted.settle().await;
                d.record(
                    Channel::Callbacks,
                    json!({ "callback": event, "input": arguments, "answer": answer }),
                );
                if let Some(error) = thrown(&answer) {
                    return Err(error);
                }
                if answer["undefined"] == json!(true) {
                    return Ok(None);
                }
                Ok(Some(to_raw(&answer)))
            })
        })
    }

    fn mcp_callbacks(self: &Arc<Driver>, o: &mut Options) {
        if !self.sc.callbacks.on_elicitation.is_empty() {
            o.on_elicitation =
                Some(self.in_order("onElicitation", &self.sc.callbacks.on_elicitation));
        }
        if !self.sc.callbacks.on_user_dialog.is_empty() {
            o.on_user_dialog =
                Some(self.in_order("onUserDialog", &self.sc.callbacks.on_user_dialog));
        }
        if let Some(servers) = &mut o.mcp_servers {
            for (name, server) in &mut servers.0 {
                self.in_process(name, server);
            }
        }
    }

    pub fn in_process(self: &Arc<Driver>, name: &str, server: &mut McpServerConfig) {
        let Some(spec) = self.sc.mcp.get(name) else {
            return;
        };
        if spec.transport != "sdk" || !server.in_process() {
            return;
        }
        if !spec.create_sdk_mcp_server {
            server.instance = Some(Arc::new(FakeMcpServer {
                d: self.clone(),
                name: name.to_string(),
                spec: spec.clone(),
            }));
            return;
        }
        let tools = spec
            .tools
            .iter()
            .map(|t| {
                let (throws, result) = (t.throws.clone(), t.result.clone());
                query::tool(
                    &t.name,
                    &t.description,
                    t.input_schema.clone().unwrap_or_else(null_raw),
                    Arc::new(move |_, _| {
                        let (throws, result) = (throws.clone(), result.clone());
                        Box::pin(async move {
                            if !throws.is_empty() {
                                return Err(throws);
                            }
                            Ok(result)
                        })
                    }),
                )
            })
            .collect();
        *server = create_sdk_mcp_server(CreateSdkMcpServerOptions {
            name: name.to_string(),
            tools,
            ..Default::default()
        });
    }

    fn in_order(self: &Arc<Driver>, name: &'static str, answers: &[CallAnswer]) -> OnElicitation {
        let answers: Arc<[CallAnswer]> = answers.to_vec().into();
        let next = Arc::new(AtomicUsize::new(0));
        let d = self.clone();
        Arc::new(move |ctx, input| {
            let (d, answers, next) = (d.clone(), answers.clone(), next.clone());
            Box::pin(async move {
                let input: Value = serde_json::from_str(input.get()).unwrap_or_default();
                let release = d.enter(&ctx).await;
                let n = next.fetch_add(1, Ordering::AcqRel);
                let Some(answer) = answers.get(n) else {
                    return Err(format!(
                        "the scenario answers {name} {} times, not {}",
                        answers.len(),
                        n + 1
                    ));
                };
                let aborted = d.watch_abort(&ctx, name, &answer.wait, &input);
                d.callback(&ctx, name, &answer.wait, &*release).await?;
                aborted.settle().await;
                d.record(
                    Channel::Callbacks,
                    json!({ "callback": name, "input": input, "answer": answer.answer }),
                );
                if let Some(error) = thrown(&answer.answer) {
                    return Err(error);
                }
                Ok(raw(golang::compact_json(&answer.answer.to_string())))
            })
        })
    }
}

fn take_tool_answer(
    entries: &[ToolAnswer],
    used: &Mutex<Vec<bool>>,
    tool: &str,
) -> Option<ToolAnswer> {
    let mut used = used.lock();
    for (i, entry) in entries.iter().enumerate() {
        if !used[i] && (entry.tool.is_empty() || entry.tool == tool) {
            used[i] = true;
            return Some(entry.clone());
        }
    }
    None
}

fn replace_input(value: Value, input: &Value) -> Value {
    match value {
        Value::String(text) if text == "$input" => input.clone(),
        Value::Object(object) => Value::Object(
            object
                .into_iter()
                .map(|(k, v)| (k, replace_input(v, input)))
                .collect(),
        ),
        Value::Array(list) => {
            Value::Array(list.into_iter().map(|v| replace_input(v, input)).collect())
        }
        other => other,
    }
}
