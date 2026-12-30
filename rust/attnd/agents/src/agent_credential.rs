//! What attn hands an agent, so that a call to its tools proves which session made it.

use std::sync::Arc;

use attn_foundation::command::{self, Caller, HandlerError, Refusal};
use attn_foundation::who::Address;
use attn_harness::harness::{Adapter, AgentTools, Kind, chat_anchor};
use attn_network::json::Raw;
use attn_rt::files;
use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use sha2::Sha256;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::agents::Agents;
use attnd_state::agents::agent_credential::{AGENT_KEY_BYTES, AgentKey, LoadedKey};
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const AGENT_KEY_FILE: &str = "agent-key";

const TERMINAL: &str = "t";

const SERVER: &str = "s";

const CHAT: &str = "c";

const CHAT_DRIVER: &str = "d";

type Result<T> = std::result::Result<T, HandlerError>;

pub fn register(f: &mut Features) {
    f.step(Step::AgentKey, |d, _| async move {
        if let Err(err) = d.agent_key().await {
            d.logf(&format!("agent tools refuse every call: {err}"));
        }
        Ok(())
    });
}

/// Whom a credential names: a terminal, a server of a harness, or a chat.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Subject<'a> {
    kind: &'a str,
    name: &'a str,
}

#[methods]
impl AgentKey {
    fn signature(&self, subject: &str) -> Hmac<Sha256> {
        let mut mac = Hmac::new_from_slice(&self.0).expect("HMAC takes a key of any length");
        mac.update(subject.as_bytes());
        mac
    }

    fn sign(&self, of: Subject<'_>) -> String {
        let subject = format!("{}.{}", of.kind, of.name);
        let signature = self.signature(&subject).finalize().into_bytes();
        format!("{subject}.{}", hex(&signature))
    }

