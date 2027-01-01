use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::chats::PI;
use crate::clock::{CLAUDE_MOD_POLL_HOLD, Clock, TRANSCRIPT_POLL};
use crate::door::{Door, send_line};
use crate::watched::Watched;

pub const CLAUDE: &str = "claude";
pub const PLUG: &str = "plug";

const PLUG_PLUGIN: &str = "attn-plug";
const PLUG_MANIFEST: &str = "name = \"attn-plug\"\nversion = \"0.80.10\"\nattn_api_version = 7\n\n[plugin]\nkind = \"executable\"\npath = \"attn-plug\"\n";

/// The names that a world's bin folder links to the stand-in agent. It plays the program that it was run as.
pub const PROGRAMS: [&str; 11] = [
    CLAUDE,
    "codex",
    "plug",
    "claude-agent-acp",
    "codex-acp",
    "opencode",
    "pi-acp",
    "attnx",
    "pi",
    "agy",
    "antigravity",
];

/// The test's end of the control socket that every stand-in agent of the world dials.
pub struct Agents {
    state: Arc<Watched<State>>,
    clock: Clock,
    _door: Door,
}

#[derive(Default)]
struct State {
    met: u64,
    launches: HashMap<String, VecDeque<Run>>,
    codex_servers: VecDeque<Run>,
    launching: HashSet<u64>,
    running: BTreeMap<u64, Launch>,
    chat_reads: Vec<ChatRead>,
    chat_opens: VecDeque<ChatRead>,
    chat_turns: Vec<ChatTurn>,
    claude_goes_over_to: Option<String>,
    claude_caches: Option<i64>,
    model_answers: Vec<(String, String)>,
    headless_answers: Vec<(String, VecDeque<Value>)>,
    hold_chat_turns: bool,
    held_chat_turns: VecDeque<HeldChatTurn>,
    finished: bool,
    failures: Vec<String>,
}

impl State {
    fn told_in_chats(&self) -> Vec<String> {
        let reads = self.chat_reads.iter();
        let prompts = reads.filter(|read| PROMPTS.contains(&read.method.as_str()));
        let turns = self.chat_turns.iter().map(|turn| turn.prompt.clone());
        prompts.map(|read| read.text.clone()).chain(turns).collect()
    }
}

/// What the agent of a chat read, by the stand-in's name for its kind.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ChatRead {
    method: String,
    pid: u32,
    pub text: String,
    images: Vec<String>,
    env: Vec<String>,
    servers: Vec<Value>,
    instructions: String,
    /// What the session had before a prompt, each with who said it.
    pub remembers: Vec<String>,
}

const PROMPTS: [&str; 3] = ["session/prompt", "attnx submit", "attnx submit steer"];

/// A turn that a Claude in a chat took, or a model call that the daemon made. The kit answers each at once, unless the test holds them.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ChatTurn {
    pub prompt: String,
    /// The pictures of the message, each as base64.
    pub images: Vec<String>,
    /// What attn added to the system prompt of a Claude in a chat.
    pub instructions: String,
    /// Whether the daemon asked the Claude to keep its system prompt, and nothing when it did not say.
    pub snapshot: Option<bool>,
    /// The MCP servers given to a stand-in Claude chat on initialize.
    pub mcp_servers: Value,
    /// What the session had before the prompt, each with who said it.
    pub remembers: Vec<String>,
    argv: Vec<String>,
    env: Vec<String>,
}

/// A Claude chat turn held at the stand-in agent until the test answers it.
pub struct HeldChatTurn {
    pub turn: ChatTurn,
    reply: Arc<Watched<TurnReply>>,
}

#[derive(Default)]
struct TurnReply {
    answer: Option<Value>,
    aborted: bool,
}

impl HeldChatTurn {
    pub fn answer(self, text: &str) {
        self.answer_json(json!({"text": text}));
    }

    /// Answers with any answer that a stand-in agent reads, such as the start of a compaction.
    pub fn answer_json(self, answer: Value) {
        self.reply.change(|reply| reply.answer = Some(answer));
    }
}

