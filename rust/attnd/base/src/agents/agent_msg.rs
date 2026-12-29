use std::time::Duration;

use attn_protocol::Session;
use attn_protocol::go_values::AGENT_MESSAGE_MAX_CHARS;
use attn_rt::golang::duration_string;
use attn_rt::golang::text::equal_fold;

pub const DEDUPE_WINDOW: Duration = Duration::from_secs(10);

pub const RATE_WINDOW: Duration = Duration::from_secs(30);

const RATE_LIMIT: usize = 8;

/// Whether an agent reads what attn types there. A shell would run it.
pub fn reads_inbox_doorbells(session: &Session) -> bool {
    !equal_fold(session.agent.trim(), "shell")
}

/// Why a message of an agent does not go out, however it is sent.
pub fn content_refusal(content: &str) -> Option<String> {
    let limit = AGENT_MESSAGE_MAX_CHARS as usize;
    match content.len() {
        0 => Some("the message is empty; there is nothing to deliver".into()),
        bytes if bytes > limit => Some(format!(
            "message is {bytes} bytes and the limit is {limit}; send the gist and point at the rest"
        )),
        _ => None,
    }
}

/// Why a message goes out too soon after the others to the same recipient, which is a `kind` such as session. `sent` is
/// how many went to it in RATE_WINDOW, and `is_repeated` whether one in DEDUPE_WINDOW had the same text.
pub fn pace_refusal(kind: &str, is_repeated: bool, sent: usize) -> Option<String> {
    if is_repeated {
        return Some(format!(
            "you already sent that exact text to this {kind} within the last {}; say something new, or wait for a reply",
            duration_string(DEDUPE_WINDOW)
        ));
    }
    (sent >= RATE_LIMIT).then(|| {
        format!(
            "rate limit: {RATE_LIMIT} messages per {} to one {kind}, and you have sent {sent}; slow down",
            duration_string(RATE_WINDOW)
        )
    })
}
