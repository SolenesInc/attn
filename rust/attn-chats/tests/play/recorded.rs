//! Plays what a program said in a recording. What attn sent then becomes an order to the daemon, and the ids that attn
//! chose then become the ones that it chose now.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::Stage;
use super::storm::Storm;

/// One moment of a recording.
#[derive(Clone, Debug)]
enum Cue {
    /// attn asked the program something: what it asked, and under which id.
    Asked(String, String),
    /// attn sent what a person typed, under this id.
    Sent(String, String),
    /// The next message that a person sends takes the chat back to the message of this input.
    GoesBack(String),
    /// The next message that a person sends goes on from the message of this input.
    GoesOn(String),
    Interrupted,
    /// attn answered a call that waited.
    Decided(&'static str),
    Said(String),
    Exited(i32),
    InputEnded,
    /// What a person or the daemon does, in a scene that was written by hand.
    Does(Value),
    /// The program's answer to the newest question of this kind.
    Answers(Value),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Speaks {
    StreamJson,
    Acp,
}

fn recordings() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/recordings")
}

/// What Claude Code said: a recording of the Agent SDK corpus in internal/sdkparity, or a scene.
pub fn claude(name: &str) -> PathBuf {
    recordings().join("claude").join(format!("{name}.jsonl"))
}

/// What a program that speaks ACP said: a journal of internal/fakeagent, or a scene.
pub fn acp(name: &str) -> PathBuf {
    recordings().join("acp").join(format!("{name}.journal"))
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => {
            let texts = blocks.iter().filter_map(|block| block["text"].as_str());
            texts.collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    }
}

fn text(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), Into::into)
}

fn stream_json(event: &Value) -> Option<Cue> {
    let line = &event["line"];
    Some(match event["dir"].as_str()? {
        "in" => match line["type"].as_str()? {
            "control_request" if line["request"]["subtype"] == "interrupt" => Cue::Interrupted,
            "control_request" => {
                let kind = text(&line["request"]["subtype"]);
                Cue::Asked(kind, text(&line["request_id"]))
            }
            "control_response" => match &line["response"]["response"]["behavior"] {
                allow if allow == "allow" => Cue::Decided("now"),
                _ => Cue::Decided("refuse"),
            },
            "user" => {
                let id = line["uuid"].as_str().unwrap_or_default();
                Cue::Sent(text_of(&line["message"]["content"]), id.into())
            }
            _ => return None,
        },
        "out" => Cue::Said(match line {
            Value::String(raw) => raw.clone(),
            line => line.to_string(),
        }),
        "exit" => Cue::Exited(
            event["code"]
                .as_i64()
                .or(line["code"].as_i64())
                .unwrap_or(0) as i32,
        ),
        "stdin_end" => Cue::InputEnded,
        "does" => Cue::Does(event["does"].clone()),
        "answers" => Cue::Answers(event.clone()),
        "goes_back" => Cue::GoesBack(text(&event["to"])),
        "goes_on" => Cue::GoesOn(text(&event["from"])),
        _ => return None,
    })
}

fn json_rpc(line: &str) -> Option<Cue> {
    let (direction, rest) = line.split_once(' ')?;
    let said = &rest[rest.find('{')?..];
    let message: Value = serde_json::from_str(said).ok()?;
    let id = message["id"].to_string();
    match (direction, message["method"].as_str()) {
        ("!", _) if message["does"].is_object() => Some(Cue::Does(message["does"].clone())),
        ("!", _) if message["goes_back"].is_string() => {
            Some(Cue::GoesBack(text(&message["goes_back"])))
        }
        ("!", _) if message["goes_on"].is_string() => Some(Cue::GoesOn(text(&message["goes_on"]))),
        ("!", _) => Some(Cue::Answers(message)),
        ("<", _) => Some(Cue::Said(said.into())),
        (">", Some("session/prompt")) => Some(Cue::Sent(text_of(&message["params"]["prompt"]), id)),
        (">", Some("session/cancel")) => Some(Cue::Interrupted),
        (">", Some(method)) => Some(Cue::Asked(method.into(), id)),
        (">", None) => {
            let picked = message["result"]["outcome"]["optionId"].to_string();
            Some(Cue::Decided(match picked.contains("allow") {
                true => "now",
                false => "refuse",
            }))
        }
        _ => None,
    }
}

fn cues(path: &Path) -> (Speaks, VecDeque<Cue>) {
    let text = String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned();
    if path.extension().is_some_and(|kind| kind == "journal") {
        return (Speaks::Acp, text.lines().filter_map(json_rpc).collect());
    }
    let events = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok());
    let cues = events
        .filter_map(|event: Value| stream_json(&event))
        .collect();
    (Speaks::StreamJson, cues)
}

/// What attn asked in the recording, and what it asks now, by kind and in order.
struct Ids {
    speaks: Speaks,
    then: HashMap<String, Vec<String>>,
    now: HashMap<String, Vec<String>>,
    answered: HashSet<String>,
}

const PROMPT: &str = "session/prompt";