impl Drop for HeldChatTurn {
    fn drop(&mut self) {
        self.reply.change(|reply| {
            if reply.answer.is_none() {
                reply.aborted = true;
            }
        });
    }
}

impl ChatTurn {
    pub fn env(&self, name: &str) -> Option<&str> {
        env(&self.env, name)
    }

    /// What the program was started with after the flag.
    pub fn flag(&self, name: &str) -> Option<&str> {
        flag(&self.argv, name)
    }
}

fn env<'a>(set: &'a [String], name: &str) -> Option<&'a str> {
    let mut set = set.iter().filter_map(|entry| entry.split_once('='));
    set.find_map(|(key, value)| (key == name).then_some(value))
}

fn flag<'a>(argv: &'a [String], name: &str) -> Option<&'a str> {
    let at = argv.iter().position(|arg| arg.starts_with(name))?;
    match argv[at].strip_prefix(name)? {
        "" => argv.get(at + 1).map(String::as_str),
        joined => joined.strip_prefix('='),
    }
}

/// One start of a stand-in agent.
pub struct Run {
    launch: Launch,
    armings: u64,
    wire: Arc<Wire>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Launch {
    role: String,
    harness: String,
    pid: u32,
    argv: Vec<String>,
    env: Option<Vec<String>>,
    attn_session_id: String,
    conversation_id: String,
    polls_as_mod: bool,
    error: String,
}

/// JSON-RPC in both directions, a message a line.
struct Wire {
    out: Mutex<UnixStream>,
    calls: Watched<Calls>,
}

#[derive(Default)]
struct Calls {
    made: u64,
    answers: HashMap<u64, Value>,
    gone: bool,
}

/// Where a Claude in the folder writes the conversation.
pub struct Transcript {
    pub path: String,
    pub conversation: String,
}

impl Transcript {
    pub(crate) fn of(tool_home: &Path, cwd: &Path, conversation: &str) -> Transcript {
        let unsafe_in_name = |c: char| !c.is_ascii_alphanumeric();
        let project = cwd.to_str().unwrap().replace(unsafe_in_name, "-");
        let folder = tool_home.join(".claude/projects").join(project);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{conversation}.jsonl"));
        Transcript {
            path: path.to_str().unwrap().into(),
            conversation: conversation.into(),
        }
    }
}

impl Agents {
    pub fn listen(socket: &Path, clock: &Clock) -> Agents {
        let state = Arc::new(Watched::<State>::default());
        let (serving, stepped) = (state.clone(), clock.clone());
        Agents {
            state,
            clock: clock.clone(),
            _door: Door::open(socket, move |conn| serve(&serving, &stepped, conn)),
        }
    }

    /// The next start in the terminal. A Claude that runs attn's mod takes input once the daemon holds the mod's poll.
    pub fn launched(&self, terminal: &str) -> Run {
        let run = self.state.wait(
            |state| format!("an agent in terminal {terminal}; {:?}", state.failures),
            |state| state.launches.get_mut(terminal)?.pop_front(),
        );
        assert!(run.launch.error.is_empty(), "{:?}", run.launch);
        if run.launch.polls_as_mod {
            (self.clock).await_armed_since(CLAUDE_MOD_POLL_HOLD, run.armings);
        }
        run
    }

    /// The next start of an agent in any terminal, for a session that no tile shows.
    pub fn next_launched(&self) -> Run {
        let terminal = self.state.wait(
            |state| format!("an agent in any terminal; {:?}", state.failures),
            |state| {
                let mut waiting = state.launches.iter().filter(|(_, runs)| !runs.is_empty());
                waiting.next().map(|(terminal, _)| terminal.clone())
            },
        );
        self.launched(&terminal)
    }

    pub fn codex_server(&self) -> Run {
        let server = self.state.wait(
            |state| format!("a shared codex app-server; {:?}", state.failures),
            |state| state.codex_servers.pop_front(),
        );
        assert!(server.launch.error.is_empty(), "{:?}", server.launch);
        server
    }

