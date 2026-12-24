use serde::{Deserialize, Serialize};

use super::opt::zero_list;
use super::opt::{Obj, is_false, is_zero, parse, zero};
use super::{Message, State};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackgroundState {
    #[serde(deserialize_with = "zero_list", skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<Task>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Task {
    #[serde(deserialize_with = "zero")]
    pub id: String,
    #[serde(deserialize_with = "zero", skip_serializing_if = "String::is_empty")]
    pub run_id: String,
    #[serde(
        rename = "type",
        deserialize_with = "zero",
        skip_serializing_if = "String::is_empty"
    )]
    pub task_type: String,
    #[serde(deserialize_with = "zero", skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub start_time: i64,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub ambient: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub waiting: bool,
}

impl BackgroundState {
    fn find(&self, id: &str) -> Option<usize> {
        self.tasks.iter().position(|t| t.id == id)
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct BackgroundTasksChanged {
    #[serde(deserialize_with = "zero_list")]
    tasks: Vec<ChangedTask>,
    #[serde(deserialize_with = "zero_list")]
    waiting_task_ids: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ChangedTask {
    #[serde(deserialize_with = "zero")]
    task_id: String,
    #[serde(deserialize_with = "zero")]
    run_id: String,
    #[serde(deserialize_with = "zero")]
    task_type: String,
    #[serde(deserialize_with = "zero")]
    description: String,
    #[serde(deserialize_with = "zero")]
    start_time: i64,
    #[serde(deserialize_with = "zero")]
    ambient: bool,
}

impl State {
    pub(super) fn replace_tasks(&mut self, m: &Message) {
        let Ok(frame) = parse::<BackgroundTasksChanged>(m.raw.get()) else {
            return;
        };
        let mut next: Vec<Task> = frame
            .tasks
            .into_iter()
            .map(|t| Task {
                id: t.task_id,
                run_id: t.run_id,
                task_type: t.task_type,
                description: t.description,
                start_time: t.start_time,
                ambient: t.ambient,
                waiting: false,
            })
            .collect();
        let known = &self.d.background;
        for id in frame.waiting_task_ids {
            if next.iter().any(|t| t.id == id) {
                continue;
            }
            let mut waiting = match known.find(&id).and_then(|i| known.tasks.get(i)) {
                Some(task) => task.clone(),
                None => Task {
                    id,
                    ..Task::default()
                },
            };
            waiting.waiting = true;
            next.push(waiting);
        }
        if next == self.d.background.tasks {
            return;
        }
        self.d.background.tasks = next;
        self.touch();
    }

    pub(super) fn start_task(&mut self, m: &Message) {
        let frame = Obj::lossy(m.raw.get());
        let (Some(task_id), Some(run_id)) = (
            frame.checked::<String>("task_id"),
            frame.checked::<String>("run_id"),
        ) else {
            return;
        };
        if run_id.is_empty() {
            return;
        }
        let Some(i) = self.d.background.find(&task_id) else {
            return;
        };
        let Some(task) = self.d.background.tasks.get_mut(i) else {
            return;
        };
        if run_id <= task.run_id {
            return;
        }
        task.run_id = run_id;
        task.waiting = false;
        self.touch();
    }
}
