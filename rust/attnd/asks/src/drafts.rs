use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::crashpoint;
use attn_harness::harness::NoChat;
use attn_protocol::{
    AttachmentOwner, ChatUnreadReturnMessage, Draft, DraftFile, DraftOwner, DraftSaveMessage,
    DraftSaveResultMessage, DraftUpdatedMessage,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{Denied, From, Holds, PartError, Recovery, Refusal, Rules, within_profile};
use attn_store::{ATTACHMENT_READY, ATTACHMENT_STAGED, DraftError};
use serde_json::{Map, json};

use crate::attachments::uploaded_for;
use crate::prelude::*;
use attnd_base::asks::attachments::is_chat;
use attnd_base::asks::drafts::{DRAFTS_UPDATED, FOR_CHAT};
use attnd_base::daemon::route::Nothing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

pub const FOR_ASK: &str = "ask";

const FOR_ANNOTATIONS: &str = "annotations";

const FOR_QUICK_CAPTURE: &str = "quick_capture";
const UNREAD_WORDS_RETURNING: &str = "unread-words-returning";
const UNREAD_WORDS_RETURNED: &str = "unread-words-returned";

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::return_unread_messages);
    f.commands.app(
        Daemon::draft_save,
        Holds,
        within_profile(|d: &Daemon, profile, m: &DraftSaveMessage| {
            Box::pin(d.require_draft_owner_in_profile(profile, &m.draft.owner))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            refuses: Some(Daemon::refuse_draft_save),
            ..Rules::default()
        },
    );
    f.snapshot(DRAFTS_UPDATED, |d, profile| async move {
        Ok(Map::from_iter([
            ("drafts".into(), json!(d.shown_drafts(&profile).await)),
            ("profile_id".into(), json!(profile)),
        ]))
    });
    f.first_screen(|d, profile| async move {
        let drafts = json!(d.shown_drafts(&profile).await);
        Ok(Map::from_iter([("drafts".into(), drafts)]))
    });
}

/// The files that a draft names, and the owner that they are for.
fn files_named_by(draft: &Draft) -> Option<(AttachmentOwner, Vec<String>)> {
    if let Some(ask) = &draft.ask {
        let owner = AttachmentOwner {
            kind: attn_protocol::AttachmentOwnerKind::Ask,
            id: draft.owner.id.clone(),
        };
        let on_answers = ask
            .answers
            .iter()
            .filter_map(|answer| answer.attachments.as_ref());
        let named = ask.attachments.iter().chain(on_answers).flatten();
        return Some((owner, named.cloned().collect()));
    }
    let capture = draft.quick_capture.as_ref()?;
    let owner = AttachmentOwner {
        kind: attn_protocol::AttachmentOwnerKind::QuickCapture,
        id: capture.capture_id.clone(),
    };
    Some((owner, capture.attachments.clone().unwrap_or_default()))
}

#[methods]
impl Daemon {
    async fn require_draft_owner_in_profile(
        &self,
        selected: &str,
        owner: &DraftOwner,
    ) -> Result<(), Denied> {
        match &owner.kind[..] {
            FOR_CHAT => {
                let own = self.require_session_in_profile(selected, &owner.id).await;
                own.map_err(|_| Denied {
                    reason: NoChat(owner.id.as_str().into()).to_string(),
                    refusal: None,
                })
            }
            FOR_ASK => self.require_ask_in_profile(selected, &owner.id).await,
            FOR_ANNOTATIONS => self.require_session_in_profile(selected, &owner.id).await,
            _ => Ok(()),
        }
    }

    fn refuse_draft_save(&self, client: &Arc<WsClient>, m: &DraftSaveMessage, refusal: &Refusal) {
        self.send_to_client(
            client,
            &DraftSaveResultMessage {
                request_id: m.request_id.clone(),
                generation: m.draft.generation,
                error: Some(refusal.reason().into()),
                ..DraftSaveResultMessage::new()
            },
        );
    }

