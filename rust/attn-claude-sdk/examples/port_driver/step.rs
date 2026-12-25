use std::sync::Arc;

use attn_claude_sdk::claudesdk::query::{self, Next, PromptStream, Query};
use attn_claude_sdk::claudesdk::*;
use attn_rt::CancelCtx;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::driver::{Channel, Driver, Run, Steps, error_line, send_text, together};
use crate::scenario::{QuerySpec, Step};

struct ThrowsAtFirstRead;

impl PromptStream for ThrowsAtFirstRead {
    fn next(&mut self) -> Next<'_> {
        Box::pin(std::future::ready(Some(Err(
            "the scenario's iterable threw at its first read".to_string(),
        ))))
    }
}

struct Arguments {
    values: Vec<String>,
}

impl Arguments {
    fn get<T: DeserializeOwned + Default>(&self, i: usize) -> Result<T, String> {
        let Some(text) = self.values.get(i) else {
            return Ok(T::default());
        };
        Ok(parse::<Option<T>>(text)
            .map_err(|e| format!("argument {i}: {e}"))?
            .unwrap_or_default())
    }

    fn given<T: DeserializeOwned + Default>(&self, i: usize) -> Result<Option<T>, String> {
        (i < self.values.len()).then(|| self.get(i)).transpose()
    }

    fn null<T: DeserializeOwned>(&self, i: usize) -> Result<Null<T>, String> {
        let Some(text) = self.values.get(i) else {
            return Ok(Null::Absent);
        };
        parse(text).map_err(|e| format!("argument {i}: {e}"))
    }

    fn raw(&self, i: usize) -> Raw {
        self.values
            .get(i)
            .and_then(|text| raw(text.clone()))
            .unwrap_or_else(null_raw)
    }
}

fn value(result: impl Serialize) -> Value {
    serde_json::to_value(result).unwrap_or_default()
}

fn returned<T: Serialize>(result: Result<T, Error>) -> Result<Value, Error> {
    result.map(value)
}

fn initialize_result(result: Result<InitializeResult, Error>) -> Result<Value, Error> {
    result.map(|result| value(result.raw))
}

async fn invoke(
    d: &Arc<Driver>,
    q: &Query,
    name: &str,
    args: Arguments,
    throws: bool,
) -> Result<Result<Value, Error>, String> {
    let result = match name {
        "accountInfo" => returned(q.account_info().await),
        "applyFlagSettings" => returned(q.apply_flag_settings(&args.raw(0)).await),
        "backgroundTasks" => {
            let id: Option<String> = args.given(0)?;
            returned(q.background_tasks(id.as_deref()).await)
        }
        "getContextUsage" => returned(q.get_context_usage(args.get(0)?).await),
        "initializationResult" => initialize_result(q.initialization_result().await),
        "reinitialize" => initialize_result(q.reinitialize().await),
        "interrupt" => returned(q.interrupt(args.get(0)?).await),
        "mcpServerStatus" => returned(q.mcp_server_status().await),
        "readFile" => {
            let path: String = args.get(0)?;
            Ok(value(q.read_file(&path, args.get(1)?).await))
        }
        "readMcpResource" => {
            let (server, uri): (String, String) = (args.get(0)?, args.get(1)?);
            returned(q.read_mcp_resource(&server, &uri).await)
        }
        "reconnectMcpServer" => {
            let server: String = args.get(0)?;
            returned(q.reconnect_mcp_server(&server).await)
        }
        "reloadOutputStyles" => returned(q.reload_output_styles().await),
        "reloadPlugins" => returned(q.reload_plugins(args.get(0)?).await),
        "reloadSkills" => returned(q.reload_skills().await),
        "rewindFiles" => {
            let id: String = args.get(0)?;
            returned(q.rewind_files(&id, args.get(1)?).await)
        }
        "seedReadState" => {
            let path: String = args.get(0)?;
            returned(q.seed_read_state(&path, args.get(1)?).await)
        }
        "setMaxThinkingTokens" => returned(
            q.set_max_thinking_tokens(args.null(0)?, args.null(1)?)
                .await,
        ),
        "setMcpPermissionModeOverride" => {
            let server: String = args.get(0)?;
            returned(
                q.set_mcp_permission_mode_override(&server, args.null(1)?)
                    .await,
            )
        }
        "setMcpServers" => {
            let mut servers: Record<McpServerConfig> = args.get(0)?;
            for (name, server) in &mut servers.0 {
                d.in_process(name, server);
            }
            returned(q.set_mcp_servers(&servers).await)
        }
        "setModel" => {
            let model: Option<String> = args.given(0)?;
            returned(q.set_model(model.as_deref()).await)
        }
        "setPermissionMode" => {
            let mode: String = args.get(0)?;
            returned(q.set_permission_mode(&mode).await)
        }
        "settings" => returned(
            q.settings()
                .await
                .map(|s| json!({ "Model": s.model, "Effort": s.effort, "Raw": s.raw })),
        ),
        "stopTask" => {
            let task: String = args.get(0)?;
            returned(q.stop_task(&task).await)
        }
        "streamInput" => {
            let prompt = if throws {
                query::Prompt::Stream(Box::new(ThrowsAtFirstRead))
            } else {
                let messages: Vec<Raw> = args.get(0)?;
                query::Prompt::list(
                    messages
                        .into_iter()
                        .map(|raw| UserMessage { raw })
                        .collect(),
                )
            };
            returned(q.stream_input(prompt).await)
        }
        "supportedAgents" => returned(q.supported_agents().await),
        "supportedCommands" => returned(q.supported_commands().await),
        "supportedModels" => returned(q.supported_models().await),
        "toggleMcpServer" => {
            let server: String = args.get(0)?;
            returned(q.toggle_mcp_server(&server, args.get(1)?).await)
        }
        "updateSettings" => {
            let source: String = args.get(0)?;
            returned(q.update_settings(&source, &args.raw(1)).await)
        }
        "usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET" => returned(
            q.usage_experimental_may_change_do_not_rely_on_this_api_yet(args.get(0)?)
                .await,
        ),
        _ => return Err(format!("the port's Query has no method for {name}")),
    };
    Ok(result)
}

