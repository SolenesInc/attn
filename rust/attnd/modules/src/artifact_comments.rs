//! The user's comments on an artifact, and which agent receives them.

use std::fmt::Write;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::setting::ARTIFACTS_ENABLED;
use attn_foundation::who::Address;
use attn_garden::inbox::{ARTIFACT_COMMENTS, Item};
use attn_links::homegateway::{
    HomeGatewayArtifactCommentCommand, HomeGatewayArtifactCommentResult,
};
use attn_protocol::go_values::STATE_PENDING_APPROVAL;
use attn_protocol::{
    ArtifactBox, ArtifactComment, ArtifactCommentMessage, ArtifactCommentResultMessage,
    ArtifactWindow, ProfileErrorCode,
};
use attn_rt::receive::{Beside, Denied, From, Recovery, Rules, within_profile};
use attn_store::{Artifact, Kind};

use crate::prelude::*;
use attnd_base::modules::artifact_comments::ReceiverSaid;
use attnd_base::phones::home_gateway_commands::artifact_comment_unread;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

/// Go's own number, from F10 on s-177022: how much of an element's visible text, and of its path, the agent reads.
const QUOTE_RUNES: usize = 120;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::handle_artifact_comment,
        Beside,
        within_profile(|d: &Daemon, profile, m: &ArtifactCommentMessage| {
            Box::pin(d.require_artifact_in_profile(profile, &m.artifact_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &ArtifactCommentMessage, refusal| {
                let refused = ArtifactCommentResultMessage {
                    request_id: m.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..ArtifactCommentResultMessage::default()
                };
                d.send_to_client(client, &refused);
            }),
            ..Rules::default()
        },
    );
    f.gateway(
        "artifact_comment",
        artifact_comment_unread,
        |d, conn, asked| async move { d.home_gateway_artifact_comment(&conn, asked).await },
    );
}

fn quoted(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let text = words.join(" ");
    match text.char_indices().nth(QUOTE_RUNES) {
        None => text,
        Some((end, _)) => format!("{}…", &text[..end]),
    }
}

/// The message that a batch of comments becomes, as F10 on s-177022 gives it: the version once when every comment is on
/// the same one, else on each comment.
fn comments_text(name: &str, window: &ArtifactWindow, comments: &[ArtifactComment]) -> String {
    let first = comments.first().map_or(0, |comment| comment.version);
    let one = comments.iter().all(|comment| comment.version == first);
    let version = match one {
        true => format!(" (version {first})"),
        false => String::new(),
    };
    let mut out = format!(
        "The user commented on artifact {name}{version}, seen in a {}×{} window:\n",
        window.width, window.height
    );
    for (i, comment) in comments.iter().enumerate() {
        let mut spot = match quoted(&comment.text).as_str() {
            "" => "an element with no text".to_owned(),
            text => format!("“{text}”"),
        };
        if !one {
            let _ = write!(spot, " in version {}", comment.version);
        }
        let b = &comment.r#box;
        let place = format!("{}×{} at {},{}", b.width, b.height, b.x, b.y);
        let place = match quoted(&comment.path).as_str() {
            "" => place,
            path => format!("{path}, {place}"),
        };
        let words = comment.words.trim();
        let words = match words.contains('\n') {
            true => format!("\n   > {}", words.replace('\n', "\n   > ")),
            false => format!(" {words}"),
        };
        let _ = write!(out, "\n{}. On {spot} ({place}):{words}", i + 1);
    }
    out
}

#[methods]
impl Daemon {
    async fn require_artifact_in_profile(&self, selected: &str, id: &str) -> Result<(), Denied> {
        let id = id.trim();
        if id.is_empty() {
            return Ok(());
        }
        match self
            .store
            .across_profiles("enforces artifact profile ownership and returns not found")
            .artifact(id)
            .await
        {
            Ok(artifact) if !artifact.profile_id.is_empty() && artifact.profile_id != selected => {
                Err(Denied {
                    reason: format!("no artifact {id}"),
                    refusal: None,
                })
            }
            _ => Ok(()),
        }
    }

