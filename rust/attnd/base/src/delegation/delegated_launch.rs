use attn_foundation::sessionref;
use attn_protocol::go_values::MAX_NOTE_BYTES;
use attn_store::SessionExitScreen;

const SCREEN_IN_NOTE: usize = MAX_NOTE_BYTES as usize / 2;

pub fn describe_exit(exit: &SessionExitScreen) -> String {
    match exit.exit_signal.as_str() {
        "" => format!("code {}", exit.exit_code),
        signal => format!("code {} ({signal})", exit.exit_code),
    }
}

pub fn went_wrong(exit: &SessionExitScreen) -> bool {
    exit.exit_code != 0 || !exit.exit_signal.is_empty()
}

pub fn indented(text: &str, by: &str) -> String {
    text.split('\n')
        .map(|line| format!("{by}{line}\n"))
        .collect()
}

pub fn exit_error(agent: &str, session: &str, exit: &SessionExitScreen) -> String {
    let (how, short) = (describe_exit(exit), sessionref::short(session));
    let mut text = format!("{agent} exited with {how} before its first turn (session {short})");
    if went_wrong(exit) {
        text += &format!("; `attn agent peek {short}` shows what it left");
    }
    let screen = exit.text.trim_end_matches('\n');
    if !screen.is_empty() {
        text += &format!("\nscreen at exit:\n{}", indented(screen, "  "));
    }
    text.trim_end_matches('\n').into()
}

/// The end of a screen, which says why the agent ended.
pub fn screen_tail(text: &str) -> String {
    let text = text.trim_end_matches('\n');
    match text.len().checked_sub(SCREEN_IN_NOTE) {
        None | Some(0) => text.into(),
        Some(cut) => {
            let kept = String::from_utf8_lossy(&text.as_bytes()[cut..]);
            format!("[first {cut} bytes omitted]\n{kept}")
        }
    }
}