fn record_outcome(d: &Driver, r: &Run, s: &Call, outcome: Result<Value, Error>) {
    match outcome {
        Err(error) => {
            d.record(Channel::Calls, json!({ "call": s.name, "threw": true }));
            d.record(
                Channel::Errors,
                error_line(&format!("call:{}", s.name), Some(&error)),
            );
        }
        Ok(result) => d.record(Channel::Calls, json!({ "call": s.name, "result": result })),
    }
    r.event(&format!("call:{}", s.handle));
    r.outcome_recorded();
}

struct Call {
    name: String,
    handle: String,
}

impl Steps {
    pub async fn call(&mut self, s: &Step) -> Result<(), String> {
        let name = s.call.clone().unwrap_or_default();
        let Some(q) = self.q.clone() else {
            return Err(format!("call {name} before the query started"));
        };
        let tasks = self.r.tasks();
        let throws = s.args.iter().any(|a| a.get() == "\"$throws\"");
        let mut values = Vec::new();
        for (i, arg) in s.args.iter().enumerate() {
            if arg.get() == "\"$throws\"" {
                values.push("null".to_string());
                continue;
            }
            let value = self
                .d
                .resolve_markers(arg.get(), &tasks)
                .map_err(|e| format!("argument {i} of {name}: {e}"))?;
            values.push(value);
        }
        let call = Call {
            name: name.clone(),
            handle: s.handle.clone().unwrap_or_default(),
        };
        self.r.expect_outcome();
        let issued = q.next_call();
        let returned = CancelCtx::background();
        let (d, r, done) = (self.d.clone(), self.r.clone(), returned.clone());
        if call.handle.is_empty() {
            let outcome = Arc::new(parking_lot::Mutex::new(None));
            let kept = outcome.clone();
            self.d.life.go("call a method", async move {
                let result = invoke(&d, &q, &call.name, Arguments { values }, throws).await;
                *kept.lock() = Some(result);
                r.event("settled");
                done.cancel();
            });
            tokio::select! {
                biased;
                () = issued => {}
                _ = returned.done() => {}
            }
            let settled = returned.clone();
            self.r
                .park(Some(Box::new(move |_| settled.err().is_some())))
                .await;
            returned.done().await;
            self.r.unpark();
            let result = outcome.lock().take().ok_or("the call never returned")??;
            let call = Call {
                name,
                handle: String::new(),
            };
            record_outcome(&self.d, &self.r, &call, result);
            return Ok(());
        }
        let before = self.last_call.replace(returned.clone());
        self.d.life.go("call a method", async move {
            let result = invoke(&d, &q, &call.name, Arguments { values }, throws).await;
            if let Some(before) = before {
                before.done().await;
            }
            match result {
                Ok(outcome) => record_outcome(&d, &r, &call, outcome),
                Err(error) => eprintln!("{error}"),
            }
            done.cancel();
        });
        tokio::select! {
            biased;
            () = issued => {}
            _ = returned.done() => {}
        }
        Ok(())
    }
}

impl Driver {
    fn claim_options(&self, spec: &QuerySpec) -> Result<ClaimOptions, String> {
        let text = spec.claim.as_ref().map_or("{}", |c| c.get());
        let resolved = self.resolve_markers(text, &[])?;
        let mut o: ClaimOptions =
            serde_json::from_str(&resolved).map_err(|e| format!("claim: {e}"))?;
        let under = o.cwd.strip_prefix("work").unwrap_or(&o.cwd);
        o.cwd = format!("{}/{}", self.host.cwd, under.trim_start_matches('/'))
            .trim_end_matches('/')
            .to_string();
        Ok(o)
    }