    /// The instructions with which the next chat that starts or comes back is opened.
    pub fn latest_codex_server(&self, known: Run) -> Run {
        self.state
            .change(|state| state.codex_servers.drain(..).next_back().unwrap_or(known))
    }

    pub fn next_chat_instructions(&self) -> String {
        self.next_chat_open().0
    }

    /// The instructions and MCP servers with which the next chat that starts or comes back is opened.
    pub fn next_chat_open(&self) -> (String, Vec<Value>) {
        let opened = self.state.wait(
            |state| format!("a chat to open; read so far: {:?}", state.chat_reads),
            |state| state.chat_opens.pop_front(),
        );
        (opened.instructions, opened.servers)
    }

    /// Waits until the `nth` (0-indexed) ACP/stream-json read of `method` arrives and returns its text and base64 images.
    pub fn await_acp_read_nth(&self, method: &str, nth: usize) -> (String, Vec<String>) {
        self.state.wait(
            |state| format!("{method} #{nth}; read so far: {:?}", state.chat_reads),
            |state| {
                state
                    .chat_reads
                    .iter()
                    .filter(|read| read.method == method)
                    .nth(nth)
                    .map(|read| (read.text.clone(), read.images.clone()))
            },
        )
    }

    pub fn acp_read_count(&self, method: &str) -> usize {
        self.state.change(|state| {
            state
                .chat_reads
                .iter()
                .filter(|read| read.method == method)
                .count()
        })
    }

    /// Waits until the `nth` (0-indexed) Claude chat turn arrives.
    pub fn await_chat_turn_nth(&self, nth: usize) -> ChatTurn {
        self.state.wait(
            |state| format!("claude turn #{nth}; taken so far: {:?}", state.chat_turns),
            |state| state.chat_turns.get(nth).cloned(),
        )
    }

    /// Waits until the agent of a chat has read the words, as a prompt or to steer its run.
    pub fn await_chat_prompt(&self, words: &str) -> String {
        self.await_chat_read(&format!("a prompt with {words:?}"), |read| {
            PROMPTS.contains(&read.method.as_str()) && read.text.contains(words)
        })
    }

    /// How many prompts the agents of chats have read.
    pub fn chat_prompts(&self) -> usize {
        self.state.change(|state| {
            let reads = state.chat_reads.iter();
            reads
                .filter(|read| PROMPTS.contains(&read.method.as_str()))
                .count()
        })
    }

    /// How many turns the stand-in Claude chats have taken.
    pub fn chat_turns(&self) -> usize {
        self.state.change(|state| state.chat_turns.len())
    }

    /// Everything that the agents of chats have been told, in order, once one was told something with the words.
    pub fn told_in_chats_once(&self, words: &str) -> Vec<String> {
        self.state.wait(
            |state| {
                format!(
                    "a chat's agent to be told {words:?}; told so far: {:?}",
                    state.told_in_chats()
                )
            },
            |state| {
                let told = state.told_in_chats();
                told.iter().any(|told| told.contains(words)).then_some(told)
            },
        )
    }

    pub fn await_attnx_with(&self, method: &str, variable: &str) {
        self.await_chat_read(&format!("{method} with {variable}"), |read| {
            read.method == method && read.env.iter().any(|set| set == variable)
        });
    }

    pub fn await_chat_turn(&self, words: &str) -> ChatTurn {
        self.state.wait(
            |state| {
                format!(
                    "a turn with {words:?}; taken so far: {:?}",
                    state.chat_turns
                )
            },
            |state| {
                let mut turns = state.chat_turns.iter();
                turns.find(|turn| turn.prompt.contains(words)).cloned()
            },
        )
    }

    /// Waits until an attnx has refused to open a session that it does not hold.
    pub fn await_refused_open(&self) {
        self.await_chat_read("a refused open", |read| read.method == "attnx open refused");
    }

    /// The Claude chat that answers next runs the model from then on, though nobody asked it to.
    pub fn claude_goes_over_to(&self, model: &str) {
        self.state
            .change(|state| state.claude_goes_over_to = Some(model.into()));
    }

