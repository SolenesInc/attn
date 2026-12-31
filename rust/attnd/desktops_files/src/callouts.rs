//! Callouts, with which an agent points at parts of the app.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{
    CODE_AMBIGUOUS_SESSION, CODE_APP_NOT_SHOWING_PROFILE, CODE_NO_SESSION, CODE_NOT_ON_SCREEN,
    CODE_STEP_NEEDS_TEXT, CODE_STEP_TOO_LONG, CODE_TOO_MANY_STEPS, CODE_UNKNOWN_ANCHOR,
    CODE_UNKNOWN_SESSION, Caller, CalloutAnchorsArgs, CalloutShowArgs, HandlerError, Refusal, Then,
    refuse, usage,
};
use attn_garden::profiles::{desktop_label, resolve_desktop_ref};
use attn_protocol::{
    CalloutAnchorInfo, CalloutAnchorsRequestMessage, CalloutAnchorsResult, CalloutResultMessage,
    CalloutShowRequestMessage, CalloutShowResult, CalloutShowStep, CalloutStep, Session,
};
use attn_rt::CancelCtx;
use attn_rt::golang::{duration_string, quote};
use attn_rt::receive::{From, Holds, Recovery, Rules, everyone};
use serde::Serialize;

use crate::ANSWERS_A_REQUEST;
use crate::prelude::*;
use attnd_base::agents::agent_peek::NoPeek;
use attnd_base::desktops_files::tile_subjects::session_display_name;
use attnd_base::sessions::session_resolve::{NotOneSession, several_named};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const MAX_STEPS: usize = 20;

const MAX_TEXT_CHARACTERS: usize = 160;

const REPLY_TIMEOUT: Duration = Duration::from_secs(10);

/// The parts of the app that a callout can point at, by name. One with a colon names a kind of them.
const ANCHORS: &[(&str, &str)] = &[
    ("sidebar", "The sidebar in its current shape"),
    ("home", "Home"),
    ("commands", "Search and run commands"),
    ("garden", "Work tracked in the garden"),
    ("asks", "Questions from agents, answered in one place"),
    ("desktops", "The desktop chips"),
    ("queue", "The waiting-turns card in queue flow"),
    ("crew", "The crew"),
    ("settings-button", "Open Settings"),
    (
        "agent:<who>",
        "An agent by its name, session id, short id or crew name; Enter on the last step goes there",
    ),
    (
        "desktop:<which>",
        "A desktop by slot digit, name or id; Enter on the last step goes there",
    ),
];

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::callout_result,
        Holds,
        everyone(ANSWERS_A_REQUEST),
        Recovery::Served,
        Rules::default(),
    );
    f.catalog_legacy("callout anchors", Daemon::run_callout_anchors);
    f.catalog_legacy("callout show", Daemon::run_callout_show);
}

