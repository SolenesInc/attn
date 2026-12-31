use std::collections::{BTreeMap, HashMap};

use attn_harness::harness::{
    ATTN_SERVER, Authenticated, CallerResolver, Identified, Refusal, ResolvedCaller, SessionID,
    TerminalID, expand_env_template, parse_server_caller,
};
use attn_harness::{Error, RawJson};
use attn_rt::CancelCtx;
use attn_rt::gojson::{self, Raw};
use attn_rt::golang::text::equal_fold;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::api::Endpoint;
use super::harness::{OpenCode, Runtime, profile_label};
use super::server::CALL_LIMIT;
use super::view::MAX_PARENTS;

pub const PROFILE_ENV: &str = "ATTN_OPENCODE_PROFILE";
pub const CONVERSATION_ENV: &str = "OPENCODE_SESSION_ID";
const SERVER_TOOL_PREFIX: &str = "opencode:";
const CONVERSATION_META: &str = "ai.opencode/sessionID";
const TOOL_CALL_LIMIT: i64 = 600_000;

pub(super) fn tool_subject(profile: &str) -> String {
    format!("{SERVER_TOOL_PREFIX}{profile}")
}

fn profile_of(subject: &str) -> &str {
    subject.strip_prefix(SERVER_TOOL_PREFIX).unwrap_or(subject)
}

fn server_of(subject: &str) -> String {
    let profile = profile_label(profile_of(subject));
    format!("OpenCode server of profile {profile}")
}

/// The conversation that OpenCode names in a call, or empty.
pub(super) fn conversation_in(meta: &str) -> String {
    let named: Option<HashMap<String, Raw>> = gojson::read(meta.as_bytes());
    let named = named.and_then(|mut named| named.remove(CONVERSATION_META)?.read::<String>());
    named.unwrap_or_default().trim().into()
}

/// Reads each parent from the server, at most as deep as OpenCode nests.
pub(super) async fn parent_of(ctx: &CancelCtx, at: &Endpoint, id: &str) -> Result<String, Error> {
    let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
    Ok(at.session(&ctx, id).await?.parent)
}

pub(super) fn too_deep(id: &str) -> Error {
    format!("conversation {id} is more than {MAX_PARENTS} subagents deep").into()
}

impl CallerResolver for OpenCode {
    fn owns_credential(&self, subject: &str) -> bool {
        subject.starts_with(SERVER_TOOL_PREFIX)
    }

    fn authenticate(&self, subject: &str) -> Result<Authenticated, Error> {
        Ok(Authenticated {
            session: SessionID::default(),
            who: server_of(subject),
            per_call: true,
        })
    }

    fn identify_call<'a>(
        &'a self,
        subject: &'a str,
        meta: &'a RawJson,
    ) -> BoxFuture<'a, Identified> {
        Box::pin(async move {
            let refused = |who, code: &str, message, fix: &str| Identified {
                session: SessionID::default(),
                who,
                refusal: Some(Refusal {
                    code: code.into(),
                    message,
                    fix: fix.into(),
                }),
            };
            let conversation = conversation_in(meta.text());
            if conversation.is_empty() {
                return refused(
                    server_of(subject),
                    "no_conversation",
                    format!(
                        "the call's _meta names no OpenCode conversation in {CONVERSATION_META}"
                    ),
                    "Call the tool from an OpenCode conversation; OpenCode names it in _meta.",
                );
            }
            let who = format!("OpenCode conversation {conversation}");
            let profile = profile_of(subject);
            let (session, _) = self.0.caller(profile, &conversation).await;
            if session.is_empty() {
                let profile = profile_label(profile);
                return refused(
                    who,
                    "no_session",
                    format!(
                        "no session of profile {profile} holds OpenCode conversation {conversation}"
                    ),
                    "Call the tool from a conversation that an attn session shows.",
                );
            }
            Identified {
                session,
                who,
                refusal: None,
            }
        })
    }

    fn resolve_caller<'a>(&'a self, caller: &'a str) -> BoxFuture<'a, Option<ResolvedCaller>> {
        Box::pin(async move {
            let caller = parse_server_caller(caller)?;
            if caller.variable != CONVERSATION_ENV || caller.scope.is_empty() {
                return None;
            }
            let conversation = caller.conversation.trim();
            let (session, view) = self.0.caller(&caller.scope, conversation).await;
            Some(ResolvedCaller {
                session,
                view,
                profile: caller.scope,
            })
        })
    }
}