    /// The next turn of a Claude chat ends with that many tokens in a prompt cache that holds for an hour.
    pub fn claude_caches(&self, tokens: i64) {
        self.state
            .change(|state| state.claude_caches = Some(tokens));
    }

    /// What the model answers from then on when a prompt has the words.
    pub fn model_answers(&self, words: &str, answer: &str) {
        self.state
            .change(|state| state.model_answers.push((words.into(), answer.into())));
    }

    /// Queued raw headless answers for prompts containing `words`, consumed in order.
    pub fn claude_answers_json(&self, words: &str, answers: Vec<Value>) {
        self.state.change(|state| {
            state
                .headless_answers
                .push((words.into(), answers.into_iter().collect()));
        });
    }

    pub fn await_no_agents_running(&self) {
        self.state.wait(
            |state| {
                format!(
                    "all stand-in agents to exit (running={}, launching={})",
                    state.running.len(),
                    state.launching.len()
                )
            },
            |state| (state.running.is_empty() && state.launching.is_empty()).then_some(()),
        );
    }

    pub fn kill_latest_attnx(&self) {
        let pid = self.state.wait(
            |state| format!("an attnx open pid; read so far: {:?}", state.chat_reads),
            |state| {
                state
                    .chat_reads
                    .iter()
                    .rev()
                    .find(|read| read.method == "attnx open" && read.pid != 0)
                    .map(|read| read.pid)
            },
        );
        let status = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status()
            .expect("kill stand-in attnx");
        assert!(status.success(), "kill -9 {pid}: {status}");
    }

    fn await_chat_read(&self, what: &str, matches: impl Fn(&ChatRead) -> bool) -> String {
        self.state.wait(
            |state| format!("{what}; read so far: {:?}", state.chat_reads),
            |state| {
                let found = state.chat_reads.iter().find(|read| matches(read));
                found.map(|read| read.text.clone())
            },
        )
    }

    /// Waits until the agent of a chat has read that it shall open a session.
    pub fn await_new_session(&self) {
        self.await_chat_read("a new session", |read| read.method == "session/new");
    }

    /// Waits until the agent of a chat has read that it shall end its turn.
    pub fn await_cancel(&self) {
        self.await_chat_read("a cancel", |read| read.method == "session/cancel");
    }

    pub fn last_chat_prompt(&self) -> ChatRead {
        let is_prompt = |read: &&ChatRead| PROMPTS.contains(&read.method.as_str());
        let last = |state: &mut State| state.chat_reads.iter().rev().find(is_prompt).cloned();
        self.state.change(last).expect("a prompt")
    }

    /// Holds every Claude chat turn until the test takes it with [`Agents::next_chat_turn`] and answers it.
    pub fn hold_chat_turns(&self) {
        self.state.change(|state| state.hold_chat_turns = true);
    }

    pub fn next_chat_turn(&self) -> HeldChatTurn {
        self.state.wait(
            |state| {
                let prompts: Vec<_> = state.chat_turns.iter().map(|t| &t.prompt).collect();
                format!("a held chat turn; taken so far: {prompts:?}")
            },
            |state| state.held_chat_turns.pop_front(),
        )
    }

    /// Ends the held turns that the test never took, so that their agents can exit. Each is a failure of the test.
    pub fn abort_held_turns(&self) {
        self.state.change(|state| {
            state.finished = true;
            for held in state.held_chat_turns.drain(..) {
                let prompt = &held.turn.prompt;
                let failure = format!("the test never took the chat turn {prompt:?}");
                state.failures.push(failure);
            }
        });
    }

    /// Waits until each agent that boots has reported its launch. No other boots after the call.
    pub fn finish_launches(&self) {
        self.abort_held_turns();
        self.state.wait(
            |state| format!("{} agents to end their launch", state.launching.len()),
            |state| state.launching.is_empty().then_some(()),
        );
    }

