//! Whose turn a session waits for, and whether it comes first.

use std::sync::Arc;

use attn_foundation::command::{
    CODE_NOT_ATTNS_TURN, CODE_THE_USER_WROTE, Caller, HandlerError, Then, TurnHideArgs,
    TurnOpenArgs, TurnSettleArgs, refuse,
};
use attn_foundation::setting::QUEUE_V2_ENABLED;
use attn_harness::cause;
use attn_harness::chatlog::{NotRunning, NoticeEvent, PersonWrote};
use attn_protocol::{
    AgentTurnResult, CancelCountdownMessage, SetSessionPriorityMessage, SettleTurnMessage,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{
    From, Holds, Recovery, Refusal, Rules, SocketCaller, in_order_beside, within_profile,
};
use serde_json::{Value, json};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

/// The answer to a socket command that only succeeds or fails.
pub(super) fn outcome(done: Result<(), HandlerError>) -> Value {
    match done {
        Ok(()) => json!({"ok": true}),
        Err(err) => json!({"ok": false, "error": err.to_string()}),
    }
}

/// Serves a command that a client sends about the turn of one session.
macro_rules! serve_turn {
    ($f:ident, $message:ident, $handler:ident, $check:ident) => {
        $f.commands.app(
            |d: Arc<Daemon>, from: From<Daemon>, m: $message| async move {
                let (client, session) = (
                    from.client.clone(),
                    m.session_id.as_str().trim().to_string(),
                );
                let work = d.clone().$handler(from, m);
                d.beside_in_order_when_remote(&client, &session, work).await;
            },
            Holds,
            within_profile(|d: &Daemon, profile, m: &$message| Box::pin($check(d, profile, m))),
            Recovery::Served,
            Rules {
                refuses: Some(
                    |d: &Daemon, client: &Arc<WsClient>, m: &$message, why: &Refusal| {
                        let request = m.request_id.as_deref();
                        d.refuse_session_command(client, &m.cmd, request, why.reason());
                    },
                ),
                ..Rules::default()
            },
        );
    };
}

macro_rules! check_of_session {
    ($name:ident, $message:ident) => {
        async fn $name(
            d: &Daemon,
            profile: &str,
            m: &$message,
        ) -> Result<(), attn_rt::receive::Denied> {
            d.require_session_in_profile(profile, m.session_id.as_str())
                .await
        }
    };
}

check_of_session!(settle_in_profile, SettleTurnMessage);

check_of_session!(countdown_in_profile, CancelCountdownMessage);

pub fn register(f: &mut Features) {
    serve_turn!(f, SettleTurnMessage, settle_turn, settle_in_profile);
    serve_turn!(
        f,
        CancelCountdownMessage,
        cancel_countdown,
        countdown_in_profile
    );
    f.commands.app(
        Daemon::set_session_priority_app,
        Holds,
        within_profile(|d: &Daemon, profile, m: &SetSessionPriorityMessage| {
            Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(
                |d: &Daemon,
                 client: &Arc<WsClient>,
                 m: &SetSessionPriorityMessage,
                 why: &Refusal| {
                    let request = m.request_id.as_deref();
                    d.refuse_session_command(client, &m.cmd, request, why.reason());
                },
            ),
            ..Rules::default()
        },
    );
    f.commands.socket(
        Daemon::set_session_priority_socket,
        within_profile(|d: &Daemon, profile, m: &SetSessionPriorityMessage| {
            Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
        }),
        Recovery::Served,
    );
    f.catalog_legacy(
        "turn open",
        |d: Arc<Daemon>, _, c: Caller, _: TurnOpenArgs| d.run_agent_turn(c, "open"),
    );
    f.catalog_legacy(
        "turn settle",
        |d: Arc<Daemon>, _, c: Caller, _: TurnSettleArgs| d.run_agent_turn(c, "settle"),
    );
    f.catalog_legacy("turn hide", Daemon::run_turn_hide);
}

#[methods]
impl Daemon {
    /// Gives the turn back to the agent after the user answered it, unless it stays.
    pub async fn hand_back_turn(self: &Arc<Self>, session: &str) {
        if session.is_empty() || self.turn_stays(session).await {
            return;
        }
        let handed = self.monitor_command(session, "hand_back", None, "").await;
        if let Err(err) = handed {
            self.logf(&format!("hand back turn: {err}"));
        }
    }

    /// Whether the turn of `session` stays when something reaches it: it still asks something, or Queue v2 leaves settling to the user.
    pub async fn turn_stays(&self, session: &str) -> bool {
        self.on(&QUEUE_V2_ENABLED) || self.has_unanswered_asks(session).await
    }

    /// Lets the client go on while an outpost answers for one of its sessions.
    pub(super) async fn beside_in_order_when_remote(
        &self,
        client: &Arc<WsClient>,
        session: &str,
        work: impl Future<Output = ()> + Send + 'static,
    ) {
        if self.session_host(session).await.is_empty() {
            return work.await;
        }
        in_order_beside(&self.life, client, &self.session_order(session), work).await;
    }

    pub(super) fn refuse_session_command(
        &self,
        client: &Arc<WsClient>,
        cmd: &str,
        request_id: Option<&str>,
        why: &str,
    ) {
        if !self.answer_command(client, request_id, Err(why)) {
            self.send_command_error(client, cmd, why);
        }
    }

    /// Answers a command about a turn. One that names no request is told of a refusal only for a session of an outpost.
    pub(super) async fn answer_turn_command(
        &self,
        client: &Arc<WsClient>,
        (cmd, change): (&str, &str),
        session: &str,
        request_id: Option<&str>,
        done: Result<(), HandlerError>,
    ) {
        let done = done.map_err(|err| err.to_string());
        if let Err(why) = &done {
            self.logf(&format!("{change} rejected: {why}"));
        }
        let answered = self.answer_command(
            client,
            request_id,
            done.as_ref().copied().map_err(String::as_str),
        );
        if let Err(why) = &done
            && !answered
            && !self.session_host(session.trim()).await.is_empty()
        {
            self.send_command_error(client, cmd, why);
        }
    }

    async fn settle_turn(self: Arc<Self>, from: From<Self>, m: SettleTurnMessage) {
        let settled = self.settle_turn_of(m.session_id.as_str().trim()).await;
        let request = m.request_id.as_deref();
        self.answer_turn_command(
            &from.client,
            (&m.cmd, "settle"),
            m.session_id.as_str(),
            request,
            settled,
        )
        .await;
    }

    pub async fn settle_turn_of(self: &Arc<Self>, session: &str) -> Result<(), HandlerError> {
        let (closes, closed) = self.settle_closes_finished(session).await;
        if closes {
            return closed;
        }
        self.close_turn(session, "settle").await
    }

    pub(super) async fn close_turn(
        self: &Arc<Self>,
        session: &str,
        kind: &str,
    ) -> Result<(), HandlerError> {
        if !session.is_empty() {
            self.monitor_command(session, kind, None, "").await?;
        }
        Ok(())
    }

    async fn cancel_countdown(self: Arc<Self>, from: From<Self>, m: CancelCountdownMessage) {
        let session = m.session_id.as_str().trim();
        let cancelled = match session.is_empty() {
            true => Ok(()),
            false => {
                let answered = self.answer_auto_settle_by_user(session).await;
                answered.map(drop)
            }
        };
        let request = m.request_id.as_deref();
        self.answer_turn_command(
            &from.client,
            (&m.cmd, "cancel countdown"),
            session,
            request,
            cancelled,
        )
        .await;
    }

    async fn set_session_priority_app(
        self: Arc<Self>,
        from: From<Self>,
        m: SetSessionPriorityMessage,
    ) {
        let request = m.request_id.as_deref();
        match self
            .set_session_priority(m.session_id.as_str(), m.priority)
            .await
        {
            Ok(()) => drop(self.answer_command(&from.client, request, Ok(()))),
            Err(err) => {
                self.refuse_session_command(&from.client, &m.cmd, request, &err.to_string());
            }
        }
    }

    async fn set_session_priority_socket(
        self: Arc<Self>,
        _: SocketCaller,
        m: SetSessionPriorityMessage,
    ) -> Value {
        outcome(
            self.set_session_priority(m.session_id.as_str(), m.priority)
                .await,
        )
    }

    pub async fn set_session_priority(
        &self,
        session: &str,
        priority: bool,
    ) -> Result<(), HandlerError> {
        let id = session.trim();
        let owner = self.store.session_profile_id(id).await;
        let set = match owner {
            Ok(owner) => {
                let store = self.store.for_profile(owner.as_str());
                store.set_session_priority(id, priority).await
            }
            Err(_) => false,
        };
        if !set {
            return Err(
                format!("cannot set priority for session {id}: no open session updated").into(),
            );
        }
        self.broadcast_session_state_changed(id).await;
        Ok(())
    }

    async fn run_agent_turn(
        self: Arc<Self>,
        caller: Caller,
        action: &str,
    ) -> Result<Then, HandlerError> {
        let outcome = self
            .agent_turn(
                &caller.session,
                attn_protocol::AgentTurnAction::from_wire(action),
            )
            .await?;
        Then::answer(&AgentTurnResult { outcome })
    }

    async fn run_turn_hide(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        _: TurnHideArgs,
    ) -> Result<Then, HandlerError> {
        let hidden = match self.bot_of_session(&caller.session).await {
            Some(_) => {
                let event = NoticeEvent::HIDDEN;
                self.note_on_run(&ctx, &caller.session, event, "").await
            }
            None => Err(NotRunning.into()),
        };
        let Err(err) = hidden else {
            return Then::answer(&AgentTurnResult {
                outcome: attn_protocol::AgentTurnOutcome::Hidden,
            });
        };
        if cause::<PersonWrote>(&*err).is_some() {
            let why = "The user wrote in this turn. Answer them.";
            return Err(refuse(CODE_THE_USER_WROTE, why).into());
        }
        if cause::<NotRunning>(&*err).is_some() {
            let why = "{attn turn hide} works only in a bot chat, in a turn that a note from attn started. A routine's run stays silent by ending without {attn routine report}.";
            return Err(refuse(CODE_NOT_ATTNS_TURN, why).into());
        }
        Err(err)
    }
}
pub(crate) use serve_turn;
