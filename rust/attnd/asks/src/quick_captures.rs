use std::collections::HashSet;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::ERROR_CODE_QUICK_CAPTURE_NOT_FOUND;
use attn_foundation::who::{Address, Party};
use attn_protocol::go_values::ERROR_CODE_UNAUTHORIZED_CLIENT;
use attn_protocol::{
    AttachmentDiscardMessage, AttachmentGetMessage, AttachmentPutMessage, AttachmentResult,
    AttachmentResultMessage, ProfileID, ProfileRef, QuickCaptureGetMessage,
    QuickCaptureListMessage, QuickCaptureListResult, QuickCaptureMailbox, QuickCaptureResult,
    QuickCaptureResultMessage, QuickCaptureSendMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::receive::{
    Beside, Denied, From, PartError, Recovery, Reply, Rules, SocketCaller, everyone, within_profile,
};
use attn_store::{Kind, StoreError};
use serde::Serialize;

use crate::attachments::require_canonical_uuid;
use crate::prelude::*;
use attnd_base::agents::agent_msg::reads_inbox_doorbells;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const UNTRUSTED_CLIENT: &str =
    "quick capture authoring, history and file uploads require the authenticated attn app";

const APP_ONLY_HISTORY: &str =
    "quick capture history is app-only; use the authenticated app WebSocket channel";

const ONLY_THE_APP_NAMES_A_MODULE: &str = "a paired sender cannot name a module; only attn's app says which module's screen sent a message";

#[derive(Serialize)]
pub struct Refused {
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<String>,
}

impl std::convert::From<HandlerError> for Refused {
    fn from(err: HandlerError) -> Refused {
        let missing = (err.downcast_ref::<StoreError>())
            .is_some_and(|err| err.is(Kind::QuickCaptureNotFound));
        Refused {
            error: err.to_string(),
            error_code: missing.then(|| ERROR_CODE_QUICK_CAPTURE_NOT_FOUND.into()),
        }
    }
}

/// What the requests about captures and files have in common.
pub trait Request {
    fn profile(&self) -> &ProfileRef;
    fn request(&self) -> &str;
}

macro_rules! requests {
    ($($message:ty),*) => {$(
        impl Request for $message {
            fn profile(&self) -> &ProfileRef {
                profile_asked(&self.profile_id)
            }

            fn request(&self) -> &str {
                self.request_id.as_deref().unwrap_or_default()
            }
        }
    )*};
}

requests!(
    QuickCaptureSendMessage,
    QuickCaptureGetMessage,
    QuickCaptureListMessage,
    AttachmentPutMessage,
    AttachmentDiscardMessage
);

pub fn register(f: &mut Features) {
    f.commands.app(
        |d: Arc<Daemon>, from, m: QuickCaptureSendMessage| async move {
            let request = m.request().to_string();
            let result = d.app_request(&from, m, Daemon::send_quick_capture).await;
            d.answer_quick_capture(&from, request, result);
        },
        Beside,
        within_profile(|d: &Daemon, profile, m: &QuickCaptureSendMessage| {
            Box::pin(d.require_quick_capture_in_profile(profile, m))
        }),
        Recovery::Served,
        quiet(refuse_quick_capture),
    );
    f.commands.app(
        |d: Arc<Daemon>, from, m: QuickCaptureGetMessage| async move {
            let request = m.request().to_string();
            let result = d.app_request(&from, m, Daemon::get_quick_capture).await;
            d.answer_quick_capture(&from, request, result);
        },
        Beside,
        within_profile(|d: &Daemon, profile, m: &QuickCaptureGetMessage| {
            Box::pin(d.require_client_profile(profile, m.profile()))
        }),
        Recovery::Served,
        quiet(refuse_quick_capture),
    );
    f.commands.app(
        |d: Arc<Daemon>, from, m: QuickCaptureListMessage| async move {
            let request = m.request().to_string();
            let result = d.app_request(&from, m, Daemon::list_quick_captures).await;
            d.answer_quick_capture(&from, request, result);
        },
        Beside,
        within_profile(|d: &Daemon, profile, m: &QuickCaptureListMessage| {
            Box::pin(d.require_client_profile(profile, m.profile()))
        }),
        Recovery::Served,
        quiet(refuse_quick_capture),
    );
    f.commands.app(
        |d: Arc<Daemon>, from, m: AttachmentPutMessage| async move {
            let request = m.request().to_string();
            let result = d.app_request(&from, m, Daemon::put_attachment).await;
            d.answer_attachment(&from, request, result);
        },
        Beside,
        within_profile(|d: &Daemon, profile, m: &AttachmentPutMessage| {
            Box::pin(d.require_client_profile(profile, m.profile()))
        }),
        Recovery::Served,
        quiet(refuse_attachment),
    );
    f.commands.app(
        |d: Arc<Daemon>, from, m: AttachmentDiscardMessage| async move {
            let request = m.request().to_string();
            let result = d.app_request(&from, m, Daemon::discard_attachment).await;
            d.answer_attachment(&from, request, result);
        },
        Beside,
        within_profile(|d: &Daemon, profile, m: &AttachmentDiscardMessage| {
            Box::pin(d.require_client_profile(profile, m.profile()))
        }),
        Recovery::Served,
        quiet(refuse_attachment),
    );
    f.commands.socket(
        |d: Arc<Daemon>, from, m: QuickCaptureSendMessage| async move {
            let token = m.sender_token.clone().unwrap_or_default();
            Reply(
                d.socket_request(from, &token, m, Daemon::send_paired_capture)
                    .await,
            )
        },
        within_profile(|d: &Daemon, profile, m: &QuickCaptureSendMessage| {
            Box::pin(d.require_quick_capture_in_profile(profile, m))
        }),
        Recovery::Served,
    );
    f.commands.socket(
        |d: Arc<Daemon>, from, m: AttachmentPutMessage| async move {
            let token = m.sender_token.clone().unwrap_or_default();
            Reply(
                d.socket_request(from, &token, m, Daemon::put_attachment)
                    .await,
            )
        },
        within_profile(|d: &Daemon, profile, m: &AttachmentPutMessage| {
            Box::pin(d.require_client_profile(profile, m.profile()))
        }),
        Recovery::Served,
    );
    f.commands.socket(
        |d: Arc<Daemon>, from, m: AttachmentDiscardMessage| async move {
            let token = m.sender_token.clone().unwrap_or_default();
            Reply(
                d.socket_request(from, &token, m, Daemon::discard_attachment)
                    .await,
            )
        },
        within_profile(|d: &Daemon, profile, m: &AttachmentDiscardMessage| {
            Box::pin(d.require_client_profile(profile, m.profile()))
        }),
        Recovery::Served,
    );
    f.commands.socket(
        |_: Arc<Daemon>, _, _: QuickCaptureGetMessage| async { app_only() },
        everyone("always refused on the socket"),
        Recovery::Served,
    );
    f.commands.socket(
        |_: Arc<Daemon>, _, _: QuickCaptureListMessage| async { app_only() },
        everyone("always refused on the socket"),
        Recovery::Served,
    );
    f.commands.machine(true, Daemon::read_attachment);
}

fn app_only() -> Reply<QuickCaptureResult, Refused> {
    Reply(Err(Refused {
        error: APP_ONLY_HISTORY.into(),
        error_code: None,
    }))
}

type Refuse<M> = fn(&Daemon, &Arc<WsClient>, &M, &attn_rt::receive::Refusal);

fn quiet<M>(refuses: Refuse<M>) -> Rules<Daemon, M> {
    Rules {
        unlogged: true,
        refuses: Some(refuses),
        ..Rules::default()
    }
}

fn refuse_quick_capture<M: Request>(
    d: &Daemon,
    client: &Arc<WsClient>,
    m: &M,
    refusal: &attn_rt::receive::Refusal,
) {
    d.send_to_client(
        client,
        &QuickCaptureResultMessage {
            profile_id: ProfileID::new(client.selected_profile()),
            request_id: m.request().into(),
            error: Some(refusal.reason().into()),
            ..QuickCaptureResultMessage::new()
        },
    );
}

fn refuse_attachment<M: Request>(
    d: &Daemon,
    client: &Arc<WsClient>,
    m: &M,
    refusal: &attn_rt::receive::Refusal,
) {
    d.send_to_client(
        client,
        &AttachmentResultMessage {
            profile_id: ProfileID::new(client.selected_profile()),
            request_id: m.request().into(),
            error: Some(refusal.reason().into()),
            ..AttachmentResultMessage::new()
        },
    );
}

fn told<T>(result: Result<T, Refused>) -> (Option<T>, Option<String>, Option<String>) {
    match result {
        Ok(result) => (Some(result), None, None),
        Err(refused) => (None, Some(refused.error), refused.error_code),
    }
}

#[methods]
impl Daemon {
    async fn require_quick_capture_in_profile(
        &self,
        selected: &str,
        m: &QuickCaptureSendMessage,
    ) -> Result<(), Denied> {
        self.require_client_profile(selected, m.profile()).await?;
        let session = m.mailbox.session_id.as_ref().map_or("", |id| id.as_str());
        self.require_session_in_profile(selected, session).await?;
        let member = m.mailbox.member_id.as_deref().unwrap_or_default().trim();
        self.require_crew_request_in_profile(selected, member).await
    }

    async fn app_request<M: Request, R>(
        self: &Arc<Self>,
        from: &From<Daemon>,
        m: M,
        run: impl AsyncFnOnce(&Arc<Daemon>, &str, M) -> Result<R, HandlerError>,
    ) -> Result<R, Refused> {
        if !from.client.identity.lock().trusted {
            return Err(Refused {
                error: UNTRUSTED_CLIENT.into(),
                error_code: Some(ERROR_CODE_UNAUTHORIZED_CLIENT.into()),
            });
        }
        let profile = self.request_profile("", m.profile(), &from.profile).await?;
        Ok(run(self, profile.as_str(), m).await?)
    }

    /// A request over the socket comes from a paired sender, which its token names.
    async fn socket_request<M: Request, R>(
        self: &Arc<Self>,
        from: SocketCaller,
        token: &str,
        m: M,
        run: impl AsyncFnOnce(&Arc<Daemon>, &str, M) -> Result<R, HandlerError>,
    ) -> Result<R, Refused> {
        let sender = self.require_paired_sender(token).await?;
        let own = ProfileRef::new(from.profile);
        let requested = match m.profile().is_empty() {
            true => &own,
            false => m.profile(),
        };
        let profile = self.sender_profile(&sender, requested).await?;
        Ok(run(self, profile.as_str(), m).await?)
    }

    async fn request_profile(
        &self,
        source: &str,
        requested: &ProfileRef,
        selected: &str,
    ) -> Result<ProfileID, HandlerError> {
        if !selected.is_empty() && !requested.is_empty() && requested.as_str() != selected {
            return Err(format!(
                "the request names profile {requested}; app selected profile {selected}"
            )
            .into());
        }
        let found = self.resolve_garden_profile(source, requested, selected);
        let profile = found.await?.id;
        if !selected.is_empty() && profile.as_str() != selected {
            return Err("the source session belongs to another profile".into());
        }
        Ok(profile)
    }

    fn answer_quick_capture(
        &self,
        from: &From<Daemon>,
        request_id: String,
        result: Result<QuickCaptureResult, Refused>,
    ) {
        let (result, error, error_code) = told(result);
        let answer = QuickCaptureResultMessage {
            profile_id: ProfileID::new(&from.profile),
            request_id,
            success: error.is_none(),
            result,
            error,
            error_code,
            ..QuickCaptureResultMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    fn answer_attachment(
        &self,
        from: &From<Daemon>,
        request_id: String,
        result: Result<AttachmentResult, Refused>,
    ) {
        let (result, error, error_code) = told(result);
        let answer = AttachmentResultMessage {
            profile_id: ProfileID::new(&from.profile),
            request_id,
            success: error.is_none(),
            result,
            error,
            error_code,
            ..AttachmentResultMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn validate_quick_capture_mailbox(
        &self,
        profile: &str,
        mailbox: &QuickCaptureMailbox,
    ) -> Result<Address, HandlerError> {
        if mailbox.kind != attn_protocol::QuickCaptureMailboxKind::Session
            && mailbox.session_id.is_some()
        {
            return Err(format!("{} mailbox cannot include session_id", mailbox.kind).into());
        }
        match &mailbox.kind {
            attn_protocol::QuickCaptureMailboxKind::Session => {
                if mailbox.member_id.is_some() {
                    return Err("session mailbox cannot include member_id".into());
                }
                let id = mailbox
                    .session_id
                    .as_ref()
                    .map_or("", |id| id.as_str())
                    .trim();
                if id.is_empty() {
                    return Err("session mailbox requires session_id".into());
                }
                let session = self.store.for_profile(profile).session(id).await;
                let session = session
                    .ok_or_else(|| format!("session {id} is not running in this profile"))?;
                if !reads_inbox_doorbells(&session) {
                    return Err(format!(
                        "session {id} is a shell; a capture goes only to an agent session"
                    )
                    .into());
                }
                Ok(self.inbox_address_of(session.id.as_str()).await)
            }
            attn_protocol::QuickCaptureMailboxKind::CrewMember => {
                let named = mailbox.member_id.as_deref().unwrap_or_default();
                if named.trim().is_empty() {
                    return Err("crew mailbox requires member_id".into());
                }
                let member = self.crew_member(named).await?;
                if member.profile_id != profile {
                    let named = quote(named);
                    return Err(format!("crew member {named} not found in this profile").into());
                }
                if member.id != named {
                    let id = quote(&member.id);
                    return Err(format!("member_id must be the stable roster identity {id}").into());
                }
                let key = member.key.ok_or("the crew member has no key")?;
                Ok(Party::member(key).address())
            }
            attn_protocol::QuickCaptureMailboxKind::Unrecognized(kind) => {
                Err(format!("unknown quick capture mailbox kind {}", quote(kind)).into())
            }
        }
    }

    async fn send_paired_capture(
        self: &Arc<Self>,
        profile: &str,
        m: QuickCaptureSendMessage,
    ) -> Result<QuickCaptureResult, HandlerError> {
        if m.module.is_some() {
            return Err(ONLY_THE_APP_NAMES_A_MODULE.into());
        }
        self.send_quick_capture(profile, m).await
    }

    pub async fn send_quick_capture(
        self: &Arc<Self>,
        profile: &str,
        m: QuickCaptureSendMessage,
    ) -> Result<QuickCaptureResult, HandlerError> {
        require_canonical_uuid(&m.capture_id)?;
        let store = self.store.for_profile(profile);
        let id = m.capture_id.clone();
        if !store.quick_capture_replay(m.clone()).await? {
            let to = self.validate_quick_capture_mailbox(profile, &m.mailbox);
            let to = to.await?;
            if m.content.trim().is_empty() && m.attachment_ids.is_empty() {
                return Err("quick capture needs text or at least one file".into());
            }
            let mut seen = HashSet::new();
            for id in &m.attachment_ids {
                require_canonical_uuid(id)?;
                if !seen.insert(id) {
                    return Err(format!("attachment {id} repeated").into());
                }
            }
            {
                let _held = self.asks.attachments.lock().await;
                self.give_files_to_capture(profile, &id, &m.attachment_ids)
                    .await?;
                let at = self.clock.wall();
                store.save_quick_capture(m, to.clone(), at).await?;
            }
            self.kick_inbox(&to);
        }
        self.quick_capture_record(profile, &id).await
    }

    async fn quick_capture_record(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<QuickCaptureResult, HandlerError> {
        let record = self.store.for_profile(profile).quick_capture(id).await?;
        Ok(QuickCaptureResult {
            record: Some(record),
            ..QuickCaptureResult::default()
        })
    }

    async fn get_quick_capture(
        self: &Arc<Self>,
        profile: &str,
        m: QuickCaptureGetMessage,
    ) -> Result<QuickCaptureResult, HandlerError> {
        self.quick_capture_record(profile, &m.capture_id).await
    }

    async fn list_quick_captures(
        self: &Arc<Self>,
        profile: &str,
        m: QuickCaptureListMessage,
    ) -> Result<QuickCaptureResult, HandlerError> {
        let store = self.store.for_profile(profile);
        let cursor = m.cursor.unwrap_or_default();
        let (items, next_cursor) = store.quick_captures(m.limit, &cursor).await?;
        Ok(QuickCaptureResult {
            list: Some(QuickCaptureListResult { items, next_cursor }),
            ..QuickCaptureResult::default()
        })
    }

    async fn put_attachment(
        self: &Arc<Self>,
        profile: &str,
        m: AttachmentPutMessage,
    ) -> Result<AttachmentResult, HandlerError> {
        let whole = m.r#final.then(|| m.owner.clone());
        let upload = self.attachment_put(profile, m).await?;
        if let Some(owner) = whole {
            self.project_draft_with_file(profile, &owner).await;
        }
        Ok(AttachmentResult {
            upload: Some(upload),
            ..AttachmentResult::default()
        })
    }

    async fn discard_attachment(
        self: &Arc<Self>,
        profile: &str,
        m: AttachmentDiscardMessage,
    ) -> Result<AttachmentResult, HandlerError> {
        self.attachment_discard(profile, m).await?;
        Ok(AttachmentResult {
            discarded: Some(true),
            ..AttachmentResult::default()
        })
    }

    async fn read_attachment(
        self: Arc<Self>,
        _: CancelCtx,
        m: AttachmentGetMessage,
    ) -> Result<AttachmentResult, PartError> {
        let source = m.source_session_id.as_ref().map_or("", |id| id.as_str());
        let requested = profile_asked(&m.profile_id);
        let profile = self.request_profile(source, requested, "").await?;
        let download = self.attachment_download(profile.as_str(), m).await?;
        Ok(AttachmentResult {
            download: Some(download),
            ..AttachmentResult::default()
        })
    }
}
