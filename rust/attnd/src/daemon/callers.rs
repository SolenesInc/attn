use attn_protocol::{RunCommandMessage, session_id};
use attn_rt::golang::quote;
use attn_rt::receive::SocketCaller;
use attn_store::StoreError;
use serde_json::{Value, json};

use super::Daemon;

/// Whose sessions a command sees: those of one profile, or all when none is named.
#[derive(Debug)]
pub struct Caller {
    pub profile: String,
}

impl Caller {
    pub fn sees(&self, profile: &str) -> bool {
        self.profile.is_empty() || self.profile == profile
    }
}

#[derive(Debug)]
pub struct CommandRefusal {
    code: &'static str,
    message: String,
    /// The caller named something wrong, so the command answers with its own refusal alone.
    arguments: bool,
}

impl CommandRefusal {
    pub fn usage(message: String) -> CommandRefusal {
        CommandRefusal::argument("usage", message)
    }

    fn argument(code: &'static str, message: String) -> CommandRefusal {
        CommandRefusal {
            code,
            message,
            arguments: true,
        }
    }

    pub fn refused(code: &'static str, message: String) -> CommandRefusal {
        CommandRefusal {
            code,
            message,
            arguments: false,
        }
    }

    pub fn answer(self) -> Value {
        let mut answer =
            json!({"ok": false, "command_refusal": {"code": self.code, "message": self.message}});
        if !self.arguments {
            answer["error"] = json!(self.message);
            answer["refusal"] = json!(self.code);
        }
        answer
    }
}

impl From<StoreError> for CommandRefusal {
    fn from(err: StoreError) -> CommandRefusal {
        CommandRefusal::refused("unclassified", err.to_string())
    }
}

impl Daemon {
    /// Go's framedCaller: the session or profile the command names, else the session whose terminal sent it.
    pub async fn framed_caller(
        &self,
        from: &SocketCaller,
        m: &RunCommandMessage,
    ) -> Result<Caller, CommandRefusal> {
        let requested = m.profile_id.as_deref().unwrap_or_default().trim();
        let named = m.session_id.as_deref().unwrap_or_default().trim();
        if !from.session.is_empty() && from.profile.is_empty() {
            return Err(unknown_session(&from.session));
        }
        let profile = if !named.is_empty() {
            self.named_session(named, &from.profile).await?
        } else if !from.session.is_empty() {
            from.profile.clone()
        } else {
            let profile = match requested {
                "" => String::new(),
                requested => self.requested_profile(requested).await?.0,
            };
            return Ok(Caller { profile });
        };
        if !requested.is_empty() {
            self.require_same_profile(&profile, requested).await?;
        }
        Ok(Caller { profile })
    }

    /// Go's resolveSession, for the profile of the session.
    async fn named_session(&self, named: &str, scope: &str) -> Result<String, CommandRefusal> {
        let in_scope = |profile: &String| scope.is_empty() || profile == scope;
        let open = self.store.session(named).await.map(|s| s.profile_id);
        if let Some(profile) = open.filter(in_scope) {
            return Ok(profile);
        }
        let entry = self.store.session_ledger_entry(named).await;
        if let Some(profile) = entry.map(|entry| entry.profile_id).filter(in_scope) {
            return Ok(profile);
        }
        let live = named.strip_prefix("session:").unwrap_or(named);
        if !live.is_empty() {
            let mut open = self.store.sessions("").await;
            open.retain(|session| in_scope(&session.profile_id));
            if let Some(exact) = open.iter().find(|session| session.id == live) {
                return Ok(exact.profile_id.clone());
            }
            open.retain(|session| session_id::names(live, &session.id));
            match open.as_slice() {
                [] => {}
                [only] => return Ok(only.profile_id.clone()),
                _ => return Err(ambiguous_session(named)),
            }
        }
        let closed = self.store.closed_sessions_named(named, scope, 2).await?;
        match closed.as_slice() {
            [] => Err(unknown_session(named)),
            [only] => Ok(only.profile_id.clone()),
            _ => Err(ambiguous_session(named)),
        }
    }

    /// The id and the name of the profile that --profile means.
    async fn requested_profile(&self, asked: &str) -> Result<(String, String), CommandRefusal> {
        let live = self.store.list_profiles(false).await?;
        let found = live.iter().find(|profile| {
            profile.id == asked || profile.name.to_lowercase() == asked.to_lowercase()
        });
        if let Some(profile) = found {
            return Ok((profile.id.clone(), profile.name.clone()));
        }
        let choices: Vec<String> = live
            .iter()
            .map(|profile| format!("{} ({})", quote(&profile.name), profile.id))
            .collect();
        Err(CommandRefusal::refused(
            "invalid_input",
            format!(
                "choose --profile <name|id>; available profiles: {}",
                choices.join(", ")
            ),
        ))
    }

    async fn require_same_profile(&self, own: &str, asked: &str) -> Result<(), CommandRefusal> {
        let (own_id, own_name) = self.requested_profile(own).await?;
        let (id, name) = self.requested_profile(asked).await?;
        if own_id == id {
            return Ok(());
        }
        Err(CommandRefusal::refused(
            "invalid_input",
            format!(
                "source session belongs to profile {} ({own_id}); --profile names profile {} ({id})",
                quote(&own_name),
                quote(&name)
            ),
        ))
    }
}

fn ambiguous_session(named: &str) -> CommandRefusal {
    CommandRefusal::argument(
        "ambiguous_session",
        format!(
            "the caller {} matches more than one session; give more of the full id",
            quote(named)
        ),
    )
}

fn unknown_session(id: &str) -> CommandRefusal {
    CommandRefusal::argument(
        "session_not_found",
        format!("the caller {} is not a session on this daemon", quote(id)),
    )
}
