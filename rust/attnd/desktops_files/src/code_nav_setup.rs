//! The agent that sets up code navigation for a language that has no working server.

use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::delegationprefs;
use attn_foundation::who::Actor;
use attn_network::codenav::State;
use attn_protocol::{
    CodeNavSetupMessage, CodeNavSetupResultMessage, DelegateAssignment, DelegateAssignmentKind,
    DelegateCheckout, DelegateCheckoutKind, DelegateMessage, DelegationOperationState, ProfileRef,
    SessionID,
};
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::{Beside, From, Recovery, Rules, within_profile};
use attn_transcript::prompts::{expand_delegation_preferences, render_text};

use crate::prelude::*;
use attnd_base::delegation::delegation_operation::WaitEnded;
use attnd_macros::methods;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::{Daemon, STOPPING};
use attnd_state::desktops_files::code_nav_setup::{CodeNavSetups, SetupKey};

/// Ends with the start of the agent, however that ends.
struct Launching<'a> {
    setups: &'a CodeNavSetups,
    key: SetupKey,
}

#[methods]
impl CodeNavSetups {
    fn begin(&self, key: SetupKey) -> Option<Launching<'_>> {
        let new = self.0.lock().insert(key.clone());
        new.then_some(Launching { setups: self, key })
    }
}

impl Drop for Launching<'_> {
    fn drop(&mut self) {
        self.setups.0.lock().remove(&self.key);
    }
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::code_nav_setup,
        Beside,
        within_profile(|d: &Daemon, profile, msg: &CodeNavSetupMessage| {
            Box::pin(d.require_desktop_in_profile(profile, &msg.desktop_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, msg: &CodeNavSetupMessage, refusal| {
                let refused = CodeNavSetupResultMessage {
                    request_id: msg.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..CodeNavSetupResultMessage::default()
                };
                d.send_to_client(client, &refused);
            }),
            ..Rules::default()
        },
    );
}

#[methods]
impl Daemon {
    async fn code_nav_setup(self: Arc<Self>, from: From<Self>, msg: CodeNavSetupMessage) {
        let started = self.start_code_nav_setup(&from.profile, &msg).await;
        let answer = CodeNavSetupResultMessage {
            request_id: msg.request_id,
            success: started.is_ok(),
            error: started.as_ref().err().map(ToString::to_string),
            session_id: started.ok(),
            ..CodeNavSetupResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn start_code_nav_setup(
        self: &Arc<Self>,
        profile: &str,
        msg: &CodeNavSetupMessage,
    ) -> Result<SessionID, HandlerError> {
        let (language, repository) = (&msg.language, &msg.repository);
        if ![State::Missing, State::Failed]
            .iter()
            .any(|state| state.as_str() == msg.state)
        {
            let state = &msg.state;
            let refusal = "setup is for a language with no working server";
            return Err(format!("{refusal}; {language} is {state}").into());
        }
        if !filepath::is_abs(repository) {
            let named = quote(repository);
            return Err(format!("repository {named} is not an absolute path").into());
        }
        let desktop = self
            .store
            .for_profile(profile)
            .get_desktop(&msg.desktop_id)
            .await;
        let desktop = desktop.map_err(|err| format!("desktop {}: {err}", msg.desktop_id))?;
        let host = msg.host.as_deref().unwrap_or_default();
        let key = SetupKey {
            host: host.into(),
            repository: repository.clone(),
            language: language.clone(),
        };
        let launching = self
            .desktops_files
            .code_nav_setups
            .begin(key)
            .ok_or_else(|| format!("a setup of {language} in {repository} is already starting"))?;
        let session = self
            .launch_code_nav_setup(msg, host, desktop.profile_id.as_str())
            .await?;
        let machine = self.machine_for(host).id().to_owned();
        self.store
            .record_code_nav_setup(&machine, repository, language, &session)
            .await?;
        drop(launching);
        self.reviews_of_repository_changed(host, repository);
        Ok(session)
    }

    /// The session of the agent, once it runs. The start goes on when the app that asked leaves.
    async fn launch_code_nav_setup(
        self: &Arc<Self>,
        msg: &CodeNavSetupMessage,
        host: &str,
        profile: &str,
    ) -> Result<SessionID, HandlerError> {
        let failed = msg.state == State::Failed.as_str();
        let brief = render_text(
            "code-navigation",
            "setup",
            &[
                ("language", &msg.language),
                ("repository", &msg.repository),
                ("document", &msg.document),
                ("file", &msg.file),
                ("failed", &failed.to_string()),
                ("reason", msg.detail.as_deref().unwrap_or_default()),
            ],
        );
        let mut delegate = DelegateMessage {
            request_id: msg.request_id.clone().unwrap_or_default(),
            profile_id: Some(ProfileRef::new(profile)),
            assignment: DelegateAssignment {
                kind: DelegateAssignmentKind::New,
                brief: Some(brief),
                ..DelegateAssignment::default()
            },
            cwd: msg.repository.clone(),
            host: Some(host.to_owned()).filter(|host| !host.is_empty()),
            ..DelegateMessage::default()
        };
        let agent = msg.agent.as_deref().unwrap_or_default();
        let agent = agent.to_lowercase().trim().to_owned();
        if !agent.is_empty() {
            delegate.agent = Some(agent);
        } else if self.delegation_fallback_ready().await {
            delegate.fallback = Some(true);
        } else {
            let choices = self.harness_choices().await;
            let refusal = format!("setting up code navigation names its harness: {choices}");
            return Err(refusal.into());
        }
        let checkout = self.require_checkout(host, &msg.repository, None).await?;
        if checkout.branch.is_empty() {
            delegate.cwd = "~".into();
        } else {
            delegate.checkout = Some(DelegateCheckout {
                kind: DelegateCheckoutKind::Reuse,
                branch: checkout.branch,
                ..DelegateCheckout::default()
            });
            delegate.allow_worktree_reuse = Some(true);
        }
        let ctx = self.life.ctx().clone();
        let operation = self
            .start_delegation(&ctx, delegate, Some(Actor::USER))
            .await?;
        let gone = std::future::pending();
        let settled = self.await_delegation_settled(profile, &operation.operation_id, gone);
        let operation = settled.await.map_err(|ended| match ended {
            WaitEnded::Refused(err) => err,
            WaitEnded::Stopping => STOPPING.into(),
            WaitEnded::CallerGone => "the caller is gone".into(),
        })?;
        if operation.state == DelegationOperationState::Failed {
            let failure = operation.failure.map(|failure| failure.message);
            return Err(failure.unwrap_or(operation.progress).into());
        }
        Ok(operation.session_id)
    }

    async fn delegation_fallback_ready(&self) -> bool {
        self.store
            .delegation_preferences()
            .await
            .is_ok_and(|config| {
                let active = delegationprefs::active(&expand_delegation_preferences(&config));
                active.fallback.is_some()
            })
    }
}