    async fn draft_save(self: Arc<Self>, from: From<Self>, m: DraftSaveMessage) {
        let owner = m.draft.owner.clone();
        let mut result = DraftSaveResultMessage {
            request_id: m.request_id,
            generation: m.draft.generation,
            ..DraftSaveResultMessage::new()
        };
        match self.save_draft(&from.profile, m.draft).await {
            Ok(Ok(())) => result.success = true,
            Ok(Err(DraftError::Stale { generation })) => {
                (result.stale, result.generation) = (Some(true), generation);
            }
            Ok(Err(err)) => result.error = Some(err.to_string()),
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
        if result.success {
            self.project_draft(&from.profile, owner).await;
        }
    }

    pub async fn save_draft(
        &self,
        profile: &str,
        draft: Draft,
    ) -> Result<Result<(), DraftError>, HandlerError> {
        let id = &draft.owner.id;
        if draft.owner.kind == FOR_CHAT {
            let session = self.store.for_profile(profile).session(id).await;
            if !session.is_some_and(|session| is_chat(&session)) {
                return Err(NoChat(id.as_str().into()).into());
            }
        }
        Ok(self
            .store
            .save_draft(profile, draft, self.clock.now())
            .await)
    }

    /// Puts what a person wrote to a chat, and no agent read, into the chat's draft. A chat that closed has none.
    async fn return_unread_messages(
        self: Arc<Self>,
        _: CancelCtx,
        m: ChatUnreadReturnMessage,
    ) -> Result<Nothing, PartError> {
        crashpoint::at(UNREAD_WORDS_RETURNING).await;
        let owner = DraftOwner {
            kind: FOR_CHAT.into(),
            id: m.session_id[..].into(),
        };
        let now = self.clock.now();
        let returned = self.store.return_to_draft(owner.clone(), m.messages, now);
        if let Some(profile) = returned.await? {
            crashpoint::at(UNREAD_WORDS_RETURNED).await;
            self.project_draft(&profile, owner).await;
        }
        Ok(Nothing {})
    }

    /// Sends a draft to the clients of its profile.
    pub async fn project_draft(self: &Arc<Self>, profile: &str, owner: DraftOwner) {
        if owner.kind == FOR_CHAT {
            self.phone_draft_changed(profile, &owner.id);
        }
        if !self.hub.has_clients() {
            return;
        }
        let key = format!("draft_updated:{}:{}", owner.kind, owner.id);
        let (d, profile) = (Arc::downgrade(self), profile.to_string());
        self.snapshots
            .send(&key, move || async move {
                if let Some(d) = d.upgrade() {
                    d.push_draft(profile, owner).await;
                }
            })
            .await;
    }

    async fn push_draft(&self, profile: String, owner: DraftOwner) {
        let mut draft = match self.store.draft(&profile, owner.clone()).await {
            Ok(Some(draft)) => draft,
            Ok(None) => return,
            Err(err) => {
                return self.logf(&format!(
                    "drafts: reading the {} draft of {}: {err}",
                    owner.kind, owner.id
                ));
            }
        };
        draft.files = self.draft_files(&profile, &draft).await;
        let message = DraftUpdatedMessage {
            draft,
            profile_id: profile.clone(),
            ..DraftUpdatedMessage::new()
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "project_draft runs directly rather than via a desktop-only projection so phone-only drafts sync when no desktop app is open"
        )]
        self.publish_to_profile(&profile, &json!(message));
    }

    pub async fn project_draft_with_file(self: &Arc<Self>, profile: &str, owner: &AttachmentOwner) {
        let (kind, id) = match owner.kind {
            attn_protocol::AttachmentOwnerKind::Ask => (FOR_ASK, &owner.id[..]),
            attn_protocol::AttachmentOwnerKind::QuickCapture => (FOR_QUICK_CAPTURE, profile),
            _ => return,
        };
        let owner = DraftOwner {
            kind: kind.into(),
            id: id.into(),
        };
        self.project_draft(profile, owner).await;
    }

    async fn draft_files(&self, profile: &str, draft: &Draft) -> Option<Vec<DraftFile>> {
        let (owner, ids) = files_named_by(draft)?;
        let store = self.store.for_profile(profile);
        let mut files = Vec::new();
        for id in ids {
            let held = match store.attachment(&id).await {
                Ok(Some(held)) => held,
                Ok(None) => continue,
                Err(err) => {
                    self.logf(&format!(
                        "drafts: reading file {id} of the draft of {}: {err}",
                        owner.id
                    ));
                    continue;
                }
            };
            let unsent = [ATTACHMENT_STAGED, ATTACHMENT_READY].contains(&&held.state[..]);
            if unsent && uploaded_for(&held, &owner) {
                files.push(DraftFile {
                    ready: held.state == ATTACHMENT_READY,
                    attachment: held.attachment,
                });
            }
        }
        Some(files).filter(|files| !files.is_empty())
    }

    async fn shown_drafts(&self, profile: &str) -> Vec<Draft> {
        if profile.is_empty() {
            return Vec::new();
        }
        let mut drafts = self.store.drafts(profile).await.unwrap_or_else(|err| {
            self.logf(&format!(
                "drafts: reading the drafts of profile {profile}: {err}"
            ));
            Vec::new()
        });
        for draft in &mut drafts {
            draft.files = self.draft_files(profile, draft).await;
        }
        drafts
    }
}
