use attn_adapters::chatdef::ServerTool;
use attn_claude_sdk::approvaljudge;
use attn_harness::RawJson;
use attn_harness::chatlog::{
    self, Add, Approval, ApprovalState, Attn, BackgroundKind, BackgroundTask, Call, CallAct,
    CallInput, CallStatus, Change, Data, Diff, End, Failure, FailureKind, Notice, NoticeEvent,
    Outcome, ToolKind,
};
use attn_protocol::{ChatFrom, ChatFromKind};
use attn_rt::gojson::{self, from_json};
use attn_rt::golang;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::compaction::{COMPACTED, NOTHING_TO_COMPACT};
use super::registry::Registry;
use super::state::{Place, Said};
use super::stream::StreamStep;
use super::transport::profile_of;
use super::wire::{ANSWERED, Command, Decided, Item, Mode};
use crate::approval::{self, Decision, Port};
use crate::chat::{
    Step, Words, bound, call_id, command_label, description, diff, ended_in_background, first_text,
    passed_to, patch, subject,
};

const BASH: &str = "bash";
const READ: &str = "read";
const WRITE: &str = "write";
const EDIT: &str = "edit";
pub(super) const CODEMODE: &str = "codemode";
pub(super) const STOP_TOOL: &str = "stop";
const AGENT_TOOL: &str = "agent";
const SPAWN: &str = "spawn";
const UPDATE: &str = "update";
/// What a call of the agent tool can change about an agent that runs.
const AGENT_CHANGES: [&str; 4] = ["model", "effort", "tools", "archive"];

pub(super) const EVERY_TOOL: &str = "*";
pub(super) const FILE_TOOLS: [&str; 3] = [READ, WRITE, EDIT];

const RUNNING: &str = "running";
const DONE: &str = "done";
const ABORTED: &str = "aborted";
const INTERRUPTED: &str = "interrupted";
const SIGNED_OUT: &str = "signedOut";
const MODEL_ERROR: &str = "modelError";

/// The call that the chat holds for the person, by attnx's own id.
#[derive(Serialize, Deserialize)]
struct Held {
    call: String,
}

from_json! {
    struct ProgramInput {
        code: String,
    }

    struct FileInput {
        path: String,
        content: String,
    }
}

#[derive(Default, Deserialize)]
struct AgentTarget {
    name: Option<ById>,
    to: Option<ById>,
}

#[derive(Deserialize)]
struct ById {
    id: String,
}

/// What the call changes about the agent, one line for each.
fn agent_changes(arguments: &str) -> String {
    let asked: Map<String, Value> = serde_json::from_str(arguments).unwrap_or_default();
    let said = |value: &Value| match value {
        Value::Null => "inherited".into(),
        Value::String(text) => text.clone(),
        Value::Array(names) if names.is_empty() => "none".into(),
        Value::Array(names) => Vec::from_iter(names.iter().filter_map(Value::as_str)).join(", "),
        other => other.to_string(),
    };
    let changes = AGENT_CHANGES
        .iter()
        .filter_map(|key| Some(format!("{key}: {}", said(asked.get(*key)?))));
    Vec::from_iter(changes).join("\n")
}

/// Who a message of another agent is from, and what it says without the lines that attnx puts above it for the model.
fn message_of(text: &str) -> (&str, &str) {
    let report = text.strip_prefix("[agent: ");
    let sent = || text.strip_prefix("[from agent: ");
    let first = || {
        let task = text.strip_prefix("You are now agent ")?;
        Some(task.split_once("\n\n[from agent: ")?.1)
    };
    let head = report.or_else(sent).or_else(first);
    let named = head.and_then(|head| head.split_once("]\n"));
    match named {
        Some((name, said)) if !name.contains('\n') => (name, said),
        _ => ("agent", text),
    }
}

fn tool_kind(tool: &str) -> ToolKind {
    match tool {
        BASH | CODEMODE => ToolKind::EXECUTE,
        READ => ToolKind::READ,
        WRITE | EDIT => ToolKind::EDIT,
        _ => ToolKind::OTHER,
    }
}

fn status_of(end: &str) -> CallStatus {
    match end {
        DONE => CallStatus::DONE,
        INTERRUPTED | ABORTED => CallStatus::INTERRUPTED,
        _ => CallStatus::FAILED,
    }
}

/// The entry of attnx's log that an id begins with, and zero when it begins with none.
fn entry_of(id: &str) -> i64 {
    let entry = id.split(['.', '/']).next().unwrap_or_default();
    entry.parse().unwrap_or_default()
}