impl Runtime {
    /// The session that a tool call of the conversation is from, or of the one that started it, with the terminal that
    /// shows it. Each may be empty.
    async fn caller(&self, profile: &str, conversation: &str) -> (SessionID, TerminalID) {
        if conversation.is_empty() {
            return Default::default();
        }
        let mut found = self.local_caller(profile, conversation).await;
        if !found.0.is_empty() {
            return found;
        }
        let Some(at) = self.server(profile).state.endpoint() else {
            return Default::default();
        };
        let (ctx, _limit) = self.host.life().ctx().with_timeout(CALL_LIMIT);
        let mut id = conversation.to_string();
        for _ in 0..=MAX_PARENTS {
            let parent = match parent_of(&ctx, &at, &id).await {
                Ok(parent) => parent,
                Err(err) => {
                    self.lost_caller(profile, conversation, &err);
                    return Default::default();
                }
            };
            if parent.is_empty() {
                return found;
            }
            found = self.local_caller(profile, &parent).await;
            if !found.0.is_empty() {
                return found;
            }
            id = parent;
        }
        self.lost_caller(profile, conversation, &too_deep(&id));
        Default::default()
    }

    fn lost_caller(&self, profile: &str, conversation: &str, err: &Error) {
        let profile = profile_label(profile);
        self.logf(&format!("find the conversation a tool call of {conversation} in profile {profile} runs under: {err}"));
    }

    async fn local_caller(&self, profile: &str, root: &str) -> (SessionID, TerminalID) {
        let sessions = self.host.sessions();
        let view = self.showing(profile, root);
        if !view.is_empty()
            && let Some(session) = sessions.showing(view.as_str())
            && self.launched(session.as_str()).await
        {
            return (session, view);
        }
        let holder = sessions.holder(profile, root).await;
        if !holder.is_empty() && self.launched(holder.as_str()).await {
            return (holder, view);
        }
        (SessionID::default(), view)
    }

    /// The MCP servers of the profile's server: those of attn's plugins, and attn.
    pub async fn mcp_servers(&self, profile: &str) -> BTreeMap<String, Value> {
        let mut servers = BTreeMap::new();
        for server in self.host.plugin_mcp_servers() {
            if server.name.is_empty() || equal_fold(&server.name, "attn") {
                continue;
            }
            let entry = if !server.url.is_empty() {
                json!({
                    "headers": env_refs(&server.headers),
                    "type": "remote",
                    "url": server.url,
                })
            } else if !server.command.is_empty() {
                let command: Vec<String> =
                    [server.command].into_iter().chain(server.args).collect();
                json!({
                    "command": command,
                    "environment": env_refs(&server.env),
                    "type": "local",
                })
            } else {
                continue;
            };
            servers.insert(server.name, entry);
        }
        if let Some(tools) = self.host.server_tools(&tool_subject(profile)).await {
            let attn = attn_server(&tools.url, &tools.credential);
            servers.insert(ATTN_SERVER.into(), attn);
        }
        servers
    }
}

/// attn's server as OpenCode's config has it, with its tools beside OpenCode's own and not within Code Mode.
pub(crate) fn attn_server(url: &str, credential: &str) -> Value {
    json!({
        "codemode": false,
        "headers": { "Authorization": format!("Bearer {credential}") },
        "oauth": false,
        "timeout": { "execution": TOOL_CALL_LIMIT },
        "type": "remote",
        "url": url,
    })
}

/// The values, with what they take from the environment as OpenCode writes it.
fn env_refs(values: &BTreeMap<String, String>) -> BTreeMap<&str, String> {
    let in_opencode = |name: &str| format!("{{env:{name}}}");
    let values = values.iter();
    values
        .map(|(name, value)| (&name[..], expand_env_template(value, &in_opencode)))
        .collect()
}
