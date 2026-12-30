//! attnx serve as a play sees it: it answers what attn sends in the order of internal/fakeagent/attnx.go, and a seed picks
//! what its model does.

use serde_json::{Value, json};

use super::Stage;
use super::storm::Storm;

const STEPS: usize = 70;

struct Message {
    request: String,
    text: String,
    steers: bool,
    compacts: bool,
}

/// The session and the process that serves it.
#[derive(Default)]
pub struct Attnx {
    last: i64,
    items: Vec<(i64, String, Value)>,
    queue: Vec<Message>,
    taken: Vec<(String, &'static str)>,
    background: Vec<String>,
    working: bool,
    compacting: Option<String>,
    call: Option<(String, Value)>,
    free: Vec<String>,
    is_lost: bool,
    said: usize,
    out: Vec<Value>,
}

impl Attnx {
    fn say(&mut self, kind: &str, mut fields: Value) {
        fields["type"] = kind.into();
        self.out.push(fields);
    }

    fn commit(&mut self, items: Vec<(String, Value)>) {
        self.last += 1;
        for (id, item) in items {
            self.items.retain(|(_, known, _)| *known != id);
            self.items.push((self.last, id.clone(), item.clone()));
            self.say("item", json!({"id": id, "item": item}));
        }
        self.say("position", json!({"after": self.last}));
    }

    fn next_id(&self) -> String {
        (self.last + 1).to_string()
    }

    /// Answers the line. False ends the process.
    pub(super) fn hears(&mut self, line: &Value) -> bool {
        match line["type"].as_str().unwrap_or_default() {
            "open" => return self.open(line),
            "configure" => self.set_up(line),
            "submit" | "compact" => self.take(line),
            "decide" => self.decided(line),
            "withdraw" => {
                let request = line["request"].as_str().unwrap();
                let waits = self
                    .queue
                    .iter()
                    .position(|message| message.request == request);
                if let Some(at) = waits {
                    self.queue.remove(at);
                    self.became(request, "unanswered");
                }
                let status = self.status(request).unwrap_or_default();
                self.say("submission", json!({"request": request, "status": status}));
            }
            "stop" => {
                if self.working {
                    self.returns("aborted", "");
                    self.end("aborted");
                } else {
                    for message in std::mem::take(&mut self.queue) {
                        self.became(&message.request, "unanswered");
                        self.say(
                            "submission",
                            json!({"request": message.request, "status": "unanswered", "reason": "aborted"}),
                        );
                    }
                }
            }
            _ => {}
        }
        true
    }

    fn set_up(&mut self, line: &Value) {
        let free = line["setup"]["freeTools"].as_array().unwrap();
        self.free = free
            .iter()
            .map(|tool| tool.as_str().unwrap().into())
            .collect();
    }

    fn open(&mut self, line: &Value) -> bool {
        let after = line["after"].as_i64().unwrap_or_default();
        if after > self.last || self.is_lost {
            self.is_lost = false;
            self.say("lost", json!({"after": after}));
            let why = format!("the session does not hold position {after}");
            self.say("refused", json!({"why": why}));
            *self = Attnx {
                out: std::mem::take(&mut self.out),
                ..Attnx::default()
            };
            return false;
        }
        self.set_up(line);
        self.say("opened", json!({"protocol": 1, "models": offers()}));
        self.say("skills", json!({"skills": default_skills()}));
        for (at, id, item) in self.items.clone() {
            if at > after {
                self.say("item", json!({"id": id, "item": item}));
            }
        }
        if self.last > after {
            self.say("position", json!({"after": self.last}));
        }
        if self.working {
            self.say("answer", json!({"answer": self.last + 1, "texts": 0}));
            let error = "The process ended while the model answered.";
            self.say(
                "status",
                json!({"working": true, "retry": {"at": 0, "error": error}}),
            );
        }
        self.say("status", json!({"working": self.working}));
        self.say("background", json!({"calls": self.background}));
        true
    }