/// The answer and the place in it that an id names, as in 12.0. None for the id of anything but a text.
fn text_of(id: &str) -> Option<(i64, usize)> {
    let (answer, place) = id.split_once('.')?;
    Some((answer.parse().ok()?, place.parse().ok()?))
}

fn subject_of(call: &Call) -> approvaljudge::Call {
    match call.name == BASH {
        true => approval::shell(passed_to(call), &["command"]),
        false => approval::tool(&call.name),
    }
}

fn diff_of(unified: &str) -> Diff {
    let hunks = unified.split_once("\n@@").map_or("", |(_, hunks)| hunks);
    let whole = format!("@@{hunks}");
    let lines = whole.strip_suffix('\n').unwrap_or(&whole).split('\n');
    let shown = lines.filter(|line| !line.starts_with("@@") && !line.starts_with('\\'));
    patch(&shown.collect::<Vec<_>>())
}

impl StreamStep<'_> {
    pub(super) async fn item(&mut self, id: &str, item: Item) {
        if entry_of(id) <= self.state.ended {
            return;
        }
        match &item.kind[..] {
            "user" if self.is_in_server() && item.request.is_empty() => {
                self.hear(id, &item.text).await;
            }
            "user" => {
                self.state.running = true;
                self.read(&item.request).await;
            }
            "text" => self.say(id, Words::Assistant, &item.text),
            "thinking" => self.say(id, Words::Reasoning, &item.text),
            "call" => self.call(id, item).await,
            "background" => {
                if !self.state.running {
                    let entry = call_id(self.ctx.session, &item.call);
                    self.command_ended(&entry, status_of(&item.end)).await;
                }
            }
            "compaction" => self.compaction(id, &item).await,
            "end" => self.run_ended(id, item).await,
            _ => {}
        }
    }

    /// Shows what another agent of the server said to this one.
    async fn hear(&mut self, id: &str, text: &str) {
        let entry = format!("agent/{}/{id}", self.ctx.session);
        if self.st.adds(&entry) {
            return;
        }
        match self.stream.chat.log().entry(&entry).await {
            Ok(None) => {}
            Ok(Some(_)) => return,
            Err(err) => return self.fail(err),
        }
        let (name, text) = message_of(text);
        let from = ChatFrom {
            kind: ChatFromKind::Session,
            name: name.into(),
            ..ChatFrom::default()
        };
        let said = Attn {
            input: entry.clone(),
            from,
            text: text.into(),
            at: self.at(),
            ..Attn::default()
        };
        self.state.heard |= !self.stream.turn.open;
        self.st.change(Change::Add(Add {
            id: entry,
            data: Data::Attn(said),
        }));
        self.stream.turn.begin_heard();
    }

    pub(super) fn began(&mut self) {
        (self.state.running, self.state.heard) = (true, false);
        self.stream.turn.begin_own(false);
    }

    /// Opens the run that attnx started by itself.
    pub(super) fn began_itself(&mut self) {
        if !self.stream.turn.open {
            let id = format!("own/{}/{}", self.st.agent.id, self.end);
            let data = Words::Assistant.entry("", self.at());
            self.st.change(Change::Add(Add { id, data }));
        }
        self.began();
    }

    fn goes_on_with_words(&self, end: &str) -> bool {
        let goes_on = matches!(end, ANSWERED | COMPACTED | NOTHING_TO_COMPACT);
        let mut sending = self.state.sending.iter();
        goes_on && sending.any(|sending| sending.mode != Mode::Steers)
    }

    fn say(&mut self, id: &str, kind: Words, text: &str) {
        let Some((answer, place)) = text_of(id) else {
            return;
        };
        self.began();
        if self.state.answer != answer {
            self.state.answer = answer;
            self.state.said.clear();
        }
        while self.state.said.len() <= place {
            self.state.said.push(Said {
                entry: format!("m/{}/{id}", self.ctx.session),
                kind,
                at: 0,
                blank: false,
            });
        }
        let was = &self.state.said[place];
        if was.at != 0 && (was.blank || was.kind != kind) {
            self.take_back(place);
            let was = &mut self.state.said[place];
            was.entry += "/again";
            was.at = 0;
        }
        self.state.said[place].kind = kind;
        self.write(place, text);
    }

    fn write(&mut self, place: usize, text: &str) {
        let now = self.at();
        let was = &mut self.state.said[place];
        let id = was.entry.clone();
        if was.at != 0 {
            let data = was.kind.entry(text, was.at);
            self.st.change(Change::Set { id, data });
        } else if !text.is_empty() {
            was.at = now;
            let data = was.kind.entry(text, now);
            self.st.change(Change::Add(Add { id, data }));
        }
        was.blank = text.is_empty();
    }

    fn take_back(&mut self, place: usize) {
        if !self.state.said[place].blank {
            self.write(place, "");
        }
    }

    /// Takes back what the answer said past its first texts.
    pub(super) fn answer_holds(&mut self, answer: i64, texts: i64) {
        if self.state.answer == answer {
            let kept = usize::try_from(texts).unwrap_or_default();
            for place in kept..self.state.said.len() {
                self.take_back(place);
            }
        }
    }

    pub(super) async fn text(&mut self, id: &str, at: i64, text: &str) {
        if let Some((answer, place)) = text_of(id) {
            if self.state.answer != answer || place >= self.state.said.len() {
                return;
            }
            if at == 0 {
                return self.write(place, text);
            }
            return self.st.change(Change::Append {
                id: self.state.said[place].entry.clone(),
                text: text.into(),
            });
        }
        let entry = call_id(self.ctx.session, id);
        let Some(mut call) = self.known(&entry).await else {
            return;
        };
        let text = match at > 0 {
            true => [&call.output.text, text].concat(),
            false => text.into(),
        };
        call.output = bound(&text, true);
        self.put(&entry, call, true);
    }

    /// The call as the chat shows it. None also when the log cannot be read, which fails the step.
    pub(super) async fn known(&mut self, entry: &str) -> Option<Call> {
        let found = self.stream.tail.call(&self.stream.chat, entry).await;
        found.unwrap_or_else(|err| {
            self.fail(err);
            None
        })
    }

    fn put(&mut self, entry: &str, call: Call, known: bool) {
        self.stream.tail.put_call(entry, call.clone());
        let (id, data) = (entry.into(), Data::Call(Box::new(call)));
        self.st.change(match known {
            true => Change::Set { id, data },
            false => Change::Add(Add { id, data }),
        });
    }

    async fn call(&mut self, id: &str, item: Item) {
        let is_of_program = !item.by.is_empty() && self.is_in_server();
        if !is_of_program {
            self.began();
        }
        let entry = call_id(self.ctx.session, id);
        let known = self.known(&entry).await;
        let is_known = known.is_some();
        let has_ended = |call: &Call| call.status != CallStatus::RUNNING;
        if self.is_in_server() && known.as_ref().is_some_and(has_ended) {
            return;
        }
        let mut call = match known {
            Some(call) => call,
            None => self.new_call(&item).await,
        };
        let was_running = call.status == CallStatus::RUNNING;
        if item.status == DONE {
            (call.status, call.ended) = (status_of(&item.end), self.at());
            call.output = bound(&item.text, call.tool == ToolKind::EXECUTE);
            if !item.details.patch.is_empty() {
                call.diff = Some(diff_of(&item.details.patch));
            }
        } else {
            call.output = bound(&item.text, true);
        }
        let runs_alone = self.is_in_server() && item.tool == CODEMODE && item.by.is_empty();
        call.can = match &item.status[..] {
            _ if !runs_alone => Vec::new(),
            _ if self.state.background.iter().any(|task| task.id == entry) => vec![CallAct::STOP],
            RUNNING => vec![CallAct::STOP, CallAct::BACKGROUND],
            _ => Vec::new(),
        };
        self.put(&entry, call.clone(), is_known);
        if item.status == "asking" {
            self.ask(id, &entry, &call).await;
        } else {
            self.decided(&entry).await;
        }
        if was_running && call.status == CallStatus::DONE {
            self.stream.chat.report_tool(&call).await;
        }
    }

    async fn new_call(&self, item: &Item) -> Call {
        let arguments = item.arguments.text();
        let mut call = Call {
            tool: tool_kind(&item.tool),
            name: item.tool.clone(),
            status: CallStatus::RUNNING,
            input: CallInput::new(arguments),
            started: self.at(),
            ..Call::default()
        };
        call.subject = subject(arguments);
        if let Some(named) = ServerTool::named(&item.tool) {
            (call.server, call.title) = (named.server, named.tool);
        }
        if call.tool == ToolKind::EXECUTE && call.server.is_empty() {
            call.title = description(arguments);
        }
        if !item.by.is_empty() {
            call.parent = call_id(self.ctx.session, &item.by);
        }
        if item.tool == CODEMODE
            && let Some(program) = gojson::read::<ProgramInput>(arguments.as_bytes())
        {
            call.subject = program.code;
        }
        if item.tool == AGENT_TOOL {
            let action = first_text(arguments, &["action"]);
            let agent = self.agent_meant(arguments).await;
            call.title = match action.is_empty() || action == SPAWN {
                true => {
                    call.tool = ToolKind::AGENT;
                    agent
                }
                false => format!("{action} {agent}").trim_end().into(),
            };
            call.subject = match &action[..] {
                UPDATE | STOP_TOOL => agent_changes(arguments),
                _ => first_text(arguments, &["task", "message"]),
            };
        }
        if FILE_TOOLS.contains(&&item.tool[..])
            && let Some(file) = gojson::read::<FileInput>(arguments.as_bytes())
            && !file.path.is_empty()
        {
            call.paths = vec![file.path];
            if item.tool == WRITE {
                call.diff = Some(diff("", &file.content));
            }
        }
        call
    }

    /// The name of the agent that a call of the agent tool is about, or its id when attn does not know it.
    async fn agent_meant(&self, arguments: &str) -> String {
        let named = first_text(arguments, &["name", "to"]);
        if !named.is_empty() {
            return named;
        }
        let target: AgentTarget = serde_json::from_str(arguments).unwrap_or_default();
        let Some(ById { id }) = target.name.or(target.to) else {
            return String::new();
        };
        self.title_of(&id).await.unwrap_or(id)
    }

    async fn title_of(&self, id: &str) -> Option<String> {
        let (conversation, servers) = (id.parse().ok()?, self.ctx.attnx.servers()?);
        let profile = profile_of(&self.stream.chat).await.ok()?;
        let title = |registry: &Registry| Some(registry.conversation(conversation)?.title.clone());
        servers.server(&profile).state.registry(title)?
    }

    pub(super) async fn background(&mut self, calls: &[String]) {
        let mut running = Vec::new();
        for id in calls {
            let entry = call_id(self.ctx.session, id);
            let call = self.known(&entry).await.unwrap_or_default();
            let is_program = self.is_in_server() && call.name == CODEMODE;
            let can = Vec::from_iter(is_program.then_some(CallAct::STOP));
            if is_program {
                self.offer(&entry, can.clone()).await;
            }
            running.push(BackgroundTask {
                id: entry,
                kind: BackgroundKind::COMMAND,
                description: command_label(&call),
                started: call.started,
                can,
            });
        }
        let before = std::mem::replace(&mut self.state.background, running);
        for task in before {
            if !self.state.background.iter().any(|now| now.id == task.id) {
                self.offer(&task.id, Vec::new()).await;
            }
        }
    }

    /// Has the call's row say what the person can do with the call now.
    pub(super) async fn offer(&mut self, entry: &str, can: Vec<CallAct>) {
        let call = self.known(entry).await;
        if let Some(call) = call.filter(|call| call.can != can) {
            self.put(entry, Call { can, ..call }, true);
        }
    }

    /// Notes once how a command ended that ran in the background.
    pub(super) async fn command_ended(&mut self, entry: &str, status: CallStatus) {
        let id = format!("background/{entry}");
        match self.stream.chat.log().entry(&id).await {
            Ok(None) => {}
            Ok(Some(_)) => return,
            Err(err) => return self.fail(err),
        }
        let call = self.known(entry).await;
        let what = call.as_ref().map(command_label);
        let what = what.filter(|label| !label.is_empty());
        let what = what.unwrap_or_else(|| "a command".into());
        let notice = Notice {
            event: NoticeEvent::BACKGROUND,
            text: ended_in_background(&status, &what),
            at: self.at(),
            ..Notice::default()
        };
        self.st.change(Change::Add(Add {
            id,
            data: Data::Notice(notice),
        }));
    }

    /// Answers a call as the person already did, for an attnx that asks again, or asks them.
    async fn ask(&mut self, id: &str, entry: &str, call: &Call) {
        let holds = self.st.holds();
        if holds.iter().any(|hold| hold.call == entry) && !self.st.released(entry) {
            return;
        }
        let call_id = id.to_string();
        if let Some(was) = &call.approval {
            if was.state == ApprovalState::ALLOWED {
                return self.decide(call_id, Decided::Allow);
            }
            if was.state == ApprovalState::REFUSED {
                let person = self.st.person().await.name;
                let words = approval::refusal(&person, &was.words);
                return self.decide(call_id, Decided::Refuse { words });
            }
        }
        let request = match golang::json(&Held { call: call_id }) {
            Ok(request) => RawJson::new(request),
            Err(err) => return self.fail(err.into()),
        };
        approval::ask(self, entry, Some(subject_of(call)), "", request).await;
    }

    fn decide(&mut self, call: String, decision: Decided) {
        self.send(&Command::Decide { call, decision });
    }

    async fn decided(&mut self, entry: &str) {
        for hold in self.st.holds() {
            if hold.call == entry {
                approval::withdraw(self, entry).await;
            }
        }
    }

    async fn run_ended(&mut self, id: &str, item: Item) {
        self.state.ended = entry_of(id);
        self.state.running = false;
        if !self.stream.turn.open || self.goes_on_with_words(&item.end) {
            return;
        }
        for hold in self.st.holds() {
            approval::withdraw(self, &hold.call).await;
        }
        let mut end = match &item.end[..] {
            ANSWERED | COMPACTED => End {
                outcome: Outcome::ANSWERED,
                ..End::default()
            },
            ABORTED => End {
                outcome: Outcome::INTERRUPTED,
                ..End::default()
            },
            INTERRUPTED => {
                End::cut_short(item.detail, self.stream.tail.unreturned(self.ctx.session))
            }
            of => End::failed(Failure::new(
                FailureKind::Unknown,
                match item.detail.is_empty() {
                    true => format!("attnx ended the run: {of}"),
                    false => item.detail,
                },
            )),
        };
        if end.outcome != Outcome::ANSWERED {
            end.stop_reason.clone_from(&item.end);
        }
        if let Some(failed) = end
            .failure
            .as_mut()
            .filter(|_| end.outcome == Outcome::FAILED)
        {
            let failure = item.failure.as_ref();
            let kind = failure.map_or(item.end.as_str(), |failure| &failure.kind);
            let resets_at = failure
                .and_then(|failure| failure.resets_at)
                .map(|ms| ms / 1000);
            self.ctx
                .attnx
                .failed(
                    &self.st.applied.model,
                    self.st.agent.credentials,
                    kind,
                    resets_at,
                )
                .await;
            failed.kind = match kind {
                SIGNED_OUT => FailureKind::SignedOut,
                "keyRefused" => FailureKind::KeyRefused,
                "limit" => FailureKind::RateLimited,
                "noCredit" => FailureKind::NoCredit,
                "notOffered" => FailureKind::ModelNotOffered,
                "unavailable" => FailureKind::Overloaded,
                _ => FailureKind::Unknown,
            };
            if failed.kind == FailureKind::RateLimited {
                failed.resets_at = resets_at.unwrap_or_default();
                failed.limit = self.ctx.attnx.limit_resetting_at(failed.resets_at);
            }
        }
        let used = &item.usage;
        if used.total() > 0 {
            end.usage = Some(used.tokens());
        }
        let (used, size) = (item.context.total(), self.window(&self.st.applied.model));
        if used > 0 && size > 0 {
            end.context = Some(chatlog::Context { used, size });
        }
        let failed = end.failure.is_some();
        let ended = format!("end/{}/{id}", self.ctx.session);
        self.end_run(ended, end);
        let place = Place {
            conversation: self.config.conversation,
            after: self.state.ended,
        };
        if place.conversation != 0 {
            self.st.mark(place.to_string());
        }
        let asks_the_person = item.end == MODEL_ERROR
            || item.end == SIGNED_OUT
            || (failed && !self.state.steering.is_empty());
        if asks_the_person && self.state.background.is_empty() {
            self.config.after = self.config.after.max(self.state.ended);
            self.st.stop();
        }
    }
}

