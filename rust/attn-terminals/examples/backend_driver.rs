//! The Rust terminals behind Go's tests. internal/ptybackend writes one call a line and reads the answers, what a stream
//! brings, and the hooks, which it answers in turn.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use attn_rt::golang::rfc3339_nano;
use attn_rt::{BoxFuture, CancelCtx, CancelGuard, Lifetime};
use attn_terminals::pty::{AttachBlock, KittyPlacement, Observation, TerminalTheme};
use attn_terminals::ptybackend::{
    AttachInfo, AttachOptions, Error, ExitInfo, Hooks, Kind, OutputEvent, SessionInfo,
    SharedArtifactRejection, SpawnOptions, Stream, WorkerBackend, WorkerBackendConfig,
};
use attn_terminals::ptyworker::ResizeParams;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use parking_lot::Mutex;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{mpsc, oneshot};

#[derive(Default, Deserialize)]
#[serde(default)]
struct Config {
    data_root: String,
    daemon: String,
    binary: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Call {
    call: u64,
    #[serde(rename = "do")]
    what: String,
    id: String,
    with: Value,
    limit_ms: Option<u64>,
    cancel: u64,
    answer: u64,
    error: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Spawn {
    lifecycle_id: String,
    cwd: String,
    agent: String,
    agent_argv: Option<Vec<String>>,
    agent_env: Option<Vec<String>>,
    title_signals: String,
    cols: u16,
    rows: u16,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Given {
    subscriber: String,
    omit_replay: bool,
    data: String,
    signal: i32,
    lifecycle: String,
    explicit: bool,
    image: u32,
    mode: String,
    lines: i64,
    stream: u64,
}

fn kinds(err: &Error) -> Vec<&'static str> {
    let known = [
        (Kind::SessionNotFound, "session_not_found"),
        (Kind::ImageNotFound, "image_not_found"),
        (Kind::InputQueueFull, "input_queue_full"),
        (Kind::Canceled, "canceled"),
        (Kind::TimedOut, "timed_out"),
    ];
    known
        .into_iter()
        .filter_map(|(kind, name)| err.is(kind).then_some(name))
        .collect()
}

fn read<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|err| Error::new(format!("driver: {err}")))
}

#[expect(clippy::print_stdout, reason = "the answers go to Go on it")]
fn say(line: &Value) {
    println!("{line}");
}

fn placements(of: &[KittyPlacement]) -> Value {
    let one = |p: &KittyPlacement| {
        json!({
            "ImageID": p.image_id, "PlacementID": p.placement_id, "Virtual": p.r#virtual, "Z": p.z,
            "PixelWidth": p.pixel_width, "PixelHeight": p.pixel_height, "GridCols": p.grid_cols, "GridRows": p.grid_rows,
            "ViewportCol": p.viewport_col, "ViewportRow": p.viewport_row, "ViewportVisible": p.viewport_visible,
            "SourceX": p.source_x, "SourceY": p.source_y, "SourceWidth": p.source_width, "SourceHeight": p.source_height,
            "ImageGeneration": p.image_generation,
        })
    };
    if of.is_empty() {
        return Value::Null;
    }
    of.iter().map(one).collect()
}

fn blocks(of: &[AttachBlock]) -> Value {
    let one = |b: &AttachBlock| {
        json!({
            "ID": b.id, "Pending": b.pending, "PromptRow": b.prompt_row, "InputRow": b.input_row, "InputCol": b.input_col,
            "OutputStartRow": b.output_start_row, "OutputStartCol": b.output_start_col, "EndCol": b.end_col,
            "EndInclusive": b.end_inclusive, "EndRow": b.end_row, "Command": b.command, "ExitCode": b.exit_code,
        })
    };
    if of.is_empty() {
        return Value::Null;
    }
    of.iter().map(one).collect()
}

