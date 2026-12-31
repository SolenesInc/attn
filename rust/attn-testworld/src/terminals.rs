use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::clock::Clock;
use crate::door::{Door, send_line};
use crate::watched::Watched;

/// Terminals that run nothing. The fake PTY host relays what the daemon asks its PTY host to this end, which answers it.
pub struct Terminals {
    state: Arc<Watched<State>>,
    clock: Clock,
    _door: Door,
}

#[derive(Default)]
struct State {
    hosted: BTreeMap<String, Hosted>,
    watching: Vec<Watching>,
    lifelines: HashMap<String, UnixStream>,
    unanswered: Vec<String>,
}

struct Hosted {
    host: String,
    params: Value,
    committed: bool,
    typed: Vec<u8>,
    attached: Option<UnixStream>,
    signal: Option<Signal>,
}

/// A connection over which a daemon hears of every terminal of a host.
struct Watching {
    host: String,
    daemon_pid: u32,
    request: String,
    conn: UnixStream,
}

/// What a terminal showed of its program's state, and when the host read it.
struct Signal {
    source: String,
    claim: String,
    at: Timestamp,
}

/// How the daemon started the host.
#[derive(Deserialize)]
struct Host {
    pid: u32,
    daemon_instance_id: String,
    socket_path: String,
    registry_dir: PathBuf,
    control_token: String,
}

#[derive(Deserialize)]
struct Header {
    kind: String,
    host: Host,
    #[serde(default)]
    daemon_pid: u32,
}

#[derive(Deserialize)]
struct Request {
    id: String,
    method: String,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    params: Value,
}

impl Terminals {
    pub fn listen(socket: &Path, snapshot_format: &str, clock: &Clock) -> Terminals {
        let state = Arc::new(Watched::<State>::default());
        let (serving, format) = (state.clone(), snapshot_format.to_string());
        let on_clock = clock.clone();
        Terminals {
            state,
            clock: clock.clone(),
            _door: Door::open(socket, move |conn| {
                serve(&serving, &format, &on_clock, conn)
            }),
        }
    }

    pub fn holds(&self, terminal: &str) -> bool {
        (self.state).change(|state| state.hosted.contains_key(terminal))
    }

    pub fn typed(&self, terminal: &str) -> String {
        self.state.change(|state| {
            let hosted = state.hosted.get(terminal).expect("a fake terminal");
            String::from_utf8_lossy(&hosted.typed).into_owned()
        })
    }

    /// Has the host tell the daemon of a signal, and returns once the daemon has taken it. A host can tell of a signal
    /// again after a later one.
    pub fn tell_signal(
        &self,
        daemon: u32,
        terminal: &str,
        (source, claim): (&str, &str),
        at: Timestamp,
    ) {
        let event = json!({
            "type": "evt", "event": "state_changed", "session_id": terminal, "state": claim,
            "state_source": source, "state_observed_at": at.to_string(),
        });
        let (conn, request) = self.state.wait(
            |_| format!("daemon {daemon} to watch the host of terminal {terminal}"),
            |state| {
                let hosted = state.hosted.get_mut(terminal).expect("a fake terminal");
                let mut watching = state.watching.iter();
                let watching =
                    watching.find(|it| it.daemon_pid == daemon && it.host == hosted.host)?;
                if hosted.signal.as_ref().is_none_or(|last| last.at < at) {
                    let (source, claim) = (source.to_string(), claim.to_string());
                    hosted.signal = Some(Signal { source, claim, at });
                }
                Some((watching.conn.try_clone().unwrap(), watching.request.clone()))
            },
        );
        self.clock.await_receipt_of(daemon, &request, || {
            send_line(&conn, event).unwrap();
        });
    }

    /// Ends every host that the daemon started, once the daemon has stopped.
    pub fn close(&self) {
        let unanswered = self.state.change(|state| {
            for lifeline in state.lifelines.values() {
                let _ = lifeline.shutdown(Shutdown::Write);
            }
            state.unanswered.clone()
        });
        self.state.wait(
            |state| format!("the end of {:?}", state.lifelines.keys()),
            |state| state.lifelines.is_empty().then_some(()),
        );
        let answers = "the fake PTY host does not answer";
        assert!(unanswered.is_empty(), "{answers} {unanswered:?}");
    }
}