    fn verify<'a>(&self, token: &'a str) -> std::result::Result<Subject<'a>, String> {
        let read = token.rsplit_once('.').and_then(|(subject, signature)| {
            let (kind, name) = subject.split_once('.')?;
            let known = [TERMINAL, SERVER, CHAT, CHAT_DRIVER].contains(&kind) && !name.is_empty();
            known.then_some((subject, signature, Subject { kind, name }))
        });
        let Some((subject, signature, of)) = read else {
            let size = token.len();
            return Err(format!(
                "the bearer token, {size} bytes, is not an agent credential"
            ));
        };
        let signature = is_lower_hex(signature)
            .then(|| from_hex(signature))
            .flatten();
        let signed = signature
            .is_some_and(|signature| self.signature(subject).verify_slice(&signature).is_ok());
        match signed {
            true => Ok(of),
            false => Err(format!(
                "the bearer token for {subject} is not signed by this daemon's agent key"
            )),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is_lower_hex(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: &u8| char::from(*byte).to_digit(16);
    let pairs = text.as_bytes().chunks(2);
    pairs
        .map(|pair| match pair {
            [high, low] => u8::try_from(digit(high)? * 16 + digit(low)?).ok(),
            _ => None,
        })
        .collect()
}

/// The key, and whether it took the place of a file that held none.
fn load_agent_key(fs: &Fs, dir: &str) -> std::result::Result<(AgentKey, bool), PathError> {
    let path = format!("{dir}/{AGENT_KEY_FILE}");
    let found = match fs.read(&path) {
        Ok(held) => Some(held),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(PathError::new("open", &path, err)),
    };
    let held = found.as_deref().and_then(|held| {
        let secret = from_hex(std::str::from_utf8(held).ok()?.trim())?;
        secret.try_into().ok()
    });
    if let Some(secret) = held {
        return Ok((AgentKey(secret), false));
    }
    Ok((write_agent_key(fs, dir, &path)?, found.is_some()))
}

fn write_agent_key(fs: &Fs, dir: &str, path: &str) -> std::result::Result<AgentKey, PathError> {
    use std::io::Write;

    let mut key = [0; AGENT_KEY_BYTES];
    getrandom::fill(&mut key).map_err(|err| PathError::new("read", "random bytes", err.into()))?;
    let failed = |op, at: &str| {
        let at = at.to_string();
        move |err| PathError::new(op, &at, err)
    };
    fs.create_dir_all(dir, 0o700)
        .map_err(failed("mkdir", dir))?;
    let (mut file, draft) = fs
        .create_temp(dir, &format!("{AGENT_KEY_FILE}."))
        .map_err(failed("open", path))?;
    let draft_name = draft.to_string_lossy().into_owned();
    let written = file
        .write_all(hex(&key).as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| files::close(file))
        .map_err(failed("write", &draft_name))
        .and_then(|()| {
            fs.rename(&draft, path)
                .map_err(failed("rename", &draft_name))
        });
    if let Err(err) = written {
        let _ = fs.remove_file(&draft);
        return Err(err);
    }
    Ok(AgentKey(key))
}

/// Who calls attn's tools.
pub struct ToolCaller {
    pub who: String,
    pub is_chat: bool,
    pub from: CalledFrom,
}

pub enum CalledFrom {
    Caller(Caller),
    /// A shared chat driver (such as attnx protocol 2) whose calls each carry `_meta["attn/actor"]`.
    ChatDriver {
        main_session_id: String,
        driver_file: String,
    },
    /// A harness's server, whose calls each say which session they are from.
    EachCall {
        server: Arc<dyn Adapter>,
        subject: String,
    },
}

#[derive(Deserialize)]
struct ActorMetaEnvelope {
    #[serde(rename = "attn/actor")]
    actor: Option<ActorMeta>,
}

#[derive(Deserialize)]
struct ActorMeta {
    root: i64,
    conversation: i64,
    session: String,
    #[serde(default)]
    anchor: Option<String>,
}

#[methods]
impl Agents {
    fn key(&self) -> &LoadedKey {
        &self.key
    }
}

#[methods]
impl Daemon {
    pub async fn agent_key(&self) -> std::result::Result<&AgentKey, String> {
        let load = || async {
            let dir = self.data_root.to_string_lossy().into_owned();
            let loaded = files::run(move |fs| load_agent_key(fs, &dir)).await;
            let (key, replaced) =
                loaded.map_err(|err| format!("attn cannot read its key for agent tools: {err}"))?;
            if replaced {
                self.logf(&format!(
                    "agent tools: {AGENT_KEY_FILE} held no key, so attn replaced it with a new one"
                ));
            }
            Ok(key)
        };
        self.agents.key().get_or_try_init(load).await
    }

    /// How an agent in a harness's server calls attn's tools. None while attn has no key.
    pub async fn tools_of_server(&self, subject: &str) -> Option<AgentTools> {
        self.agent_tools_for(SERVER, subject).await
    }

    pub async fn tools_of_terminal(&self, terminal: &str) -> Option<AgentTools> {
        self.agent_tools_for(TERMINAL, terminal.trim()).await
    }

    pub async fn tools_of_chat(&self, session: &str) -> Option<AgentTools> {
        self.agent_tools_for(CHAT, session).await
    }

    pub async fn tools_of_chat_driver(
        &self,
        main_session: &str,
        driver_file: &str,
    ) -> Option<AgentTools> {
        let (main_session, driver_file) = (main_session.trim(), driver_file.trim());
        if main_session.is_empty()
            || driver_file.is_empty()
            || main_session.contains([':', '.', '\r', '\n'])
            || driver_file.contains(['\r', '\n'])
        {
            return None;
        }
        let subject = format!("{main_session}:{driver_file}");
        self.agent_tools_for(CHAT_DRIVER, &subject).await
    }

    async fn agent_tools_for(&self, kind: &str, name: &str) -> Option<AgentTools> {
        let key = self.agent_key().await.ok()?;
        let url = format!("http://127.0.0.1:{}/mcp", self.ws_port);
        let is_chat = kind == CHAT || kind == CHAT_DRIVER;
        Some(self.described_tools(url, key.sign(Subject { kind, name }), is_chat))
    }

    pub async fn agent_tools_served(&self) -> bool {
        self.agent_key().await.is_ok()
    }

    /// Whether an agent of the harness is given attn's tools, so that texts to it name commands as calls.
    pub async fn carries_agent_tools(&self, agent: &str, kind: Kind) -> bool {
        self.agent_tools_served().await && self.facts_or_none(agent, kind).agent_tools
    }

    /// Whether the agent of a session calls attn's commands as tools.
    pub async fn session_carries_agent_tools(&self, session: &str) -> bool {
        let intent = self.store.launch_intent(session).await;
        intent.is_some_and(|intent| intent.agent_tools) && self.agent_tools_served().await
    }

    pub async fn address_carries_agent_tools(&self, address: &Address) -> bool {
        let Ok(recipient) = self.inbox_recipient(address).await else {
            return false;
        };
        if let Some(holder) = recipient.holder {
            return self.session_carries_agent_tools(&holder.id).await;
        }
        let Some(key) = recipient.member else {
            return false;
        };
        let Ok(member) = self.crew_member(&key.to_string()).await else {
            return false;
        };
        self.carries_agent_tools(
            &member.harness(),
            Kind::read(member.session_kind()).unwrap_or_default(),
        )
        .await
    }

    pub async fn tool_caller(self: &Arc<Self>, token: &str) -> Result<ToolCaller> {
        let of = self.agent_key().await?.verify(token)?;
        let name = of.name;
        if of.kind == CHAT {
            if self
                .store
                .across_profiles("chat credential checks whether its session is still open")
                .session(name)
                .await
                .is_none()
            {
                return Err(format!("chat {name} has ended").into());
            }
            return Ok(ToolCaller {
                who: format!("chat {name}"),
                is_chat: true,
                from: CalledFrom::Caller(self.session_caller(name).await),
            });
        }
        if of.kind == CHAT_DRIVER {
            let Some((main_session, driver_file)) = name.split_once(':') else {
                return Err("chat driver credential is malformed".into());
            };
            if main_session.is_empty() || driver_file.is_empty() {
                return Err("chat driver credential is malformed".into());
            }
            if self
                .store
                .across_profiles("chat driver credential checks whether its main session is open")
                .session(main_session)
                .await
                .is_none()
            {
                return Err(format!("chat {main_session} has ended").into());
            }
            let active = self.store.session_driver(main_session).await;
            if !active.is_some_and(|driver| driver.driver_file == driver_file) {
                return Err(format!("chat driver for {main_session} is no longer active").into());
            }
            return Ok(ToolCaller {
                who: format!("chat driver {main_session}"),
                is_chat: true,
                from: CalledFrom::ChatDriver {
                    main_session_id: main_session.into(),
                    driver_file: driver_file.into(),
                },
            });
        }
        if of.kind == TERMINAL {
            if self.resolve_caller(name).await.is_none() && !self.terminal_live(name).await {
                return Err(format!("terminal {name} has ended").into());
            }
            let session = self.session_in_terminal(name).await;
            let caller = match session.is_empty() {
                true => Caller {
                    terminal: name.into(),
                    ..Caller::default()
                },
                false => self.session_caller(&session).await,
            };
            return Ok(ToolCaller {
                who: format!("terminal {name}"),
                is_chat: false,
                from: CalledFrom::Caller(caller),
            });
        }
        let server = self.credential_owner(name);
        let server = server.ok_or_else(|| format!("attn holds no server at {name}"))?;
        let resolver = server.caller_resolver();
        let resolver = resolver.ok_or_else(|| format!("attn holds no server at {name}"))?;
        let known = resolver.authenticate(name)?;
        let from = match known.per_call {
            true => CalledFrom::EachCall {
                subject: name.into(),
                server: server.clone(),
            },
            false => CalledFrom::Caller(self.session_caller(&known.session).await),
        };
        Ok(ToolCaller {
            who: known.who,
            is_chat: false,
            from,
        })
    }

    pub async fn session_caller(&self, session: &str) -> Caller {
        let row = self
            .store
            .across_profiles("the session is what gives the caller its profile")
            .session(session)
            .await;
        Caller {
            session: session.into(),
            profile: row.map(|row| row.profile_id).unwrap_or_default(),
            ..Caller::default()
        }
    }

    pub async fn resolve_chat_driver_actor(
        &self,
        main_session_id: &str,
        driver_file: &str,
        meta: &Raw,
    ) -> (String, Caller, Option<Refusal>) {
        let default_who = format!("chat driver {main_session_id}");
        let refuse_actor = |who: String, message: String| {
            (
                who,
                Caller::default(),
                Some(Refusal {
                    code: command::CODE_NO_SESSION.into(),
                    message,
                    ..Refusal::default()
                }),
            )
        };
        let parsed: Option<ActorMeta> = serde_json::from_str::<ActorMetaEnvelope>(meta.text())
            .ok()
            .and_then(|env| env.actor);
        let Some(actor) = parsed else {
            return refuse_actor(
                default_who,
                "chat driver call is missing attn/actor metadata".into(),
            );
        };
        let target = actor.session.trim();
        if target.is_empty() || actor.root <= 0 || actor.conversation <= 0 {
            return refuse_actor(
                default_who,
                "chat driver call has invalid attn/actor metadata".into(),
            );
        }
        let store = self
            .store
            .across_profiles("the family driver credential validates the actor against its own main session and profile");
        let Some(main) = store.session(main_session_id).await else {
            return refuse_actor(default_who, format!("chat {main_session_id} has ended"));
        };
        let Some(active) = self.store.session_driver(main_session_id).await else {
            return refuse_actor(
                default_who,
                format!("chat driver for {main_session_id} is no longer active"),
            );
        };
        if active.driver_file != driver_file || active.profile_id != main.profile_id {
            return refuse_actor(
                default_who,
                format!(
                    "chat driver credential for {main_session_id} does not match the active driver"
                ),
            );
        }
        if actor.root != active.root_conversation {
            return refuse_actor(
                format!("chat {target}"),
                format!(
                    "actor root conversation {} does not match active root {}",
                    actor.root, active.root_conversation
                ),
            );
        }
        if let Some(anchor) = actor.anchor.as_deref().filter(|a| !a.is_empty())
            && anchor != chat_anchor(target)
        {
            return refuse_actor(
                format!("chat {target}"),
                format!("actor anchor does not match session {target}"),
            );
        }
        if target == main_session_id {
            if actor.conversation != active.root_conversation {
                return refuse_actor(
                    format!("chat {target}"),
                    format!(
                        "main actor conversation {} does not match active root {}",
                        actor.conversation, active.root_conversation
                    ),
                );
            }
            return (
                format!("chat {target}"),
                self.session_caller(target).await,
                None,
            );
        }
        let who = format!("subagent chat {target}");
        let Some(link) = self.store.session_link(target).await else {
            return refuse_actor(
                who,
                format!("session {target} is not linked to chat {main_session_id}"),
            );
        };
        if link.main_session_id != main_session_id
            || link.driver_file != driver_file
            || link.root_conversation != active.root_conversation
            || link.agent_conversation != actor.conversation
            || link.profile_id != main.profile_id
        {
            return refuse_actor(
                who,
                format!("session {target} does not match this driver, root, or profile"),
            );
        }
        if link.archived {
            return refuse_actor(who, format!("subagent chat {target} is archived"));
        }
        let Some(child) = store.session(target).await else {
            return refuse_actor(who, format!("subagent chat {target} has ended"));
        };
        if child.profile_id != main.profile_id {
            return refuse_actor(
                who,
                format!("subagent chat {target} belongs to another profile"),
            );
        }
        (who, self.session_caller(target).await, None)
    }
}