    fn status(&self, request: &str) -> Option<&'static str> {
        let of_request = self.taken.iter().rev().find(|(taken, _)| taken == request);
        of_request.map(|(_, status)| *status)
    }

    fn became(&mut self, request: &str, status: &'static str) {
        self.taken.push((request.into(), status));
    }

    fn take(&mut self, line: &Value) {
        let request = line["request"].as_str().unwrap().to_string();
        if let Some(status) = self.status(&request) {
            return self.say("submission", json!({"request": request, "status": status}));
        }
        let texts = line["content"].as_array().into_iter().flatten();
        let text = texts
            .filter_map(|part| part["text"].as_str())
            .collect::<String>();
        self.became(&request, "queued");
        self.queue.push(Message {
            request: request.clone(),
            text,
            steers: line["mode"] == "steer",
            compacts: line["type"] == "compact",
        });
        if self.working {
            return self.say(
                "submission",
                json!({"request": request, "status": "queued"}),
            );
        }
        self.place();
    }

    /// Goes on with the message whose turn it is.
    fn place(&mut self) {
        let next = self
            .queue
            .iter()
            .position(|message| message.steers)
            .unwrap_or(0);
        let message = self.queue.remove(next);
        self.became(&message.request, "placed");
        let entry = self.last + 1;
        self.say(
            "submission",
            json!({"request": message.request, "status": "placed", "entry": entry}),
        );
        let user =
            json!({"kind": "user", "request": message.request, "text": message.text, "images": 0});
        match message.compacts {
            true => {
                self.commit(Vec::new());
                self.compacts("manual");
            }
            false => self.commit(vec![(entry.to_string(), user)]),
        }
        if !self.working {
            self.working = true;
            self.say("status", json!({"working": true}));
        }
    }

    fn compacts(&mut self, reason: &str) {
        let id = self.next_id();
        self.say(
            "item",
            json!({"id": id, "item": {"kind": "compaction", "reason": reason}}),
        );
        self.compacting = Some(id);
    }

    fn decided(&mut self, line: &Value) {
        let of = line["call"].as_str().unwrap();
        if self
            .call
            .as_ref()
            .is_none_or(|(id, call)| id != of || call["status"] != "asking")
        {
            return self.say(
                "refused",
                json!({"why": format!("nothing waits for a decision on {of}")}),
            );
        }
        match line["decision"] == "allow" {
            true => self.shows("running"),
            false => self.returns("refused", line["words"].as_str().unwrap_or_default()),
        }
    }

    fn shows(&mut self, status: &str) {
        if let Some((id, call)) = &mut self.call {
            call["status"] = status.into();
            let item = json!({"id": id, "item": call});
            self.say("item", item);
        }
    }

    fn returns(&mut self, end: &str, text: &str) {
        if let Some((id, mut call)) = self.call.take() {
            call["status"] = "done".into();
            call["end"] = end.into();
            call["text"] = text.into();
            self.commit(vec![(id, call)]);
        }
    }

    /// Compacts the conversation, and goes on with the turn that it did so in.
    pub(super) fn compacted(&mut self) {
        let id = self.compacting.take().expect("nothing compacts");
        let item = json!({"kind": "compaction", "reason": "manual", "end": "compacted", "before": 272_008, "after": 20_000});
        self.commit(vec![(id, item)]);
    }

    pub(super) fn compaction_failed(&mut self, why: &str) {
        let id = self.compacting.take().expect("nothing compacts");
        let item = json!({"kind": "compaction", "reason": "manual", "end": "failed", "why": why});
        self.commit(vec![(id, item)]);
    }

    pub(super) fn end(&mut self, how: &str) {
        self.end_with(how, None, None);
    }

    pub fn end_failed(&mut self, kind: &str, detail: &str) {
        self.end_with("modelError", Some(json!({"kind": kind})), Some(detail));
    }

    pub fn end_model_error(&mut self, detail: &str) {
        self.end_with("modelError", None, Some(detail));
    }

