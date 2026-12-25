//! How a message of a phone is read and answered when it does not read, and what a phone changes of its own pairing.

use std::sync::Arc;

use attn_links::homegateway::*;
use attn_rt::golang::{quote, tolerant_json};
use attn_store::PhonePushBell;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_path_to_error::{Path, Segment};

use super::home_gateway::PhoneConn;
use super::pairing::PushPrefsChange;
use super::phone_push_rules::parse_home_gateway_push_rules;
use crate::daemon::{Daemon, Features};

/// Whom the answer to a message that did not read goes to.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Address {
    pub request_id: Lenient,
    pub terminal_id: Lenient,
    pub ask_id: Lenient,
    pub seed_id: Lenient,
    pub session_id: Lenient,
    pub crew_member: Lenient,
    pub artifact_id: Lenient,
    pub courier: Lenient,
}

/// A text, or nothing for a value of any other type.
#[derive(Default)]
pub struct Lenient(pub String);

impl<'de> Deserialize<'de> for Lenient {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Lenient, D::Error> {
        let value = serde_json::Value::deserialize(from)?;
        Ok(Lenient(value.as_str().unwrap_or_default().into()))
    }
}

/// The answer to a message that did not read, or None for one that nothing answers.
pub type Unread = fn(Address, String) -> Option<Vec<u8>>;

pub const NOTHING: Unread = |_, _| None;

/// A message as it goes to a phone.
pub fn frame_of(message: &impl Serialize) -> Result<Vec<u8>, String> {
    serde_json::to_vec(message).map_err(|err| err.to_string())
}

pub fn read_address(frame: &[u8]) -> Address {
    serde_json::from_str(&tolerant_json(frame)).unwrap_or_default()
}

/// Reads a message, or says which field has the wrong type.
pub fn read_command<M: DeserializeOwned>(cmd: &str, frame: &[u8]) -> Result<M, String> {
    let text = tolerant_json(frame);
    let mut from = serde_json::Deserializer::from_str(&text);
    serde_path_to_error::deserialize(&mut from).map_err(|err| {
        let why = err.inner().to_string();
        match mistyped(&why) {
            Some((found, wanted)) => format!(
                "this home could not read {cmd}: {} is a JSON {found} where this home reads a JSON {wanted}",
                go_path(err.path())
            ),
            None => format!("this home could not read {cmd}: {why}"),
        }
    })
}

fn go_path(path: &Path) -> String {
    let names = path.iter().map(|segment| match segment {
        Segment::Seq { index } => index.to_string(),
        Segment::Map { key } => key.clone(),
        Segment::Enum { variant } => variant.clone(),
        Segment::Unknown => "?".into(),
    });
    names.collect::<Vec<_>>().join(".")
}

/// What serde found and what it wanted, as Go names the two.
fn mistyped(why: &str) -> Option<(String, &'static str)> {
    let mismatch = why
        .strip_prefix("invalid type: ")
        .or_else(|| why.strip_prefix("invalid value: "))?;
    let (found, wanted) = mismatch.rsplit_once(", expected ")?;
    let wanted = match wanted.split(" at line ").next()? {
        "a string" => "string",
        "a boolean" => "bool",
        "a sequence" => "array",
        "a map" | "an object" => "object",
        _ => "number",
    };
    let number = |prefix| {
        found
            .strip_prefix(prefix)
            .map(|of: &str| of.trim_matches('`'))
    };
    let found = match (number("integer "), number("floating point ")) {
        (Some(of), _) | (_, Some(of)) if wanted == "number" => format!("number {of}"),
        (Some(_), _) | (_, Some(_)) => "number".into(),
        _ if found.starts_with("string") => "string".into(),
        _ if found.starts_with("boolean") => "bool".into(),
        _ if found == "sequence" => "array".into(),
        _ => "object".into(),
    };
    Some((found, wanted))
}