type Refusal = (&'static str, String);

/// A connection of the daemon to one of its hosts.
struct Caller {
    host: Host,
    conn: UnixStream,
    selected: String,
    uncommitted: Vec<String>,
}

fn serve(state: &Arc<Watched<State>>, format: &str, clock: &Clock, conn: UnixStream) {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or_default() == 0 {
        return;
    }
    let Header {
        kind,
        host,
        daemon_pid,
    } = serde_json::from_str(&line).unwrap();
    if kind == "lifeline" {
        let lifeline = conn.try_clone().unwrap();
        state.change(|state| state.lifelines.insert(host.socket_path.clone(), lifeline));
        let _ = send_line(&conn, json!({"snapshot_format": format}));
        let _ = io::copy(&mut reader, &mut io::sink());
        state.change(|state| state.lifelines.remove(&host.socket_path));
        return;
    }
    let mut caller = Caller {
        host,
        conn,
        selected: String::new(),
        uncommitted: Vec::new(),
    };
    for line in reader.lines().map_while(Result::ok) {
        let request: Request = serde_json::from_str(&line).unwrap();
        if let Some(socket) = claude_mod_socket(&request) {
            let terminal = request.params["session_id"].as_str().unwrap().to_string();
            let instance = Uuid::new_v4().to_string();
            clock.hold_while_mod_away(daemon_pid, &instance);
            let state = state.clone();
            thread::spawn(move || poll_as_claude_mod(&state, &socket, &terminal, &instance));
        }
        state.change(|state| {
            let answer = match state.answer(&mut caller, format, &request) {
                Ok(result) => {
                    json!({"type": "res", "id": request.id, "ok": true, "result": result})
                }
                Err((code, message)) => {
                    let error = json!({"code": code, "message": message});
                    json!({"type": "res", "id": request.id, "ok": false, "error": error})
                }
            };
            let _ = send_line(&caller.conn, answer);
            match request.method.as_str() {
                "input" => state.echo(caller.terminal(&request)),
                "shutdown" => state.end(&caller.host),
                "watch_all" => state.watching.push(Watching {
                    host: caller.host.socket_path.clone(),
                    daemon_pid,
                    request: request.id.clone(),
                    conn: caller.conn.try_clone().unwrap(),
                }),
                _ => {}
            }
        });
    }
    state.change(|state| {
        let uncommitted = |id: &str| caller.uncommitted.iter().any(|spawned| spawned == id);
        (state.hosted).retain(|id, hosted| hosted.committed || !uncommitted(id));
    });
}

/// The socket that a Claude started by the request would have attn's mod poll.
fn claude_mod_socket(request: &Request) -> Option<String> {
    let env = request.params["attempts"][0]["env"].as_array()?.iter();
    let mut named = env.filter_map(|pair| pair.as_str()?.strip_prefix("ATTN_CLAUDE_MOD_SOCKET="));
    named.next().map(String::from)
}

/// Keeps a poll open as attn's mod in Claude Code does, until the daemon goes. It takes no input.
fn poll_as_claude_mod(state: &Watched<State>, socket: &str, terminal: &str, instance: &str) {
    while let Ok(mut daemon) = UnixStream::connect(socket) {
        let request = format!(
            "GET /claude/next?terminal={terminal}&instance={instance} HTTP/1.1\r\nHost: attn\r\nConnection: close\r\n\r\n"
        );
        let mut answer = String::new();
        let _ = daemon.write_all(request.as_bytes());
        let _ = daemon.read_to_string(&mut answer);
        match answer.split(' ').nth(1) {
            None | Some("204") => {}
            Some("409") => return,
            Some(_) => {
                return state.change(|state| state.unanswered.push(format!("the mod's {answer}")));
            }
        }
    }
}

impl Caller {
    fn terminal<'a>(&'a self, request: &'a Request) -> &'a str {
        match self.selected.is_empty() {
            true => &request.session_id,
            false => &self.selected,
        }
    }
}

impl Hosted {
    /// The daemon tries a host out with a child that answers a typed line with the line and its screen's size.
    fn is_probe(&self) -> bool {
        self.params["agent"] == "probe"
    }
}

impl State {
    fn end(&mut self, host: &Host) {
        self.hosted
            .retain(|_, hosted| hosted.host != host.socket_path);
        if let Some(lifeline) = self.lifelines.get(&host.socket_path) {
            let _ = lifeline.shutdown(Shutdown::Write);
        }
    }

    fn echo(&mut self, terminal: &str) {
        let Some(hosted) = self.hosted.get_mut(terminal) else {
            return;
        };
        if !hosted.is_probe() {
            return;
        }
        while let Some(end) = hosted.typed.iter().position(|byte| *byte == b'\r') {
            let line: Vec<_> = hosted.typed.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line[..end]);
            let (cols, rows) = (&hosted.params["cols"], &hosted.params["rows"]);
            let shown = BASE64_STANDARD.encode(format!("ATTN-PROBE {line} {cols}x{rows}\r\n"));
            let output = json!({
                "type": "evt", "event": "output", "session_id": terminal, "seq": 0, "data": shown,
            });
            if let Some(attached) = &hosted.attached {
                let _ = send_line(attached, output);
            }
        }
    }

    fn answer(
        &mut self,
        caller: &mut Caller,
        format: &str,
        request: &Request,
    ) -> Result<Value, Refusal> {
        let params = &request.params;
        let named = params["session_id"].as_str();
        let named = named
            .unwrap_or_else(|| caller.terminal(request))
            .to_string();
        let named = named.as_str();
        let host = &caller.host;
        let not_found = || ("session_not_found", format!("no terminal {named}"));
        let probed = self.hosted.get(named).is_some_and(Hosted::is_probe);
        let done = json!({"ok": true});
        Ok(match request.method.as_str() {
            "hello" => {
                if params["control_token"].as_str() != Some(&host.control_token) {
                    return Err(("unauthorized", "control token mismatch".into()));
                }
                if !named.is_empty() && !self.hosted.contains_key(named) {
                    return Err(not_found());
                }
                caller.selected = named.into();
                json!({
                    "worker_version": "fake", "rpc_major": 1, "rpc_minor": 1,
                    "daemon_instance_id": host.daemon_instance_id, "session_id": named,
                    "snapshot_format": format,
                })
            }
            "host_info" => {
                let hosted = self.hosted.iter();
                let here = hosted.filter(|(_, hosted)| hosted.host == host.socket_path);
                let ids: Vec<_> = here.map(|(id, _)| id).collect();
                json!({
                    "host_pid": host.pid, "session_ids": ids, "snapshot_format": format,
                    "capabilities": ["probe_child"],
                })
            }
            "spawn" => {
                let hosted = Hosted {
                    host: host.socket_path.clone(),
                    params: params.clone(),
                    committed: false,
                    typed: Vec::new(),
                    attached: None,
                    signal: None,
                };
                self.hosted.insert(named.into(), hosted);
                let started = json!({"host_pid": host.pid, "child_pid": 0, "attempt_index": 0});
                caller.uncommitted.push(named.into());
                started
            }
            "commit" => {
                let hosted = self.hosted.get_mut(named).ok_or_else(not_found)?;
                if !hosted.committed {
                    hosted.committed = true;
                    register(host, named, &hosted.params);
                }
                done
            }
            "info" => {
                let hosted = self.hosted.get(named).ok_or_else(not_found)?;
                let params = &hosted.params;
                let mut info = json!({
                    "title": "", "running": true, "agent": params["agent"], "cwd": params["cwd"],
                    "cols": params["cols"], "rows": params["rows"], "worker_pid": host.pid,
                    "child_pid": 0, "last_seq": 0, "state": "",
                });
                if let Some(signal) = &hosted.signal {
                    info["state"] = signal.claim.clone().into();
                    info["last_signal_claim"] = signal.claim.clone().into();
                    info["last_signal_source"] = signal.source.clone().into();
                    info["last_signal_at"] = signal.at.to_string().into();
                }
                info
            }
            "health" if self.hosted.contains_key(named) => json!({"ok": true, "running": true}),
            "health" => return Err(not_found()),
            "remove" => {
                self.hosted.remove(named).ok_or_else(not_found)?;
                let _ = fs::remove_file(host.registry_dir.join(format!("{named}.json")));
                done
            }
            "attach" if probed => {
                let hosted = self.hosted.get_mut(named).ok_or_else(not_found)?;
                hosted.attached = Some(caller.conn.try_clone().unwrap());
                let (cols, rows) = (&hosted.params["cols"], &hosted.params["rows"]);
                json!({"last_seq": 0, "cols": cols, "rows": rows, "pid": 0, "running": true})
            }
            "resize" if probed => {
                let hosted = self.hosted.get_mut(named).ok_or_else(not_found)?;
                for side in ["cols", "rows"] {
                    hosted.params[side] = params[side].clone();
                }
                json!({"ok": true, "changed": true, "stream_ordered": false})
            }
            "input" => {
                let hosted = self.hosted.get_mut(named).ok_or_else(not_found)?;
                let typed = BASE64_STANDARD.decode(params["data"].as_str().unwrap_or_default());
                hosted.typed.extend(typed.unwrap());
                done
            }
            "read_text" if self.hosted.contains_key(named) => json!({
                "text": "", "prompt_expected": false, "integration_seen": false, "at_prompt": false,
                "last_block_id": 0, "prompt_block_id": 0, "last_line_id": 0, "prompts": 0,
            }),
            "detach" | "signal" | "watch" | "watch_all" | "shutdown" => done,
            method => {
                self.unanswered.push(method.into());
                return Err(("bad_request", format!("no answer to {method}")));
            }
        })
    }
}

fn register(host: &Host, terminal: &str, params: &Value) {
    let mut entry = json!({
        "version": 1, "daemon_instance_id": host.daemon_instance_id, "session_id": terminal,
        "worker_pid": host.pid, "child_pid": 0, "socket_path": host.socket_path,
        "agent": params["agent"], "cwd": params["cwd"], "started_at": Timestamp::now().to_string(),
        "control_token": host.control_token, "launch_params_recorded": true,
    });
    let launched_with = [
        "yolo_mode",
        "approval_route",
        "executable",
        "claude_executable",
        "codex_executable",
        "model",
        "effort",
        "unattended_launch",
    ];
    for name in launched_with {
        if let Some(value) = params.get(name) {
            entry[name] = value.clone();
        }
    }
    fs::create_dir_all(&host.registry_dir).unwrap();
    let path = host.registry_dir.join(format!("{terminal}.json"));
    let staged = path.with_extension("json.tmp");
    fs::write(&staged, entry.to_string()).unwrap();
    fs::rename(staged, path).unwrap();
}