    fn end_with(&mut self, how: &str, failure: Option<Value>, detail: Option<&str>) {
        if let Some(id) = self.compacting.take() {
            let item = json!({"kind": "compaction", "reason": "manual", "end": "aborted"});
            self.commit(vec![(id, item)]);
        }
        if how == "aborted" {
            for message in std::mem::take(&mut self.queue) {
                self.became(&message.request, "unanswered");
                self.say("submission", json!({"request": message.request, "status": "unanswered", "reason": "aborted"}));
            }
        }
        let spent = json!({"input": 1000 * self.last, "output": 50, "cacheRead": 300, "cacheWrite": 20, "reasoning": 0});
        let mut item = json!({"kind": "end", "end": how, "rounds": 1, "milliseconds": 8, "usage": spent, "context": spent});
        if let Some(failure) = failure {
            item["failure"] = failure;
        }
        if let Some(detail) = detail {
            item["detail"] = detail.into();
        } else if ["modelError", "signedOut", "nothingToCompact"].contains(&how) {
            item["detail"] = format!("It ended as {how}.").into();
        }
        let id = self.next_id();
        self.commit(vec![(id, item)]);
        let waits = ["answered", "compacted", "nothingToCompact"].contains(&how);
        if waits && !self.queue.is_empty() {
            return self.place();
        }
        self.working = false;
        self.say("status", json!({"working": false}));
    }

    fn model_called(&mut self, end: &str) {
        let used =
            json!({"input": 10, "output": 5, "cacheRead": 3, "cacheWrite": 2, "reasoning": 0});
        self.say("event", json!({"event": {"event": "modelCalled", "conversation": 1, "provider": "openai", "model": "gpt-6.1-terra", "attempt": 1, "end": end, "milliseconds": 5, "firstPieceMilliseconds": 4, "usage": used}}));
    }

    fn calls(&mut self, tool: &str, arguments: Value, by: Option<&str>) {
        let id = match by {
            Some(by) => format!("{by}/0"),
            None => format!("{}/call0", self.last + 1),
        };
        let mut call = json!({"kind": "call", "tool": tool, "arguments": arguments, "status": "pending", "text": "", "images": 0});
        if let Some(by) = by {
            call["by"] = by.into();
        }
        if tool == "edit" {
            call["details"] =
                json!({"patch": "--- a/notes.txt\n+++ b/notes.txt\n@@ -1 +1 @@\n-draft\n+final\n"});
        }
        self.model_called("answered");
        self.call = Some((id.clone(), call.clone()));
        self.commit(vec![(id, call)]);
        let is_free = self.free.iter().any(|free| free == "*" || free == tool);
        self.shows(if is_free { "running" } else { "asking" });
    }

    fn starts_itself(&mut self) {
        let call = self.background.remove(0);
        let id = self.next_id();
        let told = json!({"kind": "background", "call": call, "end": "done", "text": "The command has ended."});
        self.commit(vec![(id, told)]);
        if !self.working {
            self.working = true;
            self.say("status", json!({"working": true}));
        }
        self.say("background", json!({"calls": self.background}));
    }

