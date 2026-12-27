use attn_protocol::BackgroundTask;
use attn_rt::golang::quote;

/// What a person reads of the work that a stop left running.
pub fn running_work(tasks: &[BackgroundTask]) -> Vec<String> {
    let label = |task: &BackgroundTask| {
        let kind = task.kind.as_deref().unwrap_or_default().trim();
        let name = task.description.as_deref().unwrap_or_default().trim();
        match (kind, name) {
            ("", "") => "background task".into(),
            (kind, "") => kind.into(),
            ("", name) => quote(name),
            (kind, name) => format!("{kind} {}", quote(name)),
        }
    };
    tasks.iter().map(label).collect()
}