    async fn home_gateway_artifact_comment(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayArtifactCommentCommand,
    ) -> Result<(), String> {
        let comments = asked.comments.into_iter().map(|comment| ArtifactComment {
            version: comment.version,
            text: comment.text,
            path: comment.path,
            r#box: ArtifactBox {
                x: comment.r#box.x,
                y: comment.r#box.y,
                width: comment.r#box.width,
                height: comment.r#box.height,
            },
            words: comment.words,
        });
        let message = ArtifactCommentMessage {
            artifact_id: asked.artifact_id.clone(),
            window: ArtifactWindow {
                width: asked.window.width,
                height: asked.window.height,
            },
            comments: comments.collect(),
            ..ArtifactCommentMessage::default()
        };
        let commented = self.comment_on_artifact(&conn.phone.profile_id, &message);
        conn.send(&HomeGatewayArtifactCommentResult {
            request_id: asked.request_id,
            artifact_id: asked.artifact_id,
            error: commented.await.err().map(|err| err.to_string()),
            ..HomeGatewayArtifactCommentResult::new()
        })
        .await
    }

    pub async fn artifact_receiver(&self, a: &Artifact) -> Option<Address> {
        if a.withdrawn_at.is_some() {
            return None;
        }
        if !a.owner.seed_id.is_empty()
            && let Ok((seed, _)) = self.read_seed(&a.owner.seed_id).await
            && seed.tender.is_some()
        {
            return Some(Address::tender_of(seed.id));
        }
        let publisher = &a.latest()?.published_by;
        match publisher.is_empty() {
            true => None,
            false => self.work_mail_of(publisher).await,
        }
    }

    async fn handle_artifact_comment(
        self: Arc<Self>,
        from: From<Daemon>,
        msg: ArtifactCommentMessage,
    ) {
        let commented = self.comment_on_artifact(&from.profile, &msg).await;
        let result = ArtifactCommentResultMessage {
            request_id: msg.request_id,
            success: commented.is_ok(),
            error: commented.err().map(|err| err.to_string()),
            ..ArtifactCommentResultMessage::default()
        };
        self.send_to_client(&from.client, &result);
    }

    pub(super) async fn comment_on_artifact(
        self: &Arc<Self>,
        profile: &str,
        msg: &ArtifactCommentMessage,
    ) -> Result<(), HandlerError> {
        if !self.on(&ARTIFACTS_ENABLED) {
            return Err(ARTIFACTS_ENABLED.refusal().into());
        }
        let id = msg.artifact_id.trim();
        let artifact = match self.store.for_profile(profile).artifact(id).await {
            Err(err)
                if err.is(Kind::ArtifactNotFound)
                    || err.is(Kind::Profile(ProfileErrorCode::CrossProfile)) =>
            {
                None
            }
            found => Some(found?),
        };
        let Some(artifact) = artifact.filter(|artifact| artifact.profile_id == profile) else {
            return Err(format!("no artifact {id}").into());
        };
        let name = &artifact.name;
        if artifact.withdrawn_at.is_some() {
            return Err(
                format!("artifact {name} was withdrawn, so your comments were not sent").into(),
            );
        }
        if msg.comments.is_empty() {
            return Err("there are no comments to send".into());
        }
        for comment in &msg.comments {
            if artifact.version(comment.version).is_none() {
                let count = artifact.versions.len();
                return Err(format!("artifact {name} has versions 1 to {count}").into());
            }
            if comment.words.trim().is_empty() {
                return Err("a comment has no words".into());
            }
        }
        let Some(to) = self.artifact_receiver(&artifact).await else {
            let why = self.artifact_without_receiver(&artifact).await;
            return Err(
                format!("{why}, so no agent receives your comments on artifact {name}").into(),
            );
        };
        let sent = self.send_to_inbox(Item {
            to: to.clone(),
            kind: ARTIFACT_COMMENTS.into(),
            source: artifact.id.clone(),
            text: comments_text(name, &msg.window, &msg.comments),
            id: String::new(),
            hint: String::new(),
            key: String::new(),
            notice: None,
        });
        sent.await?;
        if let Some(holder) = self.inbox_holder(&to).await
            && holder.state != STATE_PENDING_APPROVAL
        {
            self.hand_back_turn(&holder.id).await;
        }
        Ok(())
    }

    pub(super) async fn artifact_receiver_said(&self, a: &Artifact) -> ReceiverSaid {
        let Some(to) = self.artifact_receiver(a).await else {
            return ReceiverSaid::None(self.artifact_without_receiver(a).await);
        };
        if let Some(name) = self.addressee_name(&to).await {
            return ReceiverSaid::To(name);
        }
        let title = self
            .title_of_seed(to.as_tender_of().unwrap_or_default())
            .await;
        ReceiverSaid::To(format!("the tender of “{title}”"))
    }

    async fn artifact_without_receiver(&self, a: &Artifact) -> String {
        if a.withdrawn_at.is_some() {
            return "it was withdrawn".into();
        }
        if a.owner.seed_id.is_empty() {
            return "the session that published it has ended".into();
        }
        let title = self.title_of_seed(&a.owner.seed_id).await;
        format!("nobody tends “{title}” and the session that published it has ended")
    }

    async fn title_of_seed(&self, id: &str) -> String {
        match self.read_seed(id).await {
            Ok((seed, _)) => seed.title,
            Err(_) => id.into(),
        }
    }
}
