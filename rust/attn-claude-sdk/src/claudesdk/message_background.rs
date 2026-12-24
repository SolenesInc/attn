use super::{Effects, Message, State};

pub(super) fn on_system_background_tasks_changed(s: &mut State, m: &Message, to: &mut dyn Effects) {
    s.replace_tasks(m);
    s.yield_message(m, to);
}

pub(super) fn on_system_task_started(s: &mut State, m: &Message, to: &mut dyn Effects) {
    s.start_task(m);
    s.yield_message(m, to);
}