fn attached(info: &AttachInfo) -> Value {
    json!({
        "LastSeq": info.last_seq, "Cols": info.cols, "Rows": info.rows, "PID": info.pid, "Running": info.running,
        "ExitCode": info.exit_code, "ExitSignal": info.exit_signal,
        "GhosttySnapshot": BASE64_STANDARD.encode(&info.ghostty_snapshot), "GhosttySnapshotFormat": info.ghostty_snapshot_format,
        "GhosttyBlocks": blocks(&info.ghostty_blocks), "GhosttyPlacements": placements(&info.ghostty_placements),
        "GhosttyScrollbackTruncated": info.ghostty_scrollback_truncated,
    })
}

fn observed(seen: &Observation) -> Value {
    json!({"Source": seen.source, "Claim": seen.claim, "Detail": seen.detail, "At": rfc3339_nano(seen.at)})
}

fn session(info: &SessionInfo) -> Value {
    let mut said = json!({
        "SessionID": info.session_id, "Agent": info.agent, "CWD": info.cwd, "Running": info.running, "State": info.state,
        "Title": info.title, "Cols": info.cols, "Rows": info.rows, "PID": info.pid, "LastSeq": info.last_seq,
        "ExitCode": info.exit_code, "ExitSignal": info.exit_signal,
    });
    if let Some(seen) = &info.last_signal {
        said["LastSignal"] = observed(seen);
        said["HasLastSignal"] = json!(true);
    }
    said
}

fn event(of: &OutputEvent) -> Value {
    let mut said = match of {
        OutputEvent::Output { data, seq } => {
            json!({"Data": BASE64_STANDARD.encode(data), "Seq": seq})
        }
        OutputEvent::Desync { reason } => json!({"Reason": reason}),
        OutputEvent::Resize {
            cols,
            rows,
            xpixel,
            ypixel,
        } => json!({"Cols": cols, "Rows": rows, "XPixel": xpixel, "YPixel": ypixel}),
        OutputEvent::Placements {
            seq,
            placements: of,
        } => json!({"Seq": seq, "Placements": placements(of)}),
    };
    said["Kind"] = json!(of.kind());
    said
}

#[derive(Default)]
struct Asked {
    last: AtomicU64,
    waiting: Mutex<HashMap<u64, oneshot::Sender<String>>>,
}

impl Asked {
    async fn ask(&self, hook: &str, with: Value) -> String {
        let number = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (answer, answered) = oneshot::channel();
        self.waiting.lock().insert(number, answer);
        say(&json!({"hook": hook, "ask": number, "with": with}));
        answered.await.unwrap_or_default()
    }
}

struct GoHooks(Arc<Asked>);

impl GoHooks {
    fn tell(&self, hook: &'static str, with: Value) -> BoxFuture<()> {
        let asked = self.0.clone();
        Box::pin(async move { drop(asked.ask(hook, with).await) })
    }
}

impl Hooks for GoHooks {
    fn on_exit(&self, info: ExitInfo) -> BoxFuture<()> {
        self.tell(
            "exit",
            json!({"ID": info.id, "ExitCode": info.exit_code, "Signal": info.signal, "LifecycleID": info.lifecycle_id}),
        )
    }

    fn on_state(&self, id: String, seen: Observation) -> BoxFuture<()> {
        self.tell("state", json!({"ID": id, "Observation": observed(&seen)}))
    }

    fn on_title(&self, id: String, title: String) -> BoxFuture<()> {
        self.tell("title", json!({"ID": id, "Title": title}))
    }

    fn on_terminal_build(&self, _: String) -> BoxFuture<()> {
        Box::pin(async {})
    }

    fn on_shared_artifact_rejected(
        &self,
        rejection: SharedArtifactRejection,
    ) -> BoxFuture<Result<(), String>> {
        let asked = self.0.clone();
        Box::pin(async move {
            let with = json!({
                "ArtifactID": rejection.artifact_id, "Source": rejection.source, "Reason": rejection.reason,
                "FallbackID": rejection.fallback_id,
            });
            match asked.ask("rejected", with).await {
                refused if !refused.is_empty() => Err(refused),
                _ => Ok(()),
            }
        })
    }
}

struct Driver {
    backend: Arc<WorkerBackend>,
    tasks: Lifetime,
    streams: Mutex<HashMap<u64, Arc<Stream>>>,
    calls: Mutex<HashMap<u64, CancelGuard>>,
}

