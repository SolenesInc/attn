use std::sync::Arc;

use attn_protocol::{BackgroundTask, BackgroundTaskWake, TerminalID};
use attn_rt::gojson::{self, Raw};
use attn_rt::golang::text::equal_fold;
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::{Response, StatusCode};
use serde_json::{Map, Value};

use super::claudemod::{ClaudeMod, decode, status};

const TASK_RUNNING: &str = "running";
const TASK_MONITOR: &str = "monitor";

gojson::from_json! {
    pub(super) struct TurnEnd {
        terminal: TerminalID,
        transcript_path: String,
        background_tasks: Vec<Option<Map<String, Value>>>,
        session_crons: Vec<Raw>,
    }
}

impl ClaudeMod {
    pub(super) async fn serve_stop(
        self: &Arc<Self>,
        body: &[u8],
    ) -> Result<Response<Full<Bytes>>, String> {
        let end: TurnEnd = decode(body)?;
        if end.terminal.is_empty() {
            return Err("terminal is required".into());
        }
        let running = end.running_tasks();
        let (terminal, crons) = (&end.terminal, end.session_crons.len());
        let host = self.host();
        host.logf(&format!("claude mod: terminal {terminal} reported its turn's end: running_tasks={} session_crons={crons}", running.len()));
        let sessions = host.sessions();
        sessions
            .stop_hook_reported(
                terminal.as_str(),
                &end.transcript_path,
                running,
                crons as i64,
            )
            .await;
        Ok(status(StatusCode::NO_CONTENT))
    }
}

impl TurnEnd {
    pub(super) fn running_tasks(&self) -> Vec<BackgroundTask> {
        let tasks = self.background_tasks.iter().flatten();
        tasks.filter_map(running_task).collect()
    }
}

fn running_task(task: &Map<String, Value>) -> Option<BackgroundTask> {
    let field = |name: &str| {
        let text = task.get(name)?.as_str()?.trim();
        (!text.is_empty()).then(|| text.to_string())
    };
    if !equal_fold(&field("status")?, TASK_RUNNING) {
        return None;
    }
    let kind = field("type");
    let wakes = match kind.as_deref() {
        Some(TASK_MONITOR) => BackgroundTaskWake::EachEvent,
        _ => BackgroundTaskWake::Exit,
    };
    Some(BackgroundTask {
        id: field("id"),
        kind,
        description: field("description"),
        command: field("command"),
        agent_type: field("agent_type"),
        name: field("name"),
        server: field("server"),
        tool: field("tool"),
        wakes: Some(wakes),
    })
}
