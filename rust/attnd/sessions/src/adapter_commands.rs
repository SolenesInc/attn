//! Serves the commands and the snapshot that the Codex adapter registered as it was built.

use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_harness::RawJson;
use attn_protocol::{
    CodexMachineMessage, CodexMachinesMessage, CodexStatusMessage, Command, InitialStateMessage,
    InstallCodexUpdateMessage, InstallCodexUpdateResultMessage, ProfileID, ProfileRef, Response,
    RestartSharedCodexMessage, RestartSharedCodexResultMessage,
};
use attn_rt::receive::{
    Beside, Denied, From, Recovery, Refusal, Rules, SocketCaller, everyone, within_profile,
};
use attn_rt::{CancelCtx, golang};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::prelude::*;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::sessions::adapter_commands::SHARED_CODEX_SNAPSHOT;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const SHARED_CODEX_FACT: &str = "shared_codex.changed";

const INSTRUCTIONS: &str = "session instructions";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::run_adapter_command::<RestartSharedCodexMessage>,
        Beside,
        within_profile(|d: &Daemon, profile, m: &RestartSharedCodexMessage| {
            Box::pin(d.require_client_profile_id(profile, &m.profile_id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_codex_restart),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::run_adapter_command::<InstallCodexUpdateMessage>,
        Beside,
        within_profile(|d: &Daemon, profile, m: &InstallCodexUpdateMessage| {
            Box::pin(d.require_desktop_in_profile(profile, &m.desktop_id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_codex_update),
            ..Rules::default()
        },
    );
    f.commands.socket(
        |d: Arc<Daemon>, from, mut m: CodexStatusMessage| async move {
            in_caller_profile(&mut m.profile, &from);
            d.answer_for_adapter(d.life.ctx().clone(), &m).await
        },
        within_profile(|d: &Daemon, profile, m: &CodexStatusMessage| {
            Box::pin(d.require_codex_caller(profile, &m.profile, &m.caller_session_id))
        })
        .caller_in(|m| {
            m.caller_session_id
                .as_ref()
                .map(attn_protocol::SessionID::as_str)
        }),
        Recovery::Served,
    );
    f.commands.socket(
        |d: Arc<Daemon>, from: SocketCaller, mut m: CodexMachinesMessage| async move {
            in_caller_profile(&mut m.profile, &from);
            d.answer_for_adapter(from.ctx, &m).await
        },
        within_profile(|d: &Daemon, profile, m: &CodexMachinesMessage| {
            Box::pin(d.require_codex_caller(profile, &m.profile, &m.caller_session_id))
        })
        .caller_in(|m| {
            m.caller_session_id
                .as_ref()
                .map(attn_protocol::SessionID::as_str)
        }),
        Recovery::Served,
    );
    f.commands.socket(
        |d: Arc<Daemon>, from: SocketCaller, mut m: RestartSharedCodexMessage| async move {
            if m.profile_id.as_str().trim().is_empty() {
                m.profile_id = ProfileID::new(from.profile);
            }
            d.answer_for_adapter(d.life.ctx().clone(), &m).await
        },
        within_profile(|d: &Daemon, profile, m: &RestartSharedCodexMessage| {
            Box::pin(d.require_client_profile_id(profile, &m.profile_id))
        }),
        Recovery::Served,
    );
    f.commands.socket(
        |_: Arc<Daemon>, _, _: CodexMachineMessage| async {
            Response {
                ok: false,
                error: Some("codex_machine is an internal bridge command".into()),
                ..Response::default()
            }
        },
        everyone("only another daemon calls it, over the bridge"),
        Recovery::Served,
    );
    f.commands.machine(
        false,
        |d: Arc<Daemon>, ctx, m: CodexMachineMessage| async move {
            Ok(d.answer_for_adapter(ctx, &m).await)
        },
    );
    f.catalog_legacy(INSTRUCTIONS, |d, ctx, caller, args: Value| async move {
        let run = {
            let registered = d.sessions.registered().catalog.lock();
            registered.get(INSTRUCTIONS).cloned()
        };
        let run = run.ok_or_else(|| HandlerError::from(not_registered(INSTRUCTIONS)))?;
        run(ctx, caller, &args.to_string()).await
    });

    f.snapshot(SHARED_CODEX_SNAPSHOT, |d, profile| async move {
        d.shared_codex_now(profile).await
    });
    f.first_screen(|d, profile| async move { Ok(d.shared_codex_at_first(profile).await) });
    f.projections.on([SHARED_CODEX_FACT], |d, _| async move {
        d.project_snapshot(SHARED_CODEX_SNAPSHOT).await
    });
}

fn not_registered(name: &str) -> String {
    format!("no harness serves {name}")
}

fn in_caller_profile(named: &mut Option<ProfileRef>, from: &SocketCaller) {
    let names = !profile_asked(named).as_str().trim().is_empty();
    if !names && !from.profile.is_empty() {
        *named = Some(ProfileRef::new(&from.profile));
    }
}

fn raw(message: &impl Serialize) -> RawJson {
    RawJson::new(golang::json(message).unwrap_or_default())
}

#[methods]
impl Daemon {
    async fn require_codex_caller(
        &self,
        profile: &str,
        named: &Option<ProfileRef>,
        session: &Option<attn_protocol::SessionID>,
    ) -> Result<(), Denied> {
        self.require_client_profile(profile, profile_asked(named))
            .await?;
        self.require_session_in_profile(
            profile,
            session
                .as_ref()
                .map_or("", attn_protocol::SessionID::as_str),
        )
        .await
    }

    async fn run_adapter_command<M: Command + Serialize>(
        self: Arc<Self>,
        from: From<Self>,
        message: M,
    ) {
        let run = self
            .sessions
            .registered()
            .client
            .lock()
            .get(M::CMD)
            .cloned();
        let Some(run) = run else {
            return self.send_command_error(&from.client, M::CMD, &not_registered(M::CMD));
        };
        let profile = from.client.selected_profile();
        if let Some(reply) = run(profile, raw(&message)).await {
            self.send_to_client(&from.client, &reply);
        }
    }

    async fn answer_for_adapter<M: Command + Serialize>(
        &self,
        ctx: CancelCtx,
        message: &M,
    ) -> Response {
        let answer = self
            .sessions
            .registered()
            .socket
            .lock()
            .get(M::CMD)
            .cloned();
        match answer {
            Some(answer) => answer(ctx, raw(message)).await,
            None => Response {
                error: Some(not_registered(M::CMD)),
                ..Response::default()
            },
        }
    }

    fn refuse_codex_restart(
        &self,
        client: &Arc<WsClient>,
        m: &RestartSharedCodexMessage,
        refusal: &Refusal,
    ) {
        match refusal {
            Refusal::Recovering => {
                self.send_command_error(client, RestartSharedCodexMessage::CMD, refusal.reason());
            }
            Refusal::Denied(denied) => {
                let refused = RestartSharedCodexResultMessage {
                    request_id: m.request_id.clone(),
                    profile_id: m.profile_id.clone(),
                    error: Some(denied.reason.clone()),
                    ..RestartSharedCodexResultMessage::default()
                };
                self.send_to_client(client, &refused);
            }
        }
    }

    fn refuse_codex_update(
        &self,
        client: &Arc<WsClient>,
        m: &InstallCodexUpdateMessage,
        refusal: &Refusal,
    ) {
        match refusal {
            Refusal::Recovering => {
                self.send_command_error(client, InstallCodexUpdateMessage::CMD, refusal.reason());
            }
            Refusal::Denied(denied) => {
                let refused = InstallCodexUpdateResultMessage {
                    request_id: m.request_id.clone(),
                    profile_id: ProfileID::new(client.selected_profile()),
                    error: Some(denied.reason.clone()),
                    ..InstallCodexUpdateResultMessage::default()
                };
                self.send_to_client(client, &refused);
            }
        }
    }

    async fn shared_codex_now(&self, profile: String) -> Result<Map<String, Value>, String> {
        let snapshots = self.sessions.registered().snapshots.lock().clone();
        let mut fields = Map::new();
        for snapshot in snapshots {
            let now = (snapshot.changed)(profile.clone()).await;
            let now: Map<String, Value> =
                serde_json::from_str(now.text()).map_err(|err| err.to_string())?;
            fields.extend(now);
        }
        Ok(fields)
    }

    async fn shared_codex_at_first(&self, profile: String) -> Map<String, Value> {
        let snapshots = self.sessions.registered().snapshots.lock().clone();
        let mut first = InitialStateMessage::default();
        for snapshot in snapshots {
            first = (snapshot.initial)(profile.clone(), first).await;
        }
        let shown = first.shared_codex;
        shown
            .map(|shown| ("shared_codex".to_string(), json!(shown)))
            .into_iter()
            .collect()
    }
}
