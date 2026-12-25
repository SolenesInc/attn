use attn_claude_sdk::approvaljudge;
use attn_harness::chatlog::{ApprovalState, Call, CallStatus, Change, Data, Diff, ToolKind};
use attn_harness::{Error, RawJson, chatlog};
use attn_network::acp::{
    ALLOW_ALWAYS, ALLOW_ONCE, Id, PermissionOption, PermissionOutcome, REJECT_ALWAYS, REJECT_ONCE,
    RequestPermissionParams, RequestPermissionResult, TOOL_COMPLETED, TOOL_DELETE, TOOL_EDIT,
    TOOL_EXECUTE, TOOL_FAILED, TOOL_FETCH, TOOL_MOVE, TOOL_OTHER, TOOL_READ, TOOL_SEARCH, ToolCall,
    ToolCallContent, UPDATE_TOOL_CALL,
};
use attn_rt::gojson::{self, from_json};
use attn_rt::golang;
use serde::{Deserialize, Serialize};

use super::handler::{Fx, Handler};
use crate::approval::{self, Decision, Port};
use crate::chat::{Step, bound, call_id, description, diff, parse_mcp_name, subject};

const SELECTED: &str = "selected";
const CANCELLED: &str = "cancelled";

/// A permission request, as the chat holds it.
#[derive(Serialize, Deserialize)]
struct HeldRequest {
    id: Id,
    #[serde(default)]
    options: Option<Vec<PermissionOption>>,
}

from_json! {
    /// A call that the agent makes by way of its one tool for the tools of servers.
    struct Through {
        #[serde(rename = "ServerName")]
        server: String,
        #[serde(rename = "ToolName")]
        tool: String,
    }
}

fn tool_kind(kind: &str) -> ToolKind {
    match kind {
        TOOL_READ => ToolKind::READ,
        TOOL_EDIT | TOOL_DELETE | TOOL_MOVE => ToolKind::EDIT,
        TOOL_EXECUTE => ToolKind::EXECUTE,
        TOOL_SEARCH => ToolKind::SEARCH,
        TOOL_FETCH => ToolKind::FETCH,
        _ => ToolKind::OTHER,
    }
}

fn moves_or_deletes(call: &Call) -> bool {
    call.name == TOOL_DELETE || call.name == TOOL_MOVE
}

fn new_call(at: i64) -> Call {
    Call {
        tool: ToolKind::OTHER,
        status: CallStatus::RUNNING,
        started: at,
        ..Call::default()
    }
}

/// Takes over what the agent says of a call now.
fn merge(call: &mut Call, update: &ToolCall, at: i64) {
    if let Some(kind) = &update.kind {
        (call.tool, call.name) = (tool_kind(kind), kind.clone());
    }
    if let Some(title) = &update.title {
        let of_server = parse_mcp_name(title).filter(|_| call.tool == ToolKind::OTHER);
        match of_server {
            Some((server, tool)) => (call.server, call.title) = (server.into(), tool.into()),
            None => call.title.clone_from(title),
        }
    }
    if call.name.is_empty() {
        call.name = call.tool.as_str().into();
    }
    let input = update.raw_input.text();
    if !input.is_empty() && input != "{}" {
        call.input = RawJson::new(input);
        let subject = subject(&call.input);
        if !subject.is_empty() {
            call.subject = subject;
        }
    }
    let said = description(&call.input);
    if !said.is_empty() && call.tool == ToolKind::EXECUTE {
        call.title = said;
    }
    let task = update.background_task();
    if !task.is_empty() {
        call.task = task;
    }
    if !update.locations.is_empty() {
        let paths = update.locations.iter();
        call.paths = paths.map(|location| location.path.clone()).collect();
    }
    if let Some(path) = call.paths.first()
        && call.subject.is_empty()
    {
        call.subject.clone_from(path);
    }
    match update.status.as_deref() {
        Some(TOOL_COMPLETED) => (call.status, call.ended) = (CallStatus::DONE, at),
        Some(TOOL_FAILED) => (call.status, call.ended) = (CallStatus::FAILED, at),
        Some(_) => call.status = CallStatus::RUNNING,
        None => {}
    }
    let line = update.locations.first().and_then(|location| location.line);
    let line = line.filter(|line| call.tool == ToolKind::READ && *line > 0);
    let first_line = line.unwrap_or(call.output.first_line);
    let (text, diff) = shown(&update.content);
    if !text.is_empty() {
        call.output = bound(&text, call.tool == ToolKind::EXECUTE);
    }
    call.output.first_line = first_line;
    if diff.is_some() {
        call.diff = diff;
    }
}

fn shown(content: &[ToolCallContent]) -> (String, Option<Diff>) {
    let (mut text, mut changed) = (String::new(), None);
    for part in content {
        match (&part.kind[..], &part.content) {
            ("content", Some(block)) if block.kind == "text" => text += &block.text,
            ("diff", _) => {
                let old = part.old_text.as_deref().unwrap_or_default();
                changed = Some(diff(old, &part.new_text));
            }
            _ => {}
        }
    }
    (text, changed)
}

/// What a rule of the person's can allow from now on. None for a call whose kind the agent does not say.
fn lasting_subject(call: &Call) -> Option<approvaljudge::Call> {
    if call.tool == ToolKind::EXECUTE {
        return Some(approval::shell(&call.input, &["command", "CommandLine"]));
    }
    if call.tool == ToolKind::FETCH {
        return Some(approval::fetch(&call.input));
    }
    (call.name != TOOL_OTHER).then(|| approval::tool(&call.name))
}

