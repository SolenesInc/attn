use attn_claude_sdk::claudesdk::Message;
use attn_harness::chatlog::{
    Add, BackgroundKind, BackgroundTask, Call, CallStatus, Change, Data, Notice, NoticeEvent,
};
use attn_rt::gojson::from_json;

use super::effects::{Fx, read};
use crate::chat::{bound, call_id, command_label};

const SUBAGENT_TASK: &str = "local_agent";
const COMMAND_TASK: &str = "local_bash";

from_json! {
    struct TaskFrame {
        task_id: String,
        tool_use_id: String,
        task_type: String,
        status: String,
        summary: String,
        reason: String,
        usage: Option<TaskUsage>,
    }

    struct TaskUsage {
        duration_ms: i64,
    }

    struct TaskProgress {
        tool_use_id: String,
        summary: String,
    }
}

/// How a task that ended in that status shows, and what a notice says of it.
fn ended_as(status: &str) -> Option<(CallStatus, &'static str)> {
    match status {
        "completed" => Some((CallStatus::DONE, "finished")),
        "failed" => Some((CallStatus::FAILED, "failed")),
        "stopped" => Some((CallStatus::INTERRUPTED, "stopped")),
        _ => None,
    }
}

fn kind_of(task_type: &str) -> BackgroundKind {
    match task_type {
        COMMAND_TASK => BackgroundKind::COMMAND,
        SUBAGENT_TASK => BackgroundKind::AGENT,
        _ => BackgroundKind::OTHER,
    }
}

impl Fx<'_> {
    pub(super) async fn task(&mut self, message: &Message) -> bool {
        let kind = message.kind();
        let raw = message.raw.get();
        if kind == "system/task_progress" {
            if let Some(progress) = read::<TaskProgress>(raw)
                && read::<TaskFrame>(raw).is_some()
            {
                self.subagent_progress(progress).await;
            }
            return true;
        }
        if kind != "system/task_started" && kind != "system/task_notification" {
            return false;
        }
        let Some(frame) = read::<TaskFrame>(raw) else {
            return true;
        };
        if kind == "system/task_started" {
            self.subagent_started(frame).await;
        } else {
            self.background(&frame).await;
            self.subagent_ended(frame).await;
        }
        true
    }

    async fn subagent_started(&mut self, frame: TaskFrame) {
        if frame.task_type != SUBAGENT_TASK || frame.tool_use_id.is_empty() {
            return;
        }
        if let Some(mut call) = self.call(&frame.tool_use_id).await {
            (call.task, call.status, call.ended) = (frame.task_id, CallStatus::RUNNING, 0);
            self.put_call(&frame.tool_use_id, call, true);
        }
    }

    async fn subagent_progress(&mut self, progress: TaskProgress) {
        if progress.summary.is_empty() {
            return;
        }
        let call = self.running_subagent(&progress.tool_use_id).await;
        if let Some(mut call) = call.filter(|call| call.title != progress.summary) {
            call.title = progress.summary;
            self.put_call(&progress.tool_use_id, call, true);
        }
    }

    async fn subagent_ended(&mut self, frame: TaskFrame) {
        let Some(mut call) = self.running_subagent(&frame.tool_use_id).await else {
            return;
        };
        let Some((status, _)) = ended_as(&frame.status) else {
            return;
        };
        let took = frame.usage.map_or(0, |usage| usage.duration_ms);
        call.status = status;
        call.ended = match took > 0 {
            true => call.started + took,
            false => self.at(),
        };
        if !frame.summary.is_empty() {
            call.output = bound(&frame.summary, false);
        }
        self.put_call(&frame.tool_use_id, call, true);
    }

    async fn running_subagent(&mut self, tool_use: &str) -> Option<Call> {
        if tool_use.is_empty() {
            return None;
        }
        let call = self.call(tool_use).await?;
        (!call.task.is_empty() && call.status == CallStatus::RUNNING).then_some(call)
    }

    /// Notes, before the turn Claude starts by itself, which work it left in the background ended.
    async fn background(&mut self, frame: &TaskFrame) {
        let Some((_, words)) = ended_as(&frame.status) else {
            return;
        };
        if self.m.turn.open || !frame.reason.is_empty() {
            return;
        }
        let what = self.task_description(frame).await;
        if what.is_empty() {
            return;
        }
        self.st.change(Change::Add(Add {
            id: self.line_id("task"),
            data: Data::Notice(Notice {
                event: NoticeEvent::BACKGROUND,
                text: format!("{what} {words}"),
                at: self.at(),
                ..Notice::default()
            }),
        }));
    }

    pub(super) fn in_background(&self) -> Vec<BackgroundTask> {
        if self.exit.is_some() {
            return Vec::new();
        }
        let tasks = self.s.core.tasks().into_iter();
        let mut running: Vec<BackgroundTask> = tasks
            .filter(|task| !task.ambient)
            .map(|task| BackgroundTask {
                id: task.id,
                kind: kind_of(&task.task_type),
                description: task.description,
                started: task.start_time,
            })
            .collect();
        running.sort_by_key(|task| task.started);
        running
    }

    async fn task_description(&mut self, frame: &TaskFrame) -> String {
        let named = self.known_tasks().iter();
        let mut named = named.filter(|task| task.id == frame.task_id);
        if let Some(task) = named.find(|task| !task.description.is_empty()) {
            return task.description.clone();
        }
        if !frame.tool_use_id.is_empty()
            && let Some(call) = self.call(&frame.tool_use_id).await
        {
            let label = command_label(&call);
            if !label.is_empty() {
                return label;
            }
        }
        frame.summary.clone()
    }

    /// The call entry a subagent's call goes under: the call that started the subagent, or, for a subagent a subagent
    /// started, the call that started the first.
    pub(super) async fn parent_of(&mut self, tool_use: &str) -> String {
        match self.call(tool_use).await {
            Some(call) if !call.parent.is_empty() => call.parent,
            _ => call_id(&self.m.agent, tool_use),
        }
    }
}
