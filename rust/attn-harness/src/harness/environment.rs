use attn_foundation::{config, launchenv};
use attn_protocol::go_values::SERVER_CALLER_PREFIX;

use super::{Host, SessionID, TerminalID};

/// The environment variables by which a harness's server tells its tool callers apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallerEnv {
    pub scope: String,
    pub conversation: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerCaller {
    pub variable: String,
    pub scope: String,
    pub conversation: String,
}

impl ServerCaller {
    pub fn terminal(&self) -> TerminalID {
        let scope = match &self.scope[..] {
            "" => String::new(),
            scope => format!("@{scope}"),
        };
        let (variable, conversation) = (&self.variable, &self.conversation);
        TerminalID::new(format!(
            "{SERVER_CALLER_PREFIX}{variable}{scope}:{conversation}"
        ))
    }
}

const CHAT_ANCHOR_PREFIX: &str = "chat/";

pub fn chat_anchor(session: &str) -> TerminalID {
    TerminalID::new(format!("{CHAT_ANCHOR_PREFIX}{session}"))
}

pub fn chat_of_anchor(terminal: &str) -> Option<SessionID> {
    let session = terminal.strip_prefix(CHAT_ANCHOR_PREFIX)?;
    (!session.is_empty()).then(|| SessionID::new(session))
}

pub fn parse_server_caller(terminal: &str) -> Option<ServerCaller> {
    let rest = terminal.trim().strip_prefix(SERVER_CALLER_PREFIX)?;
    let (named, conversation) = rest.split_once(':')?;
    let (variable, scope) = named.split_once('@').unwrap_or((named, ""));
    Some(ServerCaller {
        variable: variable.into(),
        scope: scope.into(),
        conversation: conversation.into(),
    })
}

pub fn caller_env_keys(callers: &[CallerEnv]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    let named = callers.iter().flat_map(|c| [&c.scope, &c.conversation]);
    for key in named {
        if !key.is_empty() && !keys.contains(key) {
            keys.push(key.clone());
        }
    }
    keys
}

pub fn terminal_from_env(callers: &[CallerEnv]) -> TerminalID {
    let terminal = config::env("ATTN_TERMINAL_ID");
    if !terminal.is_empty() {
        return TerminalID::new(terminal);
    }
    let mut named = callers
        .iter()
        .filter(|caller| !caller.scope.is_empty() && !caller.conversation.is_empty())
        .map(|caller| (caller, config::env(&caller.scope)));
    let Some((caller, scope)) = named.find(|(_, scope)| !scope.is_empty()) else {
        return TerminalID::new(config::env("ATTN_SESSION_ID"));
    };
    let conversation = config::env(&caller.conversation).trim().to_string();
    if conversation.is_empty() {
        return TerminalID::default();
    }
    ServerCaller {
        variable: caller.conversation.clone(),
        scope,
        conversation,
    }
    .terminal()
}

/// This process's environment, each entry NAME=value.
pub fn environ() -> Vec<String> {
    let set = std::env::vars_os();
    set.map(|(name, value)| format!("{}={}", name.to_string_lossy(), value.to_string_lossy()))
        .collect()
}

pub async fn user_env(host: &dyn Host) -> Vec<String> {
    launchenv::merge_environment(&environ(), &host.login_env().await)
}