/// Picks the agent's option of the first kind that it has one of.
fn pick(options: &[PermissionOption], kinds: [&str; 2]) -> PermissionOutcome {
    let of_kind = |kind| options.iter().find(|option| option.kind == kind);
    match kinds.into_iter().find_map(of_kind) {
        Some(option) => PermissionOutcome {
            outcome: SELECTED.into(),
            option_id: option.option_id.clone(),
        },
        None => PermissionOutcome {
            outcome: CANCELLED.into(),
            ..PermissionOutcome::default()
        },
    }
}

impl Handler {
    /// Whether the call is of a tool of attn's that no person is asked about.
    fn is_approved(&self, call: &ToolCall) -> bool {
        let def = self.chat.harness().def();
        let through = gojson::read::<Through>(call.raw_input.text().as_bytes());
        let through =
            through.filter(|through| call.name == def.mcp_caller && through.server == "attn");
        let name = match through {
            Some(through) => [def.approved_prefix, &through.tool].concat(),
            None => call.name.clone(),
        };
        def.approved_tools().contains(&name)
    }
}

impl Fx<'_> {
    pub(super) async fn tool_call(
        &mut self,
        kind: &str,
        update: &ToolCall,
        at: i64,
    ) -> Result<(), Error> {
        let id = call_id(&self.h.agent, &update.tool_call_id);
        let known = self.h.tail.call(&self.h.chat, &id).await?;
        let is_known = known.is_some();
        if !is_known {
            if kind != UPDATE_TOOL_CALL || !self.h.turn.open {
                return Ok(());
            }
            self.h.forget_early_refusal();
        }
        let mut call = known.unwrap_or_else(|| new_call(at));
        let approval = call.approval.as_ref();
        let waits = approval.is_some_and(|approval| approval.state == ApprovalState::WAITING);
        if update.ended() && waits {
            approval::cancel_call(self, &id).await;
            self.failed()?;
            call = self.h.tail.call(&self.h.chat, &id).await?.unwrap_or(call);
        }
        let was_running = call.status == CallStatus::RUNNING;
        merge(&mut call, update, at);
        if call.status == CallStatus::RUNNING || self.h.turn.open {
            self.h.tail.put_call(&id, call.clone());
        } else {
            self.h.tail.delete_call(&id);
        }
        if was_running && call.status == CallStatus::DONE && !moves_or_deletes(&call) {
            self.h.chat.report_tool(&call).await;
        }
        self.show_call(id, call, is_known);
        Ok(())
    }

    fn show_call(&mut self, id: String, call: Call, is_known: bool) {
        let data = Data::Call(Box::new(call));
        match is_known {
            true => self.st.change(Change::Set { id, data }),
            false => self.add_newest(id, data),
        }
    }

    pub(super) async fn permission(
        &mut self,
        id: &Id,
        asked: RequestPermissionParams,
        at: i64,
    ) -> Result<(), Error> {
        let request = golang::json(&HeldRequest {
            id: id.clone(),
            options: Some(asked.options).filter(|options| !options.is_empty()),
        })?;
        let request = RawJson::new(request);
        let call = call_id(&self.h.agent, &asked.tool_call.tool_call_id);
        let known = self.h.tail.call(&self.h.chat, &call).await?;
        let is_known = known.is_some();
        let mut held = known.unwrap_or_else(|| new_call(at));
        merge(&mut held, &asked.tool_call, at);
        self.h.tail.put_call(&call, held.clone());
        let subject = lasting_subject(&held);
        self.show_call(call.clone(), held, is_known);
        if self.h.is_approved(&asked.tool_call) {
            self.answer(&request, Decision::AllowOnce).await;
        } else {
            approval::ask(self, &call, subject, "", request).await;
        }
        self.failed()
    }
}

impl Port for Fx<'_> {
    fn step(&mut self) -> &mut Step {
        self.st
    }

    async fn answer(&mut self, request: &RawJson, decision: Decision) {
        let held: HeldRequest = match gojson::parse(request.text().as_bytes()) {
            Ok(held) => held,
            Err(err) => {
                self.failed = Some(err.into());
                return;
            }
        };
        let options = held.options.unwrap_or_default();
        let outcome = match decision {
            Decision::AllowOnce => pick(&options, [ALLOW_ONCE, ALLOW_ALWAYS]),
            Decision::Refused(text) => {
                let said = format!("refused/{}/{}", self.h.agent, held.id);
                self.st.say(said, text).await;
                pick(&options, [REJECT_ONCE, REJECT_ALWAYS])
            }
            Decision::Cancelled(_) => pick(&[], [REJECT_ONCE, REJECT_ALWAYS]),
        };
        if let Err(err) = self.reply(&held.id, &RequestPermissionResult { outcome }) {
            self.failed = Some(err);
        }
    }

    async fn show(&mut self, id: &str, approval: chatlog::Approval) {
        if !id.starts_with(&call_id(&self.h.agent, "")) {
            return;
        }
        match self.h.tail.call(&self.h.chat, id).await {
            Ok(Some(mut call)) => {
                call.approval = Some(approval);
                self.h.tail.put_call(id, call.clone());
                self.show_call(id.into(), call, true);
            }
            Ok(None) => {}
            Err(err) => self.failed = Some(err),
        }
    }
}