    pub fn await_gone(&self) {
        let failures = self.state.wait(
            |state| format!("the end of {:?}", state.running),
            |state| state.running.is_empty().then(|| state.failures.clone()),
        );
        assert!(failures.is_empty(), "stand-in agents: {failures:?}");
    }
}

impl Run {
    /// The text that a Claude was started with beside its own system prompt.
    pub fn instructions(&self) -> String {
        let mut argv = self.launch.argv.iter();
        argv.find(|arg| *arg == "--append-system-prompt");
        argv.next().expect("--append-system-prompt").clone()
    }

    /// What the program was started with after the flag.
    pub fn flag(&self, name: &str) -> Option<&str> {
        flag(&self.launch.argv, name)
    }

    /// An environment variable the program was started with.
    pub fn env(&self, name: &str) -> Option<&str> {
        env(self.launch.env.as_deref()?, name)
    }

    pub fn conversation_id(&self) -> &str {
        &self.launch.conversation_id
    }

    /// The developer messages that a shared Codex would send the model with the conversation's next prompt.
    pub fn developer_texts(&self, conversation: &str) -> Vec<String> {
        let texts = self
            .wire
            .call("developer_texts", &json!({"threadId": conversation}));
        serde_json::from_value(texts).unwrap()
    }

    /// Returns once the shared Codex has archived the conversation.
    pub fn await_archived(&self, conversation: &str) {
        self.wire
            .call("await_archived", &json!({"threadId": conversation}));
    }

    /// The next prompt that the agent took.
    pub fn prompted(&self) -> String {
        let prompted = self.wire.call("prompted", &json!({}));
        prompted["text"].as_str().unwrap().into()
    }

    /// The next prompt that the agent took, with the conversation it ran in.
    pub fn prompted_conversation(&self) -> (String, String) {
        let prompted = self.wire.call("prompted", &json!({}));
        (
            prompted["text"].as_str().unwrap().into(),
            prompted["conversation_id"].as_str().unwrap().into(),
        )
    }

    pub fn exit(&self, code: i32) {
        let exit = json!({"jsonrpc": "2.0", "method": "exit", "params": {"code": code}});
        self.wire.send(&exit);
    }

    pub fn reply(&self, text: &str) {
        self.wire.call("reply", &json!({"text": text}));
    }

    pub fn halt(&self) {
        self.wire.call("halt", &json!({}));
    }

    /// Ends the turn with the text while no daemon runs to hear of it.
    pub fn reply_unheard(&self, text: &str) {
        self.wire.call("reply_unheard", &json!({"text": text}));
    }

    pub fn reply_thread_unheard(&self, thread_id: &str, text: &str) {
        self.wire.call(
            "reply_unheard",
            &json!({"threadId": thread_id, "text": text}),
        );
    }

    pub fn reply_leaving_background_work(&self, text: &str, task: &str) {
        self.wire.call(
            "reply_leaving_background_work",
            &json!({"text": text, "task": task}),
        );
    }
}

impl Wire {
    fn send(&self, message: &Value) {
        let _ = send_line(&self.out.lock(), message);
    }

    fn call(&self, method: &str, params: &Value) -> Value {
        let id = self.calls.change(|calls| {
            calls.made += 1;
            calls.made
        });
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut answer = self.calls.wait(
            |_| format!("the agent's answer to {method}"),
            |calls| {
                let answer = calls.answers.remove(&id);
                assert!(
                    answer.is_some() || !calls.gone,
                    "the agent left before {method}"
                );
                answer
            },
        );
        assert!(answer["error"].is_null(), "{method}: {}", answer["error"]);
        answer["result"].take()
    }