    /// Runs a prewarm entry: prewarm(), then the claim right away, or at each spare step when the entry has one.
    pub async fn prewarm(self: &Arc<Driver>, spec: &QuerySpec) -> Result<(), String> {
        let mut o = self.options(spec)?;
        let given = spec
            .options
            .as_ref()
            .and_then(|o| serde_json::from_str::<Value>(o.get()).ok())
            .is_some_and(|o| o["cwd"].is_string());
        if !given {
            o.cwd = None;
        }
        let claim = self.claim_options(spec)?;
        let (ctx, abort) = CancelCtx::background().with_cancel();
        if spec.aborted {
            abort.cancel();
        }
        let r = Run::new();
        self.start_run(&r);
        let mut steps = Steps {
            d: self.clone(),
            r: r.clone(),
            ctx: ctx.clone(),
            abort: Box::new(move || abort.cancel()),
            q: None,
            input: None,
            last_call: None,
        };
        let params = query::PrewarmParams {
            options: o,
            initialize_timeout: spec.startup_timeout.map(std::time::Duration::from_millis),
            host_env: Some(self.host.env.clone()),
            spawn: None,
        };
        let spare = match query::prewarm(&self.life, &ctx, params).await {
            Ok(spare) => spare,
            Err(error) => {
                self.record(Channel::Errors, error_line("prewarm", Some(&error)));
                r.event("error");
                r.done.cancel();
                steps.finish().await;
                return Ok(());
            }
        };
        let recorded = CancelCtx::background();
        r.expect_outcome();
        {
            let (d, r, recorded, claimed) =
                (self.clone(), r.clone(), recorded.clone(), spare.claimed());
            self.life.go("record claimed", async move {
                match claimed.await {
                    Ok(claimed) => {
                        d.record(
                            Channel::Calls,
                            json!({ "call": "claimed", "result": value(claimed) }),
                        );
                    }
                    Err(error) => {
                        // The reference's thread writes claimed's error after the query's when the exit or an abort
                        // ends the claim.
                        if error.unanswered() && error != Error::Closed {
                            r.outcome_recorded();
                            r.done.done().await;
                            r.expect_outcome();
                        }
                        d.record(Channel::Calls, json!({ "call": "claimed", "threw": true }));
                        d.record(Channel::Errors, error_line("claimed", Some(&error)));
                    }
                }
                r.outcome_recorded();
                recorded.cancel();
            });
        }
        let claimed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            let (r, recorded, exited, claimed) =
                (r.clone(), recorded.clone(), spare.exited(), claimed.clone());
            self.life.go("watch the spare", async move {
                exited.await;
                recorded.done().await;
                r.event("spare:exited");
                if !claimed.load(std::sync::atomic::Ordering::Acquire) {
                    r.done.cancel();
                }
            });
        }
        let mut scripted = &spec.steps[..];
        let mut prompt = Some(if spec.prompt == "string" {
            let first = scripted
                .first()
                .and_then(|s| s.send.as_deref())
                .ok_or("a string prompt starts with a send step")?;
            let text = send_text(first.get());
            scripted = &scripted[1..];
            query::Prompt::Text(text)
        } else {
            steps.stream_prompt()
        });
        let mut take = |steps: &mut Steps| {
            let prompt = prompt.take().unwrap_or(query::Prompt::list(Vec::new()));
            match spare.claim(prompt, claim.clone()) {
                Ok(q) => {
                    claimed.store(true, std::sync::atomic::Ordering::Release);
                    steps.q = Some(q);
                    steps.start_reader();
                }
                Err(error) => {
                    self.record(Channel::Calls, json!({ "call": "claim", "threw": true }));
                    let kinded = match &error {
                        query::SpareError::Refused(error) => Some(error),
                        _ => None,
                    };
                    self.record(Channel::Errors, error_line("claim", kinded));
                }
            }
        };
        if !scripted.iter().any(|s| s.spare.is_some()) {
            take(&mut steps);
        }
        for group in together(scripted) {
            let step = &group[0];
            if let Some(action) = &step.spare {
                if action == "claim" {
                    take(&mut steps);
                } else {
                    spare.close().await;
                }
            } else if let Some(signal) = &step.kill {
                self.kill(signal)?;
            } else if let Err(error) = steps.run_step(group).await {
                steps.abandon().await;
                return Err(error);
            }
        }
        if steps.q.is_none() {
            spare.close().await;
        }
        steps.finish().await;
        recorded.done().await;
        self.add_session(steps.r.first_session());
        Ok(())
    }

    /// Signals the CLI process the tap started last, by the pid the tap wrote at spawn. A stand-in plays its recorded
    /// end itself, so a run with no tap signals nothing.
    fn kill(&self, signal: &str) -> Result<(), String> {
        if self.host.processes.is_empty() {
            return Ok(());
        }
        let failed = || {
            format!(
                "kill {signal}: no CLI process to signal in {}",
                self.host.processes
            )
        };
        let last = std::fs::read_dir(&self.host.processes)
            .map_err(|_| failed())?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.join("pids").exists())
            .max_by_key(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.parse::<u64>().ok())
            })
            .ok_or_else(failed)?;
        let pid = std::fs::read_to_string(last.join("pids"))
            .map_err(|e| e.to_string())?
            .trim()
            .parse::<i32>()
            .map_err(|e| e.to_string())?;
        let number = match signal {
            "SIGKILL" => libc::SIGKILL,
            _ => libc::SIGTERM,
        };
        // SAFETY: kill takes no pointers, and pid is the one the tap wrote for the CLI it started for this run.
        if unsafe { libc::kill(pid, number) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}
