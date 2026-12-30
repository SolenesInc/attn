//! The calls that cross a bridge, and the input of terminals, which keeps its order.

use std::sync::Arc;

use attn_links::bridge::{
    CallErrorCode, Conn, INPUT_CHANNEL, NewChannel, RejectReason, Unanswerable, answer,
    call_header, serve_input,
};
use attn_links::placement::placement;
use attn_protocol::Locator;
use attn_rt::receive::peek_cmd;
use attn_rt::{CancelCtx, CtxError};
use serde_json::Value;

use crate::prelude::*;
use attnd_base::conversations::chat_failure::carried_failure;
use attnd_base::daemon::route::{BRIDGE_CALL, call_error_code};
use attnd_base::machines::bridge_session;
use attnd_base::machines::outpost_terminal::Origin;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{End, Features};
use attnd_state::machines::bridge_session::BridgeSession;

pub fn register(f: &mut Features) {
    f.bridge_channel(End::Outpost, BRIDGE_CALL, |d, conn, incoming| async move {
        let session = d.machines.outpost.session(&d.life, &conn);
        d.serve_bridge_call(session, incoming);
    });
    f.bridge_channel(End::Home, BRIDGE_CALL, |d, conn, incoming| async move {
        let session = d.machines.outposts.session_of(&conn);
        d.serve_bridge_call(session, incoming);
    });
    f.bridge_channel(
        End::Outpost,
        INPUT_CHANNEL,
        |d, conn, incoming| async move {
            d.serve_bridge_input(&conn, incoming);
        },
    );
}

/// The terminal that a command is for, when it has to wait for those before it.
fn ordered_terminal(d: &Daemon, cmd: &str, message: &Value) -> Option<String> {
    match placement(cmd, message) {
        Some((Locator::Terminal, terminal)) if !d.features.commands.part_only_reads(cmd) => {
            Some(terminal)
        }
        _ => None,
    }
}

#[methods]
impl Daemon {
    fn serve_bridge_call(
        self: &Arc<Self>,
        session: Option<Arc<BridgeSession>>,
        incoming: NewChannel,
    ) {
        let refused = |why: String| (RejectReason::Prohibited, why);
        let header = call_header(&incoming);
        let asked = peek_cmd(&header).map_err(|err| refused(err.to_string()));
        let asked = asked.and_then(|cmd| match self.features.commands.part_missing(&cmd) {
            Some(why) => Err((RejectReason::UnknownChannelType, why.to_string())),
            None => match serde_json::from_slice::<Value>(&header) {
                Ok(message) => Ok((cmd, message)),
                Err(err) => Err(refused(err.to_string())),
            },
        });
        let (cmd, message) = match asked {
            Ok(asked) => asked,
            Err((reason, why)) => return incoming.reject(reason, why),
        };
        let Some(session) = session.filter(|session| session.active()) else {
            return bridge_session::reject(incoming, self.life.ended());
        };
        let Some(terminal) = ordered_terminal(self, &cmd, &message) else {
            let (d, serving) = (self.clone(), session.clone());
            return session.serve("bridgeTerminal", incoming, |_, incoming| async move {
                d.answer_bridge_call(&serving, cmd, incoming).await
            });
        };
        let key = (session.host().to_string(), terminal);
        let d = self.clone();
        self.run_in_bridge_order(
            &key,
            Box::pin(async move { d.answer_bridge_call(&session, cmd, incoming).await }),
        );
    }

    fn run_in_bridge_order(&self, key: &(String, String), command: attn_rt::BoxFuture<()>) {
        if let Some(runner) = self.machines.bridge_order.queue(key, command) {
            self.life.go("bridgeTerminalOrder", runner.run());
        }
    }

    async fn answer_bridge_call(
        self: &Arc<Self>,
        session: &Arc<BridgeSession>,
        cmd: String,
        incoming: NewChannel,
    ) {
        answer(session.ctx(), incoming, |ctx, frame| async move {
            self.run_bridge_call(session, &ctx, &cmd, &frame).await
        })
        .await
    }

    async fn run_bridge_call(
        self: &Arc<Self>,
        session: &Arc<BridgeSession>,
        ctx: &CancelCtx,
        cmd: &str,
        frame: &[u8],
    ) -> Result<Value, Unanswerable> {
        let other = |reason: String| Unanswerable {
            reason,
            error_code: Some(CallErrorCode::Other),
            failure: None,
        };
        let said = |err: attn_rt::receive::PartError| Unanswerable {
            reason: err.to_string(),
            error_code: Some(call_error_code(&err)),
            failure: carried_failure(&err),
        };
        let host = session.host();
        if host.is_empty() {
            self.recovered().await.map_err(other)?;
            let parts = &self.features.commands;
            return parts
                .receive_part(self, ctx.clone(), frame)
                .await
                .map_err(said);
        }
        if !session.active() {
            return Err(other(CtxError::Canceled.to_string()));
        }
        let origin = Origin {
            name: self.known_machine(host).await.map_err(said)?.name,
            host: host.into(),
            caller: String::new(),
            caller_profile: String::new(),
            session: session.clone(),
        };
        let message: Value = serde_json::from_slice(frame).map_err(|err| other(err.to_string()))?;
        let ctx = ctx.with_value(Arc::new(origin));
        self.call_frame(&ctx, cmd, &message).await.map_err(said)
    }

    fn serve_bridge_input(self: &Arc<Self>, conn: &Conn, incoming: NewChannel) {
        let d = self.clone();
        self.serve_outpost_channel(conn, incoming, "bridgeInput", |ctx, incoming| async move {
            serve_input(incoming, move |input, answer| {
                match d.bridge_input(&ctx, input.text().as_bytes().to_vec()) {
                    Err(why) => answer.answer(Err(why)),
                    Ok((terminal, run)) => {
                        let command = Box::pin(async move { answer.answer(run.await) });
                        d.run_in_bridge_order(&(String::new(), terminal), command);
                    }
                }
                Box::pin(std::future::ready(()))
            })
            .await
        });
    }

    /// The terminal that an input is for, and what types it there.
    fn bridge_input(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        frame: Vec<u8>,
    ) -> Result<(String, attn_rt::BoxFuture<Result<(), Unanswerable>>), Unanswerable> {
        let other = |reason: String| Unanswerable {
            reason,
            error_code: Some(CallErrorCode::Other),
            failure: None,
        };
        let cmd = peek_cmd(&frame).map_err(|err| other(err.to_string()))?;
        if let Some(why) = self.features.commands.part_missing(&cmd) {
            return Err(other(why.to_string()));
        }
        let message: Value =
            serde_json::from_slice(&frame).map_err(|err| other(err.to_string()))?;
        let (_, terminal) = placement(&cmd, &message).unwrap_or((Locator::Here, String::new()));
        let (d, ctx) = (self.clone(), ctx.clone());
        let run = async move {
            d.recovered().await.map_err(other)?;
            let ran = d.features.commands.receive_part(&d, ctx, &frame).await;
            ran.map(|_| ()).map_err(|err| Unanswerable {
                reason: err.to_string(),
                error_code: Some(call_error_code(&err)),
                failure: carried_failure(&err),
            })
        };
        Ok((terminal, Box::pin(run)))
    }
}