impl Driver {
    fn context(&self, call: &Call) -> CancelCtx {
        let background = CancelCtx::background();
        let (ctx, guard) = match call.limit_ms {
            Some(limit) => background.with_timeout(Duration::from_millis(limit)),
            None => background.with_cancel(),
        };
        self.calls.lock().insert(call.call, guard);
        ctx
    }

    async fn answer(self: Arc<Self>, ctx: CancelCtx, call: Call) {
        let number = call.call;
        let answered = match self.carry_out(&ctx, call).await {
            Ok(value) => json!({"call": number, "value": value}),
            Err(err) => {
                json!({"call": number, "error": err.to_string(), "kinds": kinds(&err)})
            }
        };
        self.calls.lock().remove(&number);
        say(&answered);
    }

    async fn carry_out(self: &Arc<Self>, ctx: &CancelCtx, call: Call) -> Result<Value, Error> {
        let (backend, id) = (&self.backend, call.id.as_str());
        let nothing = Value::Null;
        match call.what.as_str() {
            "spawn" => {
                let asked: Spawn = read(call.with)?;
                let options = SpawnOptions {
                    id: call.id,
                    lifecycle_id: asked.lifecycle_id,
                    cwd: asked.cwd,
                    agent: asked.agent,
                    agent_argv: asked.agent_argv.unwrap_or_default(),
                    agent_env: asked.agent_env.unwrap_or_default(),
                    title_signals: asked.title_signals,
                    cols: asked.cols,
                    rows: asked.rows,
                    ..SpawnOptions::default()
                };
                #[expect(
                    clippy::disallowed_methods,
                    reason = "it drives the backend without a daemon"
                )]
                return backend.spawn(ctx, options).await.map(|()| nothing);
            }
            "resize" => {
                let size: ResizeParams = read(call.with)?;
                let resized = backend.resize(ctx, id, size).await?;
                return Ok(
                    json!({"Changed": resized.changed, "StreamOrdered": resized.stream_ordered}),
                );
            }
            "set_theme" => {
                let theme: TerminalTheme = read(call.with)?;
                return backend.set_theme(ctx, id, &theme).await.map(|()| nothing);
            }
            "wait_block" => {
                let answered = backend.wait_block(ctx, id, &read(call.with)?).await?;
                return Ok(json!(answered));
            }
            _ => {}
        }
        let given: Given = read(call.with)?;
        let data = BASE64_STANDARD.decode(&given.data).unwrap_or_default();
        match call.what.as_str() {
            "attach" => return self.attach(ctx, call.call, id, given).await,
            "close_stream" => {
                let stream = self.streams.lock().remove(&given.stream);
                if let Some(stream) = stream {
                    stream.close().await;
                }
            }
            "input" => backend.input(ctx, id, &data).await?,
            "kill" => backend.kill(ctx, id, given.signal).await?,
            "remove" => backend.remove(ctx, id).await?,
            "remove_runtime" => backend.remove_runtime(ctx, id, &given.lifecycle).await?,
            "terminal_ids" => return Ok(json!(backend.terminal_ids())),
            "recover" => {
                let (report, err) = match backend.recover(ctx).await {
                    Ok(report) => (report, None),
                    Err((report, err)) => (report, Some(err.to_string())),
                };
                return Ok(json!({
                    "Recovered": report.recovered, "Pruned": report.pruned, "Missing": report.missing, "Failed": report.failed,
                    "Error": err,
                }));
            }
            "session_info" => return Ok(session(&backend.session_info(ctx, id).await?)),
            "session_likely_alive" => {
                return Ok(json!(backend.session_likely_alive(ctx, id).await?));
            }
            "session_terminal_build" => return Ok(json!(backend.session_terminal_build(id))),
            "runtime_lifecycle" => return Ok(json!(backend.runtime_lifecycle(id))),
            "worker_pids" => return Ok(json!(backend.worker_pids())),
            "shell_pids" => return Ok(json!(backend.shell_pids())),
            "screen_snapshot" => {
                let shown = backend.screen_snapshot(ctx, id).await?;
                let screen = shown.screen.map(|screen| {
                    json!({
                        "Payload": BASE64_STANDARD.encode(&screen.payload), "Text": screen.text.clone().unwrap_or_default(),
                        "HasText": screen.text.is_some(), "Cols": screen.cols, "Rows": screen.rows,
                    })
                });
                return Ok(json!({
                    "LastSeq": shown.last_seq, "Cols": shown.cols, "Rows": shown.rows, "Running": shown.running, "Screen": screen,
                }));
            }
            "kitty_image" => {
                let image = backend.kitty_image(ctx, id, given.image).await?;
                return Ok(json!({
                    "ID": image.id, "Width": image.width, "Height": image.height, "Format": image.format as u8,
                    "Generation": image.generation, "Data": BASE64_STANDARD.encode(&image.data),
                }));
            }
            "upgrade_worker" => backend.upgrade_worker(ctx, id).await?,
            "read_text" => {
                return Ok(json!(
                    backend.read_text(ctx, id, &given.mode, given.lines).await?
                ));
            }
            "probe" => backend.probe(ctx).await?,
            "validate" => {
                backend
                    .validate_shared_candidate(ctx, given.explicit)
                    .await?;
            }
            "artifact_ready" => return Ok(json!(backend.shared_artifact_ready())),
            "launch_artifact" => {
                let artifact = backend.launch_artifact(ctx).await?.artifact;
                return Ok(json!({"ID": artifact.id, "Path": artifact.path}));
            }
            "shutdown" => backend.shutdown().await,
            unknown => return Err(Error::new(format!("driver: no call {unknown:?}"))),
        }
        Ok(nothing)
    }

    async fn attach(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        number: u64,
        id: &str,
        given: Given,
    ) -> Result<Value, Error> {
        let opts = AttachOptions {
            omit_replay: given.omit_replay,
        };
        let (info, stream, events) = self
            .backend
            .attach(ctx, id, &given.subscriber, opts)
            .await?;
        self.streams.lock().insert(number, Arc::new(stream));
        self.tasks.go("stream", tell_events(number, events));
        Ok(attached(&info))
    }
}