impl Ids {
    /// A new program is asked everything anew.
    fn clear(&mut self) {
        self.now.clear();
        self.answered.clear();
        self.then.clear();
    }

    fn note(&mut self, reads: Vec<Value>) {
        for line in reads {
            let (kind, id) = match (self.speaks, line["type"].as_str()) {
                (Speaks::Acp, _) if line["method"].is_string() && !line["id"].is_null() => {
                    (text(&line["method"]), line["id"].to_string())
                }
                (Speaks::StreamJson, Some("control_request")) => {
                    (text(&line["request"]["subtype"]), text(&line["request_id"]))
                }
                (Speaks::StreamJson, Some("user")) => (PROMPT.into(), text(&line["uuid"])),
                _ => continue,
            };
            self.now.entry(kind).or_default().push(id);
        }
    }

    fn pairs(&self) -> impl Iterator<Item = (&String, &String)> {
        self.then.iter().flat_map(|(kind, then)| {
            let now = self.now.get(kind).map_or(&[][..], Vec::as_slice);
            then.iter().zip(now)
        })
    }

    /// The line with the ids of now, or None when it answers what attn did not ask now.
    fn now(&mut self, line: &str) -> Option<String> {
        if self.speaks == Speaks::StreamJson {
            let known = self
                .pairs()
                .filter(|(then, now)| then.len() > 6 && now.len() > 6);
            return Some(known.fold(line.into(), |line, (then, now)| line.replace(then, now)));
        }
        let mut message: Value = serde_json::from_str(line).ok()?;
        if message["method"].is_string() {
            return Some(line.into());
        }
        let then = message["id"].to_string();
        let now = self.pairs().find(|(id, _)| **id == then)?.1.clone();
        if !self.answered.insert(now.clone()) {
            return None;
        }
        message["id"] = serde_json::from_str(&now).unwrap();
        Some(message.to_string())
    }

    /// Answers to what attn asks now and did not ask in the recording.
    fn extra(&mut self) -> Vec<String> {
        let mut new = Vec::new();
        for (kind, now) in &self.now {
            let then = self.then.get(kind).map_or(0, Vec::len);
            for (nth, id) in now.iter().enumerate().skip(then) {
                if (self.speaks == Speaks::Acp || kind != PROMPT)
                    && self.answered.insert(id.clone())
                {
                    new.push((kind.clone(), nth, id.clone()));
                }
            }
        }
        new.sort();
        new.iter()
            .map(|(kind, _, id)| self.answer(id, kind))
            .collect()
    }

    /// The answer to the newest question of this kind. The harnesses do not all ask what a scene answers.
    fn newest(&mut self, kind: &str, how: &Value) -> Option<String> {
        let mut asked = self.now.get(kind)?.iter().rev();
        let id = asked.find(|id| !self.answered.contains(*id))?.clone();
        self.answered.insert(id.clone());
        if self.speaks == Speaks::StreamJson {
            let mut response = how["response"].clone();
            response["request_id"] = id.into();
            return Some(json!({"type": "control_response", "response": response}).to_string());
        }
        let id: Value = serde_json::from_str(&id).unwrap();
        let mut message = json!({"jsonrpc": "2.0", "id": id});
        super::merge(&mut message, &how["response"]);
        Some(message.to_string())
    }

    fn answer(&self, id: &str, kind: &str) -> String {
        if self.speaks == Speaks::StreamJson {
            let response = json!({"subtype": "success", "request_id": id, "response": {}});
            return json!({"type": "control_response", "response": response}).to_string();
        }
        let id: Value = serde_json::from_str(id).unwrap();
        let result = match kind {
            "initialize" => {
                json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}})
            }
            "session/new" => json!({"sessionId": "made-up"}),
            PROMPT => json!({"stopReason": "end_turn"}),
            "session/load" | "session/resume" | "session/set_model" | "session/set_mode" => {
                json!({})
            }
            _ => {
                let error = json!({"code": -32601, "message": "Method not found"});
                return json!({"jsonrpc": "2.0", "id": id, "error": error}).to_string();
            }
        };
        json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string()
    }
}

async fn does(stage: &mut Stage, what: &Value) {
    if let Some(by) = what["advance"].as_u64() {
        return stage.advance(Duration::from_secs(by)).await;
    }
    if let Some(key) = what["set"].as_str() {
        return stage.set(key, what["to"].as_str().unwrap()).await;
    }
    if what["put"].is_object() {
        return stage.put(what["put"].clone()).await;
    }
    if let Some(code) = what["exit"].as_i64() {
        return stage.exit(code as i32, "").await;
    }
    if what["restart"] == true {
        return stage.restart().await;
    }
    if let Some(state) = what["restartWith"].as_str() {
        return stage.restart_with(state).await;
    }
    if what["follow"] == true {
        return stage.follow().await;
    }
    if let Some(times) = what["times"].as_u64() {
        let mut order = what.clone();
        order["text"] = what["text"].as_str().unwrap().repeat(times as usize).into();
        order.as_object_mut().unwrap().remove("times");
        stage.order(order).await;
        return;
    }
    let Some(kind) = what["pages"].as_str() else {
        stage.order(what.clone()).await;
        return;
    };
    let mut order = json!({"do": kind, "limit": what["limit"], "forward": what["forward"]});
    loop {
        let page = stage.order(order.clone()).await;
        let (next, is_last) = match what["forward"] == true {
            true => ("NextCursor", "AtEnd"),
            false => ("BeforeCursor", "AtStart"),
        };
        if page[is_last] != false {
            return;
        }
        order["cursor"] = page[next].clone();
    }
}

