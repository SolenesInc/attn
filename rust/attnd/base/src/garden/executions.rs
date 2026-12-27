use attn_garden::garden::Execution;

pub fn merge(current: &Execution, observed: &Execution) -> Execution {
    let newer = |current: &String, observed: &String| match observed.is_empty() {
        true => current.clone(),
        false => observed.clone(),
    };
    Execution {
        session_id: match observed.session_id.is_empty() {
            true => current.session_id.clone(),
            false => observed.session_id.clone(),
        },
        machine: current.machine.clone().or(observed.machine.clone()),
        cwd: newer(&current.cwd, &observed.cwd),
        agent: newer(&current.agent, &observed.agent),
        repository_root: newer(&current.repository_root, &observed.repository_root),
        repository_subdir: newer(&current.repository_subdir, &observed.repository_subdir),
        branch: newer(&current.branch, &observed.branch),
        captured_at: newer(&current.captured_at, &observed.captured_at),
        ..current.clone()
    }
}
