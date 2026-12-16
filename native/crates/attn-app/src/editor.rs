use std::cell::RefCell;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use rune::Tx;

use crate::State;

/// How much of a file is read to tell text from anything else.
const SNIFFED_BYTES: usize = 8 * 1024;

const EDITOR_ELSE_VISUAL_ELSE_NOTHING: &str =
    r#"sh -c 'exec ${EDITOR:-${VISUAL:?EDITOR (or VISUAL) is not set}} "$@"' sh"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorLaunch {
    pub command: String,
    pub cwd: PathBuf,
}

thread_local! {
    static RECORDED: RefCell<Option<Vec<EditorLaunch>>> = const { RefCell::new(None) };
}

pub fn record_editor_launches() {
    RECORDED.set(Some(Vec::new()));
}

pub fn take_editor_launches() -> Vec<EditorLaunch> {
    RECORDED.with_borrow_mut(|r| r.as_mut().map(std::mem::take).unwrap_or_default())
}

pub(crate) fn unavailable(session: Option<&attn_protocol::Session>) -> Option<&'static str> {
    match session {
        None => Some("No active session"),
        Some(s) if s.directory.trim().is_empty() => Some("No session folder"),
        Some(_) => None,
    }
}

pub(crate) fn open_session(state: &mut State, session: &str, tx: &mut Tx) {
    let session = state.facts.sessions.iter().find(|s| s.id == session);
    if let Some(reason) = unavailable(session) {
        state.window.notify(reason.to_owned(), tx);
        return;
    }
    let session = session.expect("unavailable without a session");
    let folder = session.directory.trim().to_owned();
    let refused =
        crate::machine::Machines::of(&state.facts).refuse_open(&folder, session.host.as_deref());
    if let Some(refusal) = refused {
        return state.window.notify(refusal, tx);
    }
    if runs_in_terminal(state) {
        let host = session.host.clone().filter(|h| !h.is_empty());
        let beside = crate::sidebar::pane_of(state, &session.id);
        return open_in_terminal(state, ".", None, folder, host, beside, tx);
    }
    let opened = launch(
        crate::machine::settings(&state.facts)
            .get(crate::settings::EDITOR)
            .map(String::as_str),
        folder,
    );
    if let Err(message) = opened {
        state.window.notify(message, tx);
    }
}

pub(crate) fn runs_in_terminal(state: &State) -> bool {
    crate::setting::on(
        &crate::machine::settings(&state.facts),
        crate::settings::EDITOR_IN_TERMINAL,
    )
}

pub(crate) fn edits_as_text(path: &str) -> bool {
    if path.contains(|c: char| c.is_control() || c == '\\')
        || !Path::new(path).metadata().is_ok_and(|m| m.is_file())
    {
        return false;
    }
    let mut head = Vec::new();
    let read = File::open(path).and_then(|f| f.take(SNIFFED_BYTES as u64).read_to_end(&mut head));
    let utf8 = std::str::from_utf8(&head).map_or_else(
        |e| e.error_len().is_none() && head.len() == SNIFFED_BYTES,
        |_| true,
    );
    read.is_ok() && utf8 && !head.contains(&0)
}

fn names_a_program(editor: &str) -> bool {
    editor
        .split_whitespace()
        .any(|word| !word.starts_with('$') || word.contains('/'))
}

pub(crate) fn open_in_terminal(
    state: &mut State,
    target: &str,
    line: Option<u32>,
    cwd: String,
    host: Option<String>,
    beside: Option<(String, String)>,
    tx: &mut Tx,
) {
    let settings = crate::machine::settings(&state.facts);
    let editor = settings
        .get(crate::settings::EDITOR)
        .map(|e| e.trim())
        .filter(|e| names_a_program(e))
        .unwrap_or(EDITOR_ELSE_VISUAL_ELSE_NOTHING);
    let line = line.map(|n| format!(" +{n}")).unwrap_or_default();
    let command = format!("{editor}{line} {}", crate::held_shell::quoted(target));
    let (desktop, anchor) = beside.unzip();
    crate::picker::spawn(
        state,
        crate::picker::Spawn {
            path: cwd,
            agent: crate::picker::TERMINAL.to_owned(),
            yolo: false,
            desktop,
            anchor,
            direction: crate::picker::Direction::Vertical,
            label: None,
            host,
            worktree: None,
            repository: None,
            command: Some(command),
        },
        tx,
    );
}

fn launch(editor: Option<&str>, cwd: String) -> Result<(), String> {
    let editor = editor
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_owned)
        .or_else(|| std::env::var("EDITOR").ok())
        .or_else(|| std::env::var("VISUAL").ok())
        .ok_or_else(|| "EDITOR (or VISUAL) is not set".to_owned())?;
    let cwd = PathBuf::from(cwd);
    if !cwd.exists() {
        return Err(format!("Directory does not exist: {}", cwd.display()));
    }
    let launch = EditorLaunch {
        command: format!("{editor} ."),
        cwd,
    };
    if RECORDED.with_borrow_mut(|r| r.as_mut().map(|r| r.push(launch.clone())).is_some()) {
        return Ok(());
    }
    let mut editor = Command::new("sh")
        .arg("-lc")
        .arg(&launch.command)
        .current_dir(&launch.cwd)
        .spawn()
        .map_err(|e| format!("Failed to open editor: {e}"))?;
    let _ = rune::task::spawn("editor", move || drop(editor.wait()));
    Ok(())
}
