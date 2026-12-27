//! What a client asks of a profile or a desktop by a request of its own, and the one answer it gets.

use std::sync::Arc;

use attn_garden::profiles::{Code, Desktop, Profile};
use attn_protocol::{LeafMoved, ProfileActionResultMessage};
use attn_rt::bus::Event;
use attn_rt::receive::Refusal;
use attn_rt::{BoxFuture, pausepoint};
use attn_store::{Kind, StoreError};

use super::Daemon;
use super::facts::PROFILE_ARRANGEMENT_CHANGED;
use super::projections::protocol_profile;
use super::websocket::WsClient;
use crate::pausepoints;

pub type ProfileActionResult = Result<ProfileActionOutcome, StoreError>;

#[derive(Default)]
pub struct ProfileActionOutcome {
    pub profile: Option<Profile>,
    pub desktops: Vec<Desktop>,
    pub pane_id: String,
    pub closed_session_id: String,
    /// Whether the client gets the arrangement ahead of the answer.
    pub arranges: bool,
    /// Tells everybody else, once the client has its answer.
    pub publish: Option<BoxFuture<()>>,
    /// What is left to wait for. The client's next command does not wait for it, and its outcome is the answer.
    pub finish: Option<BoxFuture<ProfileActionResult>>,
}

#[derive(Clone)]
struct Asked {
    action: String,
    request_id: String,
    /// What the client showed when it asked.
    profile: String,
}

enum Ran {
    Answered(Option<BoxFuture<()>>),
    Unfinished(BoxFuture<ProfileActionResult>),
}

impl Daemon {
    pub async fn run_profile_action(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        action: &str,
        request_id: &str,
        run: impl Future<Output = ProfileActionResult>,
    ) {
        let asked = Asked {
            action: action.into(),
            request_id: request_id.into(),
            profile: client.selected_profile(),
        };
        if request_id.trim().is_empty() {
            let reason = format!("{action} needs a request_id");
            let refusal = StoreError::of(Kind::Profile(Code::Invalid), reason);
            return self.fail_profile_action(client, asked, &refusal);
        }
        let answering = asked.clone();
        let ran = self.holding_arrangements(client, async {
            match run.await {
                Ok(ProfileActionOutcome {
                    finish: Some(finish),
                    ..
                }) => Ran::Unfinished(finish),
                outcome => {
                    Ran::Answered(self.answer_profile_action(client, answering, outcome).await)
                }
            }
        });
        match ran.await {
            Ran::Answered(publish) => publish_after(publish).await,
            Ran::Unfinished(finish) => {
                let (d, client) = (self.clone(), client.clone());
                let finishing = async move {
                    let outcome = finish.await;
                    let answering = d.answer_profile_action(&client, asked, outcome);
                    let publish = d.holding_arrangements(&client, answering).await;
                    publish_after(publish).await;
                };
                if let Err(refused) = self.life.go_or_hand_back("finishProfileAction", finishing) {
                    refused.await;
                }
            }
        }
    }

    async fn answer_profile_action(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        asked: Asked,
        outcome: ProfileActionResult,
    ) -> Option<BoxFuture<()>> {
        pausepoint::at(pausepoints::PROFILE_ACTION_RAN).await;
        let encoded = outcome.and_then(|outcome| {
            let desktops = outcome.desktops.iter().cloned();
            let desktops = desktops.map(|desktop| self.protocol_desktop(desktop));
            let desktops = desktops.collect::<Result<Vec<_>, String>>()?;
            Ok((outcome, desktops))
        });
        let (outcome, desktops) = match encoded {
            Ok(encoded) => encoded,
            Err(err) => {
                self.fail_profile_action(client, asked, &err);
                return None;
            }
        };
        if outcome.arranges {
            self.send_arrangement(client, &asked.request_id).await;
        }
        if client.selected_profile() != asked.profile {
            self.send_profile_snapshots(client).await;
        }
        let answer = ProfileActionResultMessage {
            action: asked.action,
            request_id: asked.request_id,
            success: true,
            profile: outcome.profile.map(protocol_profile),
            desktops: Some(desktops).filter(|desktops| !desktops.is_empty()),
            pane_id: Some(outcome.pane_id).filter(|id| !id.is_empty()),
            closed_session_id: Some(outcome.closed_session_id).filter(|id| !id.is_empty()),
            ..ProfileActionResultMessage::default()
        };
        self.send_to_client(client, &answer);
        outcome.publish
    }