    /// Does the next thing of a run, or of the time between two. False ends the process.
    fn acts(&mut self, dice: &mut Storm) -> bool {
        if !self.working {
            match dice.below(5) {
                0 if !self.background.is_empty() => self.starts_itself(),
                1 => {
                    let why = *dice.one(&["", "it did not start", "it timed out"]);
                    self.say("problem", json!({"server": "attn", "why": why}));
                }
                _ => {}
            }
            return true;
        }
        if self.compacting.is_some() {
            let id = self.compacting.take().unwrap();
            let (item, end) = match dice.below(4) {
                0 => (
                    json!({"kind": "compaction", "reason": "manual", "end": "failed", "why": "The conversation is too short to be compacted."}),
                    "nothingToCompact",
                ),
                1 => {
                    self.compacting = Some(id);
                    return true;
                }
                _ => (
                    json!({"kind": "compaction", "reason": "manual", "end": "compacted", "before": 272_008, "after": 20_000}),
                    "compacted",
                ),
            };
            self.commit(vec![(id, item)]);
            if dice.below(2) == 0 {
                self.end(end);
            }
            return true;
        }
        if let Some((id, call)) = self.call.clone() {
            if call["status"] == "running" {
                match (dice.below(4), &call["tool"]) {
                    (0, tool) if tool == "codemode" => {
                        self.call = None;
                        self.calls("bash", json!({"command": "ls"}), Some(&id));
                    }
                    (1, tool) if tool == "bash" => {
                        self.returns("done", "The command runs in the background.");
                        self.background.push(id);
                        self.say("background", json!({"calls": self.background}));
                    }
                    (2, _) => self.returns("failed", "it broke"),
                    _ => self.returns("done", "it ran"),
                }
            }
            return true;
        }
        match dice.below(16) {
            0..=2 => {
                self.say("answer", json!({"answer": self.last + 1, "texts": 0}));
                let id = format!("{}.0", self.last + 1);
                for word in ["Well, ", "this "] {
                    self.say("text", json!({"id": id, "at": self.said, "text": word}));
                    self.said += word.len();
                }
            }
            3 | 4 => {
                self.said = 0;
                let id = format!("{}.0", self.last + 1);
                let answer = self.last + 1;
                self.model_called("answered");
                self.commit(vec![(
                    id,
                    json!({"kind": "text", "text": "Well, this is it."}),
                )]);
                self.say("answer", json!({"answer": answer, "texts": 1}));
            }
            5 => {
                let id = format!("{}.0", self.last + 1);
                self.commit(vec![(id, json!({"kind": "thinking", "text": "Hm."}))]);
            }
            6 => self.calls("bash", json!({"command": "touch marker && make"}), None),
            7 => self.calls("edit", json!({"path": "notes.txt", "edits": []}), None),
            8 => self.calls(
                "codemode",
                json!({"code": "await tools.bash({command: 'ls'})"}),
                None,
            ),
            9 => self.calls("mcp__attn__attn_do", json!({"script": "1"}), None),
            10 => self.compacts("threshold"),
            11 => {
                let id = format!("{}.0", self.last + 1);
                self.say("item", json!({"id": id, "item": {"kind": "text", "text": "words that nothing stored"}}));
                self.is_lost = dice.below(3) == 0;
                return false;
            }
            12 => {
                self.model_called("failed");
                self.say(
                    "status",
                    json!({"working": true, "retry": {"at": 0, "error": "Too many requests"}}),
                );
            }
            of => {
                let how = match of {
                    13 => *dice.one(&["modelError", "signedOut", "answered"]),
                    _ => "answered",
                };
                self.end(how);
            }
        }
        true
    }

    pub(super) fn works(&self) -> bool {
        self.working
    }

    pub(super) fn position(&self) -> i64 {
        self.last
    }

    pub fn says_text(&mut self, text: &str) -> String {
        let id = format!("{}.0", self.last + 1);
        self.commit(vec![(id.clone(), json!({"kind": "text", "text": text}))]);
        id
    }

    /// Says a stored item again, which no attnx does and the chat's log refuses.
    pub(super) fn repeats(&mut self, id: &str) {
        let (_, _, item) = self.items.iter().find(|(_, known, _)| known == id).unwrap();
        self.say("item", json!({"id": id, "item": item.clone()}));
    }

    pub(super) fn said_since(&mut self) -> String {
        self.out.drain(..).map(|line| format!("{line}\n")).collect()
    }

    pub(super) async fn flush(&mut self, stage: &mut Stage, lives: bool, dice: &mut Option<Storm>) {
        let lines: Vec<String> = self.out.drain(..).map(|line| line.to_string()).collect();
        if !lines.is_empty() && stage.runs() {
            match dice {
                Some(storm) => storm.say(stage, &lines.join("\n")).await,
                None => stage.write(&lines.join("\n")).await,
            }
        }
        if !lives && stage.runs() {
            stage.exit(1, "").await;
        }
    }
}