async fn tell_events(stream: u64, mut events: mpsc::Receiver<OutputEvent>) {
    while let Some(next) = events.recv().await {
        say(&json!({"stream": stream, "event": event(&next)}));
    }
    say(&json!({"stream": stream, "ended": true}));
}

async fn serve() -> Result<(), String> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let first = lines.next_line().await.map_err(|err| err.to_string())?;
    let config: Config = serde_json::from_str(&first.ok_or("no configuration")?)
        .map_err(|err| format!("configuration: {err}"))?;
    let backend = WorkerBackend::new_shared_host(WorkerBackendConfig {
        data_root: config.data_root,
        daemon_instance_id: config.daemon,
        binary_path: config.binary,
        logf: Arc::new(|text| say(&json!({"log": text}))),
        known_agent: |_| false,
    })
    .await;
    let backend = match backend {
        Ok(backend) => backend,
        Err(err) => {
            say(&json!({"call": 0, "error": err}));
            return Ok(());
        }
    };
    let asked = Arc::new(Asked::default());
    backend.set_hooks(Arc::new(GoHooks(asked.clone())));
    say(
        &json!({"call": 0, "value": {"candidate_error": backend.shared_candidate_error().map(str::to_string)}}),
    );
    let driver = Arc::new(Driver {
        backend,
        tasks: Lifetime::new(),
        streams: Mutex::default(),
        calls: Mutex::default(),
    });
    while let Some(line) = lines.next_line().await.map_err(|err| err.to_string())? {
        let call: Call = serde_json::from_str(&line).map_err(|err| format!("{line}: {err}"))?;
        if call.cancel != 0 {
            drop(driver.calls.lock().remove(&call.cancel));
        } else if call.answer != 0 {
            let waiting = asked.waiting.lock().remove(&call.answer);
            if let Some(waiting) = waiting {
                let _ = waiting.send(call.error);
            }
        } else {
            let ctx = driver.context(&call);
            driver.tasks.go("call", driver.clone().answer(ctx, call));
        }
    }
    Ok(())
}

fn main() -> Result<(), String> {
    attn_rt::process::launch_if_asked();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;
    runtime.block_on(serve())
}
