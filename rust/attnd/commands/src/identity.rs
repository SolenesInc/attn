use attn_adapters::builtinfacts;
use attn_harness::harness;

use crate::client::Client;

/// The session that this process's terminal shows. Empty outside a terminal of attn.
pub fn current_session(client: &Client) -> Result<String, String> {
    let terminal = harness::terminal_from_env(&builtinfacts::caller_envs());
    if terminal.is_empty() {
        return Ok(String::new());
    }
    let session = client
        .caller_session(terminal.as_str())
        .map_err(|err| err.to_string())?;
    if session.is_empty() {
        return Err(format!("terminal {terminal} is not showing a session"));
    }
    Ok(session)
}