impl Port for StreamStep<'_> {
    fn step(&mut self) -> &mut Step {
        self.st
    }

    async fn answer(&mut self, request: &RawJson, decision: Decision) {
        let held: Held = match gojson::parse(request.text().as_bytes()) {
            Ok(held) => held,
            Err(err) => return self.fail(err.into()),
        };
        match decision {
            Decision::AllowOnce => self.decide(held.call, Decided::Allow),
            Decision::Refused(words) => self.decide(held.call, Decided::Refuse { words }),
            Decision::Cancelled(_) => {}
        }
    }

    async fn show(&mut self, entry: &str, approval: Approval) {
        if let Some(mut call) = self.known(entry).await {
            call.approval = Some(approval);
            self.put(entry, call, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{diff_of, entry_of, text_of};

    #[test]
    fn an_id_names_its_entry_and_its_text() {
        for (id, entry, text) in [
            ("12", 12, None),
            ("12.3", 12, Some((12, 3))),
            ("12/7", 12, None),
            ("x.1", 0, None),
            ("5.", 5, None),
            ("", 0, None),
        ] {
            assert_eq!((entry_of(id), text_of(id)), (entry, text), "{id:?}");
        }
    }

    #[test]
    fn a_patch_shows_its_lines_without_its_heads() {
        let shown =
            diff_of("--- a\n+++ b\n@@ -1 +1 @@\n-old\n+new\n\\ No newline at end of file\n");
        assert_eq!(shown.patch, "-old\n+new");
    }
}
