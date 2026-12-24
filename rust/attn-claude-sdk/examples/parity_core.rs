//! The Rust contract core behind JSON lines, so that internal/claudesdk's kernel replay can step it beside the Go core.

use std::io::{BufRead, Write as _};
use std::sync::Arc;

use attn_claude_sdk::claudesdk::*;
use attn_rt::CancelCtx;
use serde::Deserialize;
use serde_json::{Value, json};

fn reply(message: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}

fn read() -> Option<Value> {
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => serde_json::from_str(&line).ok(),
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn raw_of(value: &Value) -> Option<Raw> {
    value.as_str().and_then(raw)
}

/// Answers as the caller's in-process server does, over the same pipe.
struct Instance(String);

impl McpServerInstance for Instance {
    fn answer(&self, _ctx: CancelCtx, message: Raw) -> Answered<Option<Raw>> {
        let server = self.0.clone();
        Box::pin(async move {
            reply(&json!({ "mcp": { "server": server, "message": message.get() } }));
            let answer = read().unwrap_or_default();
            match answer["error"].as_str() {
                Some(error) => Err(error.to_string()),
                None => Ok(raw_of(&answer["result"])),
            }
        })
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Code {
    can_use_tool: bool,
    on_elicitation: bool,
    on_user_dialog: bool,
    hooks: Option<Vec<HookEvent>>,
    instances: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct HookEvent {
    event: String,
    matchers: Vec<Matcher>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Matcher {
    matcher: Option<String>,
    hooks: usize,
    timeout: Option<Float>,
    on_failure: Option<String>,
}

fn options(request: &Value) -> Result<Options, String> {
    let mut o: Options =
        serde_json::from_str(&text(&request["options"])).map_err(|e| e.to_string())?;
    o.env = serde_json::from_value(request["env"].clone()).map_err(|e| e.to_string())?;
    let code = Code::deserialize(&request["code"]).map_err(|e| e.to_string())?;
    if code.can_use_tool {
        o.can_use_tool = Some(Arc::new(|_, _, _, _| Box::pin(async { Ok(None) })));
    }
    if code.on_elicitation {
        o.on_elicitation = Some(Arc::new(|_, _| Box::pin(async { Ok(None) })));
    }
    if code.on_user_dialog {
        o.on_user_dialog = Some(Arc::new(|_, _| Box::pin(async { Ok(None) })));
    }
    let callback: HookCallback = Arc::new(|_, _, _| Box::pin(async { Ok(None) }));
    o.hooks = code.hooks.map(|events| {
        Record(
            events
                .into_iter()
                .map(|event| {
                    let matchers = event
                        .matchers
                        .into_iter()
                        .map(|m| HookCallbackMatcher {
                            matcher: m.matcher,
                            hooks: vec![callback.clone(); m.hooks],
                            timeout: m.timeout,
                            on_failure: m.on_failure,
                        })
                        .collect();
                    (event.event, matchers)
                })
                .collect(),
        )
    });
    if let Some(servers) = &mut o.mcp_servers {
        for (name, server) in &mut servers.0 {
            if code.instances.contains(name) {
                server.instance = Some(Arc::new(Instance(name.clone())));
            }
        }
    }
    Ok(o)
}

fn error_of(error: &Error) -> Value {
    let tag = match error {
        Error::Closed => "closed",
        Error::Aborted => "aborted",
        Error::Exit(_) => "exit",
        _ => "other",
    };
    let kind = error.kind().map(|kind| {
        let fields: Vec<Value> = kind
            .fields
            .iter()
            .map(|(key, value)| json!([key, value.get()]))
            .collect();
        json!({ "name": kind.name, "instanceOf": kind.instance_of, "fields": fields })
    });
    json!({
        "message": error.to_string(),
        "tag": tag,
        "unanswered": error.unanswered(),
        "kind": kind,
    })
}

#[derive(Default)]
struct Recorded(Vec<Value>);

impl Effects for Recorded {
    fn write(&mut self, write: Write) {
        self.0.push(json!({ "write": write.line }));
    }

    fn yield_message(&mut self, yielded: Yield) {
        let m = yielded.message;
        self.0.push(json!({
            "yield": { "raw": m.raw.get(), "type": m.frame_type, "subtype": m.subtype }
        }));
    }

    fn ask(&mut self, ask: Ask) {
        self.0.push(json!({
            "ask": {
                "id": ask.id,
                "subtype": ask.request.subtype(),
                "callback": ask.request.callback(),
                "input": ask.request.input().get(),
            }
        }));
    }

    fn cancel(&mut self, cancel: Cancel) {
        self.0.push(json!({ "cancel": cancel.id }));
    }

    fn resolve(&mut self, resolve: Resolve) {
        let (value, error) = match &resolve.result {
            Ok(value) => (value.as_ref().map(|v| v.get()), None),
            Err(error) => (None, Some(error_of(error))),
        };
        self.0.push(json!({
            "resolve": { "ref": resolve.reference, "value": value, "error": error }
        }));
    }

    fn run_opened(&mut self, run: RunOpened) {
        self.0
            .push(json!({ "runOpened": { "self": run.self_started } }));
    }

    fn run_ended(&mut self, run: RunEnded) {
        self.0.push(json!({
            "runEnded": { "by": run.by, "result": run.result.as_ref().map(|r| r.raw.get()) }
        }));
    }

    fn close_input(&mut self) {
        self.0.push(json!({ "closeInput": true }));
    }

    fn refused(&mut self, refused: Refused) {
        self.0.push(json!({ "refused": refused.error.to_string() }));
    }

    fn ended(&mut self, ended: Ended) {
        self.0.push(json!({
            "ended": { "error": ended.error.as_ref().map(error_of), "noGrace": ended.no_grace }
        }));
    }
}

fn event(value: &Value) -> Result<Event, String> {
    let at = value["at"].as_i64().unwrap_or_default();
    let kind = text(&value["kind"]);
    Ok(match kind.as_str() {
        "line" => Event::Line {
            at,
            text: Vec::deserialize(&value["text"]).map_err(|e| e.to_string())?,
        },
        "exited" => Event::Exited(Exited {
            at,
            code: value["code"].as_i64(),
            signal: text(&value["signal"]),
            stderr: text(&value["stderr"]),
        }),
        "send" => Event::Send {
            at,
            message: UserMessage {
                raw: raw_of(&value["message"]).ok_or("a user message is JSON")?,
            },
        },
        "answer" => Event::Answer(Answer {
            at,
            id: text(&value["id"]),
            result: raw_of(&value["result"]),
            error: text(&value["error"]),
        }),
        "endInput" => Event::EndInput {
            at,
            string_prompt: value["stringPrompt"].as_bool().unwrap_or_default(),
        },
        "tick" => Event::Tick { at },
        "close" => Event::Close { at },
        "abort" => Event::Abort { at },
        "claim" => Event::Claim(Box::new(Claim {
            at,
            options: serde_json::from_str(&text(&value["claim"])).map_err(|e| e.to_string())?,
        })),
        other => return Err(format!("no event {other}")),
    })
}

#[derive(Default)]
struct Server {
    launch: Option<Launch>,
    state: State,
}

impl Server {
    /// The state goes through its stored form after every step, as a driver that stores it would.
    fn stepped(&mut self, effects: Recorded) -> Value {
        let stored = self.state.encode();
        match State::decode(stored.as_bytes()) {
            Ok(state) => self.state = state,
            Err(error) => return json!({ "failed": error.to_string() }),
        }
        json!({
            "effects": effects.0,
            "ready": self.state.ready(),
            "due": self.state.due(),
            "state": stored,
        })
    }

    async fn serve(&mut self, request: &Value) -> Value {
        let mut effects = Recorded::default();
        match text(&request["op"]).as_str() {
            "prepare" => {
                let o = match options(request) {
                    Ok(o) => o,
                    Err(error) => return json!({ "failed": error }),
                };
                let host_env: Vec<String> =
                    Vec::deserialize(&request["hostEnv"]).unwrap_or_default();
                let launch = match text(&request["entry"]).as_str() {
                    "startup" => prepare_startup(o, &host_env).await,
                    "prewarm" => prepare_prewarm(o, &host_env).await,
                    _ => prepare(o, &host_env).await,
                };
                match launch {
                    Ok(launch) => {
                        let prepared = json!({
                            "command": launch.command,
                            "args": launch.args,
                            "env": launch.env,
                            "dir": launch.dir,
                        });
                        self.launch = Some(launch);
                        json!({ "launch": prepared })
                    }
                    Err(error) => json!({ "refused": error_of(&error) }),
                }
            }
            "begin" => {
                let Some(launch) = &self.launch else {
                    return json!({ "failed": "begin before prepare" });
                };
                let beginning = Beginning::deserialize(&request["beginning"]).unwrap_or_default();
                self.state = begin(launch, beginning, &mut effects);
                self.stepped(effects)
            }
            "step" => {
                let event = match event(&request["event"]) {
                    Ok(event) => event,
                    Err(error) => return json!({ "failed": error }),
                };
                self.state = step(std::mem::take(&mut self.state), event, &mut effects);
                self.stepped(effects)
            }
            "call" => {
                let name = text(&request["method"]);
                let Some(method) = method(&name) else {
                    return json!({ "failed": format!("no method {name}") });
                };
                let args: Vec<Raw> = request["args"]
                    .as_array()
                    .map(|args| args.iter().filter_map(raw_of).collect())
                    .unwrap_or_default();
                let reference = text(&request["ref"]);
                let state = std::mem::take(&mut self.state);
                let (state, called) = call_method(state, method, &reference, &args, &mut effects);
                self.state = state;
                if let Err(error) = called {
                    return json!({ "failed": error.to_string() });
                }
                self.stepped(effects)
            }
            "checkClaim" => {
                let claim: Result<ClaimOptions, _> = serde_json::from_str(&text(&request["claim"]));
                match claim {
                    Ok(claim) => json!({ "ok": check_claim(&claim).is_ok() }),
                    Err(error) => json!({ "failed": error.to_string() }),
                }
            }
            other => json!({ "failed": format!("no op {other}") }),
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut server = Server::default();
    while let Some(request) = read() {
        let answer = server.serve(&request).await;
        reply(&answer);
    }
}