fn anchor_names(anchors: &[attn_protocol::CalloutAnchor]) -> String {
    match anchors {
        [] => "none".into(),
        anchors => anchors
            .iter()
            .map(attn_protocol::CalloutAnchor::as_str)
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn unknown_anchor(reason: String) -> HandlerError {
    refuse(CODE_UNKNOWN_ANCHOR, reason).into()
}

fn not_showing() -> Refusal {
    refuse(
        CODE_APP_NOT_SHOWING_PROFILE,
        "the attn app is not showing your profile",
    )
}

#[methods]
impl Daemon {
    async fn callout_steps(
        &self,
        session: &Session,
        asked: Vec<CalloutShowStep>,
    ) -> Result<Vec<CalloutStep>, HandlerError> {
        if asked.is_empty() {
            return Err(usage("a callout needs at least one step").into());
        }
        let count = asked.len();
        if count > MAX_STEPS {
            let reason = format!("a callout has at most {MAX_STEPS} steps; this one has {count}");
            return Err(refuse(CODE_TOO_MANY_STEPS, reason).into());
        }
        let mut steps = Vec::with_capacity(count);
        for (at, asked) in (1..).zip(asked) {
            let length = asked.text.chars().count();
            if length > MAX_TEXT_CHARACTERS {
                let reason =
                    format!("step {at} is {length} characters; the limit is {MAX_TEXT_CHARACTERS}");
                return Err(refuse(CODE_STEP_TOO_LONG, reason).into());
            }
            if asked.text.trim().is_empty() {
                let reason = format!("step {at} needs its text");
                return Err(refuse(CODE_STEP_NEEDS_TEXT, reason).into());
            }
            let mut step = self.callout_step(session, asked.anchor.trim()).await?;
            step.text = asked.text;
            steps.push(step);
        }
        Ok(steps)
    }

    /// What the anchor leads to, without the text of its step.
    async fn callout_step(
        &self,
        session: &Session,
        anchor: &str,
    ) -> Result<CalloutStep, HandlerError> {
        let profile = &session.profile_id;
        if let Some(named) = anchor.strip_prefix("agent:") {
            let asker = Caller {
                profile: profile.to_string(),
                ..Caller::default()
            };
            let target = match self.agent_peek_target(&asker, named).await {
                Err(NoPeek::NotOne(NotOneSession::SeveralNamed(sessions))) => {
                    let several = several_named(named, &sessions);
                    return Err(refuse(CODE_AMBIGUOUS_SESSION, several).into());
                }
                found => found.ok().filter(|target| target.profile_id == *profile),
            };
            let target = target.ok_or_else(|| {
                unknown_anchor(format!("{anchor} is not an agent in your profile"))
            })?;
            return Ok(CalloutStep {
                anchor: attn_protocol::CalloutAnchor::Agent,
                label: Some(session_display_name(&target)),
                session_id: Some(target.id),
                ..CalloutStep::default()
            });
        }
        if let Some(named) = anchor.strip_prefix("desktop:") {
            let (profile, desktops) = self
                .store
                .for_profile(profile.as_str())
                .arrangement()
                .await?;
            let desktop = resolve_desktop_ref(&profile, &desktops, named).map_err(|_| {
                unknown_anchor(format!("{anchor} is not a desktop in your profile"))
            })?;
            return Ok(CalloutStep {
                anchor: attn_protocol::CalloutAnchor::Desktop,
                desktop_id: Some(desktop.id.clone()),
                label: Some(desktop_label(desktop, &desktops)),
                ..CalloutStep::default()
            });
        }
        if anchor.contains(':') || !ANCHORS.iter().any(|(name, _)| *name == anchor) {
            let names: Vec<&str> = ANCHORS.iter().map(|(name, _)| *name).collect();
            let (anchor, names) = (quote(anchor), names.join(", "));
            return Err(unknown_anchor(format!(
                "unknown anchor {anchor}; anchors: {names}"
            )));
        }
        Ok(CalloutStep {
            anchor: attn_protocol::CalloutAnchor::from_wire(anchor),
            ..CalloutStep::default()
        })
    }

    fn callout_app(&self, profile: &str) -> Option<Arc<WsClient>> {
        self.hub.newest_trusted_client_of(profile, |_| true)
    }

    async fn request_callout<M: Serialize>(
        &self,
        app: &Arc<WsClient>,
        profile: &str,
        message: impl FnOnce(String) -> M,
    ) -> Result<CalloutResultMessage, HandlerError> {
        let callouts = &self.desktops_files.callouts;
        let send = |id: &str| self.send_to_client(app, &message(id.into()));
        let unavailable = Err("the attn app is unavailable".into());
        let within = duration_string(REPLY_TIMEOUT);
        let timed_out = Err(format!("the attn app did not answer within {within}"));
        let asking = callouts.ask(app, REPLY_TIMEOUT, send, unavailable, timed_out);
        let reply = asking.await;
        if app.selected_profile() != profile {
            return Err("the attn app switched away from your profile".into());
        }
        Ok(reply?)
    }

    async fn callout_session(&self, caller: &Caller) -> Result<Session, HandlerError> {
        if caller.session.is_empty() {
            let reason = "no session; pass {session} <id>, or run inside an attn session";
            return Err(refuse(CODE_NO_SESSION, reason).into());
        }
        let profile = match caller.profile.is_empty() {
            false => caller.profile.clone(),
            true => {
                let profile = self.store.session_profile_id(&caller.session).await;
                profile.unwrap_or_default().into_inner()
            }
        };
        let store = self.store.for_profile(&profile);
        let session = store.session(&caller.session).await;
        session.ok_or_else(|| refuse(CODE_UNKNOWN_SESSION, "session not found").into())
    }

    async fn run_callout_show(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CalloutShowArgs,
    ) -> Result<Then, HandlerError> {
        let session = self.callout_session(&caller).await?;
        let steps = args.steps.as_ref().map_or("", |steps| steps.get());
        let steps: Option<Vec<CalloutShowStep>> =
            serde_json::from_str(steps).map_err(|err| usage(format!("{{steps}}: {err}")))?;
        let steps = self
            .callout_steps(&session, steps.unwrap_or_default())
            .await?;
        let profile = &session.profile_id;
        let app = self.callout_app(profile.as_str()).ok_or_else(not_showing)?;
        let count = steps.len();
        let asking = self.request_callout(&app, profile.as_str(), |request_id| {
            CalloutShowRequestMessage {
                request_id,
                profile_id: profile.clone(),
                from: session_display_name(&session),
                steps,
                ..CalloutShowRequestMessage::default()
            }
        });
        let reply = asking.await?;
        let missing = reply.missing.unwrap_or_default();
        if !missing.is_empty() {
            let (missing, shown) = (anchor_names(&missing), anchor_names(&reply.on_screen));
            let reason = format!("not on screen: {missing}; on screen now: {shown}");
            return Err(refuse(CODE_NOT_ON_SCREEN, reason).into());
        }
        Then::answer(&CalloutShowResult {
            steps: count as i64,
        })
    }

    async fn run_callout_anchors(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: CalloutAnchorsArgs,
    ) -> Result<Then, HandlerError> {
        let session = self.callout_session(&caller).await?;
        let profile = &session.profile_id;
        let app = self.callout_app(profile.as_str());
        let shown = match &app {
            None => None,
            Some(app) => {
                let asking = self.request_callout(app, profile.as_str(), |request_id| {
                    CalloutAnchorsRequestMessage {
                        request_id,
                        profile_id: profile.clone(),
                        ..CalloutAnchorsRequestMessage::default()
                    }
                });
                Some(asking.await?.on_screen)
            }
        };
        let anchors = ANCHORS.iter().map(|(name, description)| CalloutAnchorInfo {
            name: (*name).into(),
            description: (*description).into(),
            on_screen: shown
                .as_ref()
                .filter(|_| !name.contains(':'))
                .map(|shown| shown.iter().any(|shown| shown.as_str() == *name)),
        });
        Then::answer(&CalloutAnchorsResult {
            anchors: anchors.collect(),
            app_showing_profile: app.is_some(),
        })
    }

    async fn callout_result(self: Arc<Self>, from: From<Self>, msg: CalloutResultMessage) {
        let client = &from.client;
        if !client.is_trusted() {
            self.send_command_error(client, &msg.cmd, "trusted app required");
            return;
        }
        let id = msg.request_id.clone();
        self.desktops_files.callouts.answer(client, &id, Ok(msg));
    }
}