    fn await_gone(&self) {
        self.calls.wait(
            |_| "the agent's end".into(),
            |calls| calls.gone.then_some(()),
        );
    }
}

fn serve(state: &Arc<Watched<State>>, clock: &Clock, conn: UnixStream) {
    let lines = BufReader::new(conn.try_clone().unwrap()).lines();
    let wire = Arc::new(Wire {
        out: Mutex::new(conn),
        calls: Watched::default(),
    });
    let id = state.change(|state| {
        state.met += 1;
        state.met
    });
    for line in lines.map_while(Result::ok) {
        let mut message: Value = serde_json::from_str(&line).unwrap();
        if let Some(method) = message["method"].as_str().map(String::from) {
            let (state, clock, wire) = (state.clone(), clock.clone(), wire.clone());
            thread::spawn(move || {
                let params = message["params"].take();
                let answer = match answer(&state, &clock, &wire, id, &method, params) {
                    Ok(result) => json!({"jsonrpc": "2.0", "id": message["id"], "result": result}),
                    Err(err) => {
                        let error = json!({"code": -32603, "message": err});
                        json!({"jsonrpc": "2.0", "id": message["id"], "error": error})
                    }
                };
                if !message["id"].is_null() {
                    wire.send(&answer);
                }
            });
        } else if let Some(answered) = message["id"].as_u64() {
            wire.calls
                .change(|calls| calls.answers.insert(answered, message));
        }
    }
    wire.calls.change(|calls| calls.gone = true);
    state.change(|state| {
        state.launching.remove(&id);
        state.running.remove(&id);
    });
}

fn answer(
    state: &Watched<State>,
    clock: &Clock,
    wire: &Arc<Wire>,
    id: u64,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    match method {
        "booting" | "resumed" => {
            let boots = state.change(|state| !state.finished && state.launching.insert(id));
            if !boots {
                wire.await_gone();
                return Err("the test has ended".into());
            }
        }
        "launched" => {
            let launch: Launch = serde_json::from_value(params).map_err(|err| err.to_string())?;
            let armings = clock.armings();
            state.change(|state| {
                state.running.insert(id, launch.clone());
                state.launching.remove(&id);
                if !launch.error.is_empty() {
                    state.failures.push(format!("{launch:?}"));
                }
                if launch.role == "agent" {
                    let terminal = launch.attn_session_id.clone();
                    let run = Run {
                        launch,
                        armings,
                        wire: wire.clone(),
                    };
                    state.launches.entry(terminal).or_default().push_back(run);
                } else if launch.role == "codex-server" {
                    state.codex_servers.push_back(Run {
                        launch,
                        armings,
                        wire: wire.clone(),
                    });
                }
            });
        }
        "parked" => state.change(|state| {
            state.launching.remove(&id);
        }),
        "transcript_written" => clock.fire(TRANSCRIPT_POLL),
        "world_time" => return Ok(clock.wall().to_string().into()),
        "acp_read" => {
            let read: ChatRead = serde_json::from_value(params).map_err(|err| err.to_string())?;
            let opens = ["session/new", "session/resume", "session/load"];
            state.change(|state| {
                if opens.contains(&read.method.as_str()) {
                    state.chat_opens.push_back(read.clone());
                }
                state.chat_reads.push(read);
            });
        }
        "headless" => {
            let turn: ChatTurn = serde_json::from_value(params).map_err(|err| err.to_string())?;
            let held = state.change(|state| {
                if !state.hold_chat_turns {
                    return Ok(None);
                }
                if state.finished {
                    return Err("the test has ended".to_string());
                }
                let reply = Arc::new(Watched::<TurnReply>::default());
                state.chat_turns.push(turn.clone());
                state.held_chat_turns.push_back(HeldChatTurn {
                    turn: turn.clone(),
                    reply: reply.clone(),
                });
                Ok(Some(reply))
            })?;
            if let Some(reply) = held {
                return reply.wait(
                    |_| format!("the test to answer a held chat turn: {:?}", turn.prompt),
                    |reply| {
                        if let Some(answer) = reply.answer.take() {
                            Some(Ok(answer))
                        } else if reply.aborted {
                            Some(Err("the test ended before answering the turn".to_string()))
                        } else {
                            None
                        }
                    },
                );
            }
            let prompt = turn.prompt.clone();
            let reply = state.change(|state| {
                let queued = state
                    .headless_answers
                    .iter_mut()
                    .find(|(words, answers)| turn.prompt.contains(words) && !answers.is_empty())
                    .and_then(|(_, answers)| answers.pop_front());
                if let Some(mut reply) = queued {
                    if let Some(goes) = state.claude_goes_over_to.take()
                        && let Some(obj) = reply.as_object_mut()
                    {
                        obj.insert("goes_over_to".into(), goes.into());
                    }
                    state.chat_turns.push(turn);
                    return reply;
                }
                let mut answers = state.model_answers.iter();
                let answer = answers.find(|(words, _)| turn.prompt.contains(words));
                let answer = match answer {
                    Some((_, answer)) => answer.clone(),
                    None => format!("done: {}", turn.prompt),
                };
                state.chat_turns.push(turn);
                let goes = state.claude_goes_over_to.take().unwrap_or_default();
                let cached = state.claude_caches.take();
                let holds = cached.map_or(Duration::ZERO, |_| Duration::from_hours(1));
                json!({
                    "text": answer,
                    "goes_over_to": goes,
                    "used": cached.unwrap_or_default(),
                    "cache_ttl": holds.as_nanos() as u64,
                })
            });
            if prompt == "hold on" {
                wire.await_gone();
                return Ok(json!({"text": "held, then done"}));
            }
            if let Some(fifo) = prompt.strip_prefix("gate ") {
                let _ = fs::File::open(fifo);
            } else if let Some(fifo) = prompt.strip_prefix("fail ") {
                let _ = fs::File::open(fifo);
                return Ok(json!({"text": "", "failure": "overloaded"}));
            }
            return Ok(reply);
        }
        "exiting" | "compacted" | "model_discovery" => {}
        _ => {
            let failure = format!("{method} {params}");
            state.change(|state| state.failures.push(failure.clone()));
            return Err(failure);
        }
    }
    Ok(json!({}))
}

/// Links the stand-in agent under each of its names. A start of one that is not among the harnesses fails the test.
pub fn install(bin: &Path, program: &Path, attn: Option<&Path>, harnesses: &[&str], dirs: &Dirs) {
    let config = json!({
        "control": dirs.control,
        "bin": bin,
        "tool_home": dirs.tool_home,
        "codex_home": dirs.tool_home.join(".codex"),
        "harnesses": harnesses,
    });
    fs::write(bin.join("fakeagent.json"), config.to_string()).unwrap();
    let link = |to: &Path, name: &str| std::os::unix::fs::symlink(to, bin.join(name)).unwrap();
    link(attn.unwrap_or(program), "attn");
    for name in PROGRAMS {
        link(program, name);
    }
    if harnesses.contains(&PI) {
        link(&node_behind_any_version_manager(), "node");
    }
    if harnesses.contains(&PLUG) {
        let plugin = bin.parent().unwrap().join("plugins").join(PLUG_PLUGIN);
        fs::create_dir_all(&plugin).unwrap();
        std::os::unix::fs::symlink(program, plugin.join(PLUG_PLUGIN)).unwrap();
        fs::write(plugin.join("fakeagent.json"), config.to_string()).unwrap();
        fs::write(plugin.join("attn-plugin.toml"), PLUG_MANIFEST).unwrap();
    }
    let trusted = |folder: &PathBuf| {
        let folder = folder.to_str().unwrap().to_string();
        (folder, json!({"hasTrustDialogAccepted": true}))
    };
    let projects: serde_json::Map<_, _> = dirs.trusted.iter().map(trusted).collect();
    let claude = json!({"projects": projects}).to_string();
    fs::write(dirs.tool_home.join(".claude.json"), claude).unwrap();
}

fn node_behind_any_version_manager() -> PathBuf {
    let asked = Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .expect("the stand-in Pi needs Node.js on PATH");
    assert!(asked.status.success(), "{asked:?}");
    PathBuf::from(String::from_utf8(asked.stdout).unwrap().trim_end())
}

pub struct Dirs {
    pub control: PathBuf,
    pub tool_home: PathBuf,
    pub trusted: Vec<PathBuf>,
}