    fn fail_profile_action(&self, client: &Arc<WsClient>, asked: Asked, err: &StoreError) {
        let code = match err.kind() {
            Kind::Profile(code) => code,
            _ => {
                self.logf(&format!("{} failed: {err}", asked.action));
                Code::Internal
            }
        };
        self.send_profile_action_refusal(client, asked, code, &err.to_string());
    }

    fn send_profile_action_refusal(
        &self,
        client: &Arc<WsClient>,
        asked: Asked,
        code: Code,
        reason: &str,
    ) {
        let answer = ProfileActionResultMessage {
            action: asked.action,
            request_id: asked.request_id,
            error: Some(reason.into()),
            error_code: Some(code.as_str().into()),
            ..ProfileActionResultMessage::default()
        };
        self.send_to_client(client, &answer);
    }

    /// The answer to one that never ran.
    pub fn refuse_profile_action(
        &self,
        client: &Arc<WsClient>,
        action: &str,
        request_id: &str,
        refusal: &Refusal,
    ) {
        match refusal {
            Refusal::Recovering => self.send_command_error(client, action, refusal.reason()),
            Refusal::Denied(denied) => {
                let asked = Asked {
                    action: action.into(),
                    request_id: request_id.into(),
                    profile: client.selected_profile(),
                };
                self.send_profile_action_refusal(client, asked, Code::CrossProfile, &denied.reason);
            }
        }
    }

    pub async fn publish_arrangement_changed(&self, profile_id: &str) {
        self.publish_arrangement(profile_id, &[]).await;
    }

    pub async fn publish_arrangements_changed(&self, profiles: &[String]) {
        if profiles.is_empty() {
            return;
        }
        let facts = profiles
            .iter()
            .map(|profile| Event::new(PROFILE_ARRANGEMENT_CHANGED, profile));
        #[expect(
            clippy::disallowed_methods,
            reason = "the app is told of an arrangement after the answer to whoever changed it"
        )]
        self.publish_facts(facts.collect()).await;
        self.nudge_desktop_tile_content();
    }

    pub async fn publish_arrangement(&self, profile_id: &str, moved: &[LeafMoved]) {
        if moved.is_empty() {
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told of an arrangement after the answer to whoever changed it"
            )]
            self.publish_fact(PROFILE_ARRANGEMENT_CHANGED, profile_id)
                .await;
        } else {
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told of an arrangement after the answer to whoever changed it"
            )]
            self.publish_fact_with(PROFILE_ARRANGEMENT_CHANGED, profile_id, &moved)
                .await;
        }
        self.nudge_desktop_tile_content();
    }

    /// For the `publish` of an outcome that changed how the profile is arranged.
    pub fn publishing_arrangement(
        self: &Arc<Self>,
        profile_id: &str,
        moved: Vec<LeafMoved>,
    ) -> Option<BoxFuture<()>> {
        let (d, profile_id) = (self.clone(), profile_id.to_string());
        Some(Box::pin(async move {
            d.publish_arrangement(&profile_id, &moved).await;
        }))
    }

    pub fn desktop_changed(self: &Arc<Self>, desktop: Desktop) -> ProfileActionOutcome {
        ProfileActionOutcome {
            publish: self.publishing_arrangement(&desktop.profile_id, Vec::new()),
            desktops: vec![desktop],
            arranges: true,
            ..ProfileActionOutcome::default()
        }
    }
}

async fn publish_after(publish: Option<BoxFuture<()>>) {
    if let Some(publish) = publish {
        publish.await;
    }
}