macro_rules! unread {
    ($($name:ident: $answer:ident { $($field:ident: $value:expr),* } $(,$said:ident)?;)*) => {$(
        pub fn $name(to: Address, why: String) -> Option<Vec<u8>> {
            let answer = $answer {
                $($field: $value(&to),)*
                ..unread!(@why $answer, why $(,$said)?)
            };
            frame_of(&answer).ok()
        }
    )*};
    (@why $answer:ident, $why:ident) => { $answer { error: $why.into(), ..$answer::new() } };
    (@why $answer:ident, $why:ident, $said:ident) => { $answer { $said: $why.into(), ..$answer::new() } };
}

fn request(to: &Address) -> String {
    to.request_id.0.clone()
}

fn ask(to: &Address) -> String {
    to.ask_id.0.clone()
}

fn member(to: &Address) -> String {
    to.crew_member.0.clone()
}

fn seed(to: &Address) -> String {
    to.seed_id.0.clone()
}

fn session(to: &Address) -> String {
    to.session_id.0.clone()
}

fn terminal(to: &Address) -> String {
    to.terminal_id.0.clone()
}

fn courier(to: &Address) -> String {
    to.courier.0.clone()
}

fn artifact(to: &Address) -> String {
    to.artifact_id.0.clone()
}

unread! {
    artifact_comment_unread: HomeGatewayArtifactCommentResult { request_id: request, artifact_id: artifact };
    artifact_get_unread: HomeGatewayArtifactError { request_id: request, artifact_id: artifact }, message;
    ask_answer_unread: HomeGatewayAskAnswerResult { request_id: request, ask_id: ask };
    ask_command_open_unread: HomeGatewayAskCommandOpenResult { request_id: request, ask_id: ask };
    ask_dismiss_unread: HomeGatewayAskDismissResult { request_id: request, ask_id: ask };
    ask_image_unread: HomeGatewayAskImageError { request_id: request }, message;
    ask_seed_mentions_unread: HomeGatewayAskSeedMentionsResult { request_id: request };
    chat_approve_unread: HomeGatewayChatApproveResult { request_id: request };
    chat_rows_unread: HomeGatewayChatRowsResult { request_id: request };
    chat_watch_unread: HomeGatewayCourierEnded { courier: courier }, reason;
    chat_picture_unread: HomeGatewayChatPictureError { request_id: request }, message;
    chat_result_unread: HomeGatewayChatResult { request_id: request };
    chat_draft_save_unread: HomeGatewayChatDraftSaveResult { request_id: request };
    crew_start_unread: HomeGatewayCrewStartResult { request_id: request, crew_member: member };
    file_unread: HomeGatewayFileError { request_id: request }, message;
    pairing_revoke_unread: HomeGatewayPairingRevokeResult { request_id: request };
    push_bell_clear_unread: HomeGatewayPushBellClearResult { request_id: request, session_id: session };
    push_bell_set_unread: HomeGatewayPushBellSetResult { request_id: request, session_id: session };
    push_prefs_set_unread: HomeGatewayPushPrefsSetResult { request_id: request };
    seed_get_unread: HomeGatewaySeedError { request_id: request }, message;
    seed_lookup_unread: HomeGatewaySeedLookupResult { request_id: request };
    seed_result_unread: HomeGatewaySeedResult { request_id: request, seed_id: seed };
    submit_prompt_unread: SubmitResult { request_id: request }, message;
    surface_action_unread: HomeGatewaySurfaceActionResult { request_id: request };
    terminal_command_unread: TerminalError { terminal_id: terminal }, message;
    sessions_closed_unread: HomeGatewaySessionsClosedResult { request_id: request };
}

pub fn register(f: &mut Features) {
    f.gateway(
        "pairing_revoke",
        pairing_revoke_unread,
        |d, conn, asked| async move { d.home_gateway_revoke_pairing(&conn, asked).await },
    );
    f.gateway(
        "push_bell_set",
        push_bell_set_unread,
        |d, conn, asked| async move { d.home_gateway_push_bell_set(&conn, asked).await },
    );
    f.gateway(
        "push_bell_clear",
        push_bell_clear_unread,
        |d, conn, asked| async move { d.home_gateway_push_bell_clear(&conn, asked).await },
    );
    f.gateway(
        "push_prefs_set",
        push_prefs_set_unread,
        |d, conn, asked| async move { d.home_gateway_push_prefs_set(&conn, asked).await },
    );
}