/// Answers what the recorded program was not asked, until nothing is asked. A refused setting is asked again by each
/// new daemon, so with a restart after each step this answers once.
async fn answer(stage: &mut Stage, ids: &mut Ids) {
    loop {
        ids.note(stage.new_reads());
        let extra = ids.extra();
        if extra.is_empty() || !stage.runs() {
            return;
        }
        for line in extra {
            stage.write(&line).await;
        }
        if stage.restarts {
            return;
        }
    }
}

pub async fn play(stage: &mut Stage, path: &Path, mut storm: Option<Storm>) {
    let (speaks, mut cues) = cues(path);
    let mut ids = Ids {
        speaks,
        then: HashMap::new(),
        now: HashMap::new(),
        answered: HashSet::new(),
    };
    let mut inputs = 0;
    let mut early = 0;
    let mut programs = 0;
    let mut goes: Option<(&str, String)> = None;
    if let Some(Cue::Does(what)) = cues.front()
        && what["put"].is_object()
    {
        stage.change_world(&what["put"]);
        cues.pop_front();
    }
    stage.start().await;
    stage
        .order(json!({"do": "launch", "reason": "start"}))
        .await;
    while let Some(cue) = cues.pop_front() {
        if storm.as_mut().is_some_and(Storm::is_over) {
            break;
        }
        if stage.started() != programs {
            programs = stage.started();
            if programs > 1 {
                ids.clear();
            }
        }
        match cue {
            Cue::Asked(kind, id) => {
                ids.then.entry(kind).or_default().push(id);
                if !stage.runs() {
                    let next = cues.iter().find_map(|next| match next {
                        Cue::Sent(text, _) => Some(text.clone()),
                        _ => None,
                    });
                    if let Some(text) = next {
                        inputs += 1;
                        early += 1;
                        deliver(stage, inputs, &text, None).await;
                    }
                }
                continue;
            }
            Cue::Interrupted => {
                stage
                    .order(json!({"do": "interrupt", "request": format!("stop-{inputs}")}))
                    .await;
            }
            Cue::Decided(choice) => {
                for call in stage.cards() {
                    stage
                        .order(json!({"do": "approve", "call": call, "choice": choice}))
                        .await;
                }
            }
            Cue::GoesBack(to) => goes = Some(("backTo", to)),
            Cue::GoesOn(from) => goes = Some(("place", from)),
            Cue::Sent(text, id) => {
                if early > 0 {
                    early -= 1;
                } else {
                    inputs += 1;
                    deliver(stage, inputs, &text, goes.as_ref()).await;
                }
                if goes.take().is_some() {
                    programs = stage.started();
                    ids.clear();
                }
                ids.then.entry(PROMPT.into()).or_default().push(id);
            }
            Cue::Said(line) => {
                answer(stage, &mut ids).await;
                let is_noise = |line: &str| line.contains(r#""type":"keep_alive""#);
                let mut said: Vec<String> = ids.now(&line).into_iter().collect();
                while is_noise(&line)
                    && matches!(cues.front(), Some(Cue::Said(next)) if is_noise(next))
                {
                    let Some(Cue::Said(next)) = cues.pop_front() else {
                        break;
                    };
                    said.push(next);
                }
                if !said.is_empty() && stage.runs() {
                    let said = said.join("\n");
                    match &mut storm {
                        Some(storm) => storm.say(stage, &said).await,
                        None => stage.write(&said).await,
                    }
                }
            }
            Cue::Exited(code) => {
                if stage.runs() {
                    stage.exit(code, "").await;
                }
            }
            Cue::Does(what) => does(stage, &what).await,
            Cue::Answers(how) => {
                ids.note(stage.new_reads());
                if let Some(line) = ids.newest(how["answers"].as_str().unwrap(), &how) {
                    stage.write(&line).await;
                }
            }
            Cue::InputEnded => {
                stage.order(json!({"do": "rows"})).await;
            }
        }
        if let Some(storm) = &mut storm {
            storm.blow(stage).await;
        }
    }
    answer(stage, &mut ids).await;
    stage.order(json!({"do": "timeline"})).await;
    stage.order(json!({"do": "page", "limit": 50})).await;
    stage.order(json!({"do": "lastReply", "limit": 4000})).await;
}

async fn deliver(stage: &mut Stage, n: usize, text: &str, goes: Option<&(&str, String)>) {
    let mut order = json!({"do": "deliver", "input": format!("input-{n}"), "text": text});
    if let Some((how, to)) = goes {
        order[*how] = to.as_str().into();
    }
    stage.order(order).await;
}