const DEEPSEEK: &str = "deepseek-v4.1-flash";

fn opencode_models() -> Value {
    json!([
        {"provider": "opencode-go", "id": DEEPSEEK, "name": "DeepSeek"},
        {"provider": "opencode", "id": DEEPSEEK, "name": "DeepSeek"},
    ])
}

pub async fn opencode(stage: &mut Stage, provider: &str) -> Attnx {
    stage.change_world(&json!({
        "secrets": {"attnx.opencode_key": "oc_sk_made_up"},
        "binaries": {
            "models --all": {"output": opencode_models().to_string()},
            "account": {"output": r#"{"chatgpt":null}"#},
        },
    }));
    stage.replies = Some(|line| match line["type"].as_str() {
        Some("open") => Some(json!([
            {"type": "opened", "protocol": 1, "conversation": 1, "models": opencode_models()},
            {"type": "status", "working": false},
        ])),
        _ => None,
    });
    stage.again(None).await;
    let model = format!("{provider}/{DEEPSEEK}");
    let launch = json!({"do": "launch", "harness": "attnx", "reason": "start", "model": model});
    stage.tell(launch).await;
    let mut attnx = Attnx::default();
    attnx.prompt(stage, "first").await;
    attnx
}

impl Attnx {
    pub async fn prompt(&mut self, stage: &mut Stage, input: &str) {
        stage
            .tell(json!({"do": "deliver", "harness": "attnx", "input": input, "text": "go on"}))
            .await;
        loop {
            if let Some(submit) = stage
                .new_reads()
                .iter()
                .find(|line| line["type"] == "submit")
            {
                self.take(submit);
                return;
            }
            let event = tokio::time::timeout(super::STUCK, stage.events.recv()).await;
            stage
                .take(event.expect("attnx got no prompt").unwrap())
                .await;
        }
    }

    pub fn paid(&mut self, provider: &str, payer: &str, cost: f64) {
        self.say(
            "event",
            json!({"event": {
                "event": "modelCalled", "conversation": 1, "provider": provider, "model": DEEPSEEK,
                "attempt": 1, "end": "answered", "payer": payer, "cost": cost, "listCost": 0.05,
            }}),
        );
    }

    pub async fn finish(&mut self, stage: &mut Stage, how: &str) -> Vec<Value> {
        if how == "answered" {
            self.says_text("The answer.");
        }
        self.end(how);
        self.rows(stage).await
    }

    pub async fn rows(&mut self, stage: &mut Stage) -> Vec<Value> {
        self.flush(stage, true, &mut None).await;
        let page = stage.order(json!({"do": "rows"})).await;
        page["rows"].as_array().unwrap().clone()
    }

    pub fn say_skills(&mut self, skills: Value) {
        self.say("skills", json!({"skills": skills}));
    }

    pub async fn timeline(&mut self, stage: &mut Stage) -> Value {
        self.flush(stage, true, &mut None).await;
        let reply = stage.order(json!({"do": "timeline"})).await;
        reply[0][0]["timeline"].clone()
    }

    pub(super) fn run_in_background(&mut self, arguments: Value) -> String {
        self.calls("bash", arguments, None);
        let id = self.call.as_ref().unwrap().0.clone();
        self.returns("done", "The command runs in the background.");
        self.background.push(id.clone());
        self.say("background", json!({"calls": self.background}));
        id
    }

    pub(super) fn finish_background(&mut self, call: &str, end: &str) {
        self.background.retain(|running| running != call);
        let id = self.next_id();
        let told = json!({"kind": "background", "call": call, "end": end, "text": "The command has ended."});
        self.commit(vec![(id, told)]);
        if !self.working {
            self.working = true;
            self.say("status", json!({"working": true}));
        }
        self.say("background", json!({"calls": self.background}));
    }

    pub(super) fn recover_after_exit(&mut self) {
        self.working = false;
        let interrupted = std::mem::take(&mut self.background);
        for call in interrupted {
            self.last += 1;
            let id = self.last.to_string();
            let told = json!({"kind": "background", "call": call, "end": "interrupted", "text": "The command no longer runs."});
            self.items.push((self.last, id, told));
        }
    }
}

pub(super) fn default_skills() -> Value {
    json!([
        {"name": "review", "description": "Review a change"},
    ])
}

pub(super) fn offers() -> Value {
    json!([
        {"provider": "openai", "id": "gpt-6.1-terra", "name": "GPT-6.1 Terra", "contextWindow": 1_050_000, "compactAt": 272_000, "efforts": ["low", "high"]},
        {"provider": "anthropic", "id": "claude-opus-5-6", "name": "Claude Opus 5.6", "contextWindow": 1_000_000, "compactAt": 872_000, "efforts": ["low", "high"]},
    ])
}

/// A session in which the seed picks what the model does and the person says, with a storm around it or not.
pub async fn play(stage: &mut Stage, seed: u64, has_storm: bool) {
    let mut dice = Storm::new(seed);
    let mut storm = has_storm.then(|| Storm::new(seed ^ 0xabcd));
    let mut attnx = Attnx::default();
    stage.change_world(&json!({
        "secrets": {"attnx.openai_key": "sk-openai", "attnx.anthropic_key": "sk-anthropic"},
        "binaries": {
            "models --all": {"output": offers().to_string()},
            "account": {"output": r#"{"chatgpt":null}"#},
        },
    }));
    stage.start().await;
    stage
        .order(json!({"do": "launch", "reason": "start", "model": "openai/gpt-6.1-terra"}))
        .await;
    let mut inputs = 0;
    for _ in 0..STEPS {
        let mut opening = false;
        loop {
            let reads = stage.new_reads();
            if reads.is_empty() {
                break;
            }
            let lives = reads.iter().all(|line| attnx.hears(line));
            let opened = attnx.out.iter().any(|line| line["type"] == "opened");
            let restarts = stage.restarts;
            if opening && opened {
                (stage.restarts, stage.is_spared) = (false, true);
            }
            attnx.flush(stage, lives, &mut storm).await;
            (stage.restarts, stage.is_spared) = (restarts, false);
            opening = opened;
        }
        match dice.below(9) {
            0 | 1 => {
                inputs += 1;
                let turn = *dice.one(&["", "steer", "interrupt"]);
                let what = *dice.one(&["deliver", "deliver", "deliver", "compact"]);
                stage.order(json!({"do": what, "input": format!("input-{inputs}"), "text": "go on", "turn": turn})).await;
            }
            2 => {
                let choice = *dice.one(&["now", "session", "refuse"]);
                for call in stage.cards() {
                    stage
                        .order(
                            json!({"do": "approve", "call": call, "choice": choice, "text": "why"}),
                        )
                        .await;
                }
            }
            3 if dice.below(3) == 0 => {
                let mode = *dice.one(&["accept_edits", "yolo"]);
                stage.order(json!({"do": "mode", "mode": mode})).await;
            }
            3 if dice.below(2) == 0 => {
                let model = *dice.one(&["openai/gpt-6.1-terra", "anthropic/claude-opus-5-6"]);
                stage
                    .order(json!({"do": "model", "model": model, "effort": "high"}))
                    .await;
            }
            3 => {
                stage
                    .order(json!({"do": "interrupt", "request": format!("stop-{inputs}")}))
                    .await;
            }
            _ if stage.runs() => {
                let lives = attnx.acts(&mut dice);
                attnx.flush(stage, lives, &mut storm).await;
            }
            _ => {}
        }
        if let Some(storm) = &mut storm {
            storm.blow(stage).await;
        }
    }
    stage.order(json!({"do": "rows"})).await;
    stage.order(json!({"do": "timeline"})).await;
    stage.order(json!({"do": "page", "limit": 50})).await;
}