/// The phone that a bell is for. Empty for every phone.
fn bell_phone(conn: &PhoneConn, scope: &str) -> Result<String, String> {
    match scope {
        HOME_GATEWAY_PUSH_BELL_SCOPE_PHONE => Ok(conn.phone.id.clone()),
        HOME_GATEWAY_PUSH_BELL_SCOPE_SESSION => Ok(String::new()),
        _ => Err(format!("invalid push bell scope {}", quote(scope))),
    }
}

impl Daemon {
    async fn home_gateway_revoke_pairing(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayPairingRevoke,
    ) -> Result<(), String> {
        let phone = conn.phone.paired();
        let removed = self.remove_phone_pairing(&phone).await;
        let is_removed = removed.is_ok();
        let sent = conn
            .send(&HomeGatewayPairingRevokeResult {
                request_id: asked.request_id,
                error: removed.err(),
                ..HomeGatewayPairingRevokeResult::new()
            })
            .await;
        if !is_removed {
            return sent;
        }
        self.phone_pairing_removed(&phone).await;
        let mut why = format!(
            "phone {} revoked its pairing with profile {}",
            phone.id, phone.profile_id
        );
        if let Err(err) = sent {
            why = format!("{why}\n{err}");
        }
        Err(why)
    }

    async fn home_gateway_push_bell_set(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayPushBellSet,
    ) -> Result<(), String> {
        let set = async {
            let bell = PhonePushBell {
                device_id: bell_phone(conn, &asked.scope)?,
                session_id: asked.session_id.clone(),
                level: asked.level,
                until: asked.until.map(|until| until.at()),
                ..PhonePushBell::default()
            };
            self.set_session_push_bell(&conn.phone.profile_id, bell)
                .await
        };
        let set = set.await;
        conn.send(&HomeGatewayPushBellSetResult {
            request_id: asked.request_id,
            session_id: asked.session_id,
            error: set.err(),
            ..HomeGatewayPushBellSetResult::new()
        })
        .await
    }

    async fn home_gateway_push_bell_clear(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayPushBellClear,
    ) -> Result<(), String> {
        let clear = async {
            let phone = bell_phone(conn, &asked.scope)?;
            self.clear_session_push_bell(&conn.phone.profile_id, &phone, &asked.session_id)
                .await
        };
        let cleared = clear.await;
        conn.send(&HomeGatewayPushBellClearResult {
            request_id: asked.request_id,
            session_id: asked.session_id,
            error: cleared.err(),
            ..HomeGatewayPushBellClearResult::new()
        })
        .await
    }

    async fn home_gateway_push_prefs_set(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayPushPrefsSet,
    ) -> Result<(), String> {
        let request_id = asked.request_id.clone();
        let set = self.set_push_prefs_of_phone(conn, asked).await;
        conn.send(&HomeGatewayPushPrefsSetResult {
            request_id,
            error: set.err(),
            ..HomeGatewayPushPrefsSetResult::new()
        })
        .await
    }

    async fn set_push_prefs_of_phone(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayPushPrefsSet,
    ) -> Result<(), String> {
        let rules = asked.rules.as_ref().map(parse_home_gateway_push_rules);
        let rules = rules.transpose()?;
        let change = PushPrefsChange {
            default_level: asked.default_level,
            paused: asked.paused,
            paused_until: asked.paused_until.map(|until| until.at()),
        };
        let (phone, profile) = (&conn.phone.id, &conn.phone.profile_id);
        if change != PushPrefsChange::default() {
            self.set_phone_pairing_push_prefs(phone, profile, change)
                .await?;
        }
        match rules {
            Some(rules) => self.set_phone_push_rules(profile, &rules).await,
            None => Ok(()),
        }
    }
}
