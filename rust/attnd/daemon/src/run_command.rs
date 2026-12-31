//! The commands of the catalog, which `attn` and the agents' tools run over the socket.

use std::sync::Arc;

use attn_foundation::command;
use attn_foundation::command::{
    CODE_AMBIGUOUS_SESSION, CODE_SESSION_NOT_FOUND, Caller, HandlerError, as_refusal, caller_role,
    refuse, session_flag_names_target,
};
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{RunCommandMessage, Session};
use attn_rt::golang::quote;
use attn_rt::receive::{Recovery, SocketCaller, within_profile};
use attn_rt::socket::Conn;

use crate::prelude::*;
use attnd_base::daemon::command_scope::{profile_asked, profile_named_by_home};
use attnd_base::sessions::session_resolve::{NotOneSession, several_named};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.socket_conn(
        Daemon::run_command,
        within_profile(|d: &Daemon, profile, m: &RunCommandMessage| {
            Box::pin(d.require_client_profile(profile, profile_asked(&m.profile_id)))
        }),
        Recovery::Served,
    );
}

fn unknown_session(cmd: &str, id: &str) -> HandlerError {
    let (role, id) = (caller_role(cmd), quote(id));
    let message = format!("the {role} {id} is not a session on this daemon");
    refuse(CODE_SESSION_NOT_FOUND, message).into()
}

#[methods]
impl Daemon {
    async fn run_command(
        self: Arc<Self>,
        from: SocketCaller,
        m: RunCommandMessage,
        mut conn: Conn,
    ) {
        let mut caller = match self.framed_caller(&from, &m).await {
            Ok(caller) => caller,
            Err(err) => {
                let _ = conn.send(&command::refused(as_refusal(&*err))).await;
                return;
            }
        };
        caller.directory = m.directory.unwrap_or_default().trim().into();
        caller.git_environment = m.git_environment.unwrap_or_default();
        caller.only_reads = m.only_reads.unwrap_or_default();
        let args = match &m.args {
            Some(args) => serde_json::to_string(args).unwrap_or_default(),
            None => String::new(),
        };
        let (ctx, connected) = from.ctx.with_cancel();
        let run = self.catalog.run(ctx, caller, &m.command, &args);
        tokio::pin!(run);
        let ran = tokio::select! {
            biased;
            ran = &mut run => ran,
            () = conn.hung_up() => {
                connected.cancel();
                run.await
            }
        };
        let (reply, after) = command::Reply::of(ran);
        let _held = after.is_some().then(|| self.clock.hold());
        if let Err(err) = conn.send(&reply).await {
            self.logf(&format!(
                "run_command {}: writing response: {err}",
                m.command
            ));
        }
        if let Some(after) = after {
            after.await;
        }
    }

    /// The session or profile that the command names, else the session whose terminal sent it.
    async fn framed_caller(
        &self,
        from: &SocketCaller,
        m: &RunCommandMessage,
    ) -> Result<Caller, HandlerError> {
        let requested = profile_asked(&m.profile_id);
        let named = m
            .session_id
            .as_ref()
            .map_or("", attn_protocol::SessionID::as_str)
            .trim();
        let own = match from.session.as_str() {
            "" => from.profile.clone(),
            asking => self
                .known_session_profile(asking)
                .await
                .ok_or_else(|| unknown_session(&m.command, asking))?,
        };
        let (session, profile) = if !named.is_empty() {
            self.framed_session(&m.command, named, &own).await?
        } else if !from.session.is_empty() {
            (from.session.clone(), own)
        } else {
            let profile = match requested.as_str().trim() {
                "" => String::new(),
                _ if self.enrollment_status().is_outpost() => {
                    profile_named_by_home(requested).as_str().trim().into()
                }
                _ => self.requested_profile(requested).await?.id.into_inner(),
            };
            if !own.is_empty() && !profile.is_empty() && profile != own {
                let (own, asked) = (quote(&own), quote(&profile));
                let message =
                    format!("caller belongs to profile {own}; --profile names profile {asked}");
                return Err(refuse(REFUSAL_INVALID_INPUT, message).into());
            }
            let profile = match profile.is_empty() {
                true => own,
                false => profile,
            };
            let terminal = m
                .caller_id
                .as_ref()
                .map_or("", attn_protocol::TerminalID::as_str)
                .trim()
                .into();
            return Ok(Caller {
                profile,
                terminal,
                ..Caller::default()
            });
        };
        if !requested.as_str().trim().is_empty() {
            self.require_own_profile(&profile, requested).await?;
        }
        Ok(Caller {
            session,
            profile,
            ..Caller::default()
        })
    }

    pub async fn known_session_profile(&self, id: &str) -> Option<String> {
        match self.store.session_profile_id(id).await {
            Ok(profile) => Some(profile.into_inner()),
            Err(_) => Some(
                self.store
                    .across_profiles("resolves a closed session's profile from the ledger")
                    .session_ledger_entry(id)
                    .await?
                    .profile_id
                    .into_inner(),
            ),
        }
    }

    async fn framed_session(
        &self,
        cmd: &str,
        named: &str,
        profile: &str,
    ) -> Result<(String, String), HandlerError> {
        let target = session_flag_names_target(cmd);
        let named_twice =
            |who: String| format!("{who} matches more than one session; give more of the full id");
        let found = match target {
            true => self.resolve_target_session(named, profile).await,
            false => self.resolve_session(named, profile).await,
        };
        match found {
            Err(NotOneSession::SeveralNamed(sessions)) => {
                let message = several_named(named, &sessions);
                Err(refuse(CODE_AMBIGUOUS_SESSION, message).into())
            }
            Ok(found) => Ok((found.id, found.profile)),
            Err(NotOneSession::Failed(err)) => Err(err.into()),
            Err(NotOneSession::Ambiguous) => {
                let who = match target {
                    true => format!("session {named}"),
                    false => format!("the {} {}", caller_role(cmd), quote(named)),
                };
                Err(refuse(CODE_AMBIGUOUS_SESSION, named_twice(who)).into())
            }
            Err(NotOneSession::NotFound) if target => {
                let message = format!("unknown session {named}");
                Err(refuse(CODE_SESSION_NOT_FOUND, message).into())
            }
            Err(NotOneSession::NotFound) => Err(unknown_session(cmd, named)),
        }
    }

    pub async fn sessions_for_caller(&self, caller: &Caller) -> Vec<Session> {
        match caller.profile.as_str() {
            "" => {
                self.store
                    .across_profiles("a person's shell has no profile and sees them all")
                    .sessions("")
                    .await
            }
            profile => self.store.for_profile(profile).sessions("").await,
        }
    }
}
