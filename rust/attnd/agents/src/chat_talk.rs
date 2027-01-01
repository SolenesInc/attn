//! What a person sends to a chat, and what they choose for it.

use std::sync::Arc;

use attn_foundation::command::refuse;
use attn_foundation::launchmodel::{LaunchModel, ModelChoice};
use attn_foundation::{modeltiers, setting};
use attn_harness::chat_commands::{
    BuiltinChatCommand, normalize_effort, parse_builtin_chat_command,
};
use attn_harness::chatlog::{
    self, AdmitRequest, CallAct, RequestCommand, StoredRequest, is_storage_failure,
};
use attn_harness::harness::{Approval, ApprovalChoice, Choice, Kind, ModelGiven};
use attn_harness::timeline::current_model;
use attn_harness::{Error, Named};
use attn_machine::courier::{Inflater, Message as CourierMessage, Screen};
use attn_modules::modules::RESERVED_NAME;
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{
    AgentCatalogMessage, AgentCatalogResult, ChatApproveMessage, ChatBackgroundMessage,
    ChatContinueMessage, ChatDismissFailureMessage, ChatFileDiffMessage, ChatModelMessage,
    ChatModelSelection, ChatNoteMessage, ChatNoteResult, ChatPermissionModeMessage,
    ChatPointFilesMessage, ChatSendMessage, ChatStopMessage, ChatTreeMessage, ChatWatchMessage,
    Command, HarnessModel, ProfileID, SessionID, SpawnSessionMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;
use attn_rt::receive::{Beside, Chooses, From, PartError, Recovery, Rules, Way, within_profile};
use attn_session_monitor::{Attempt, Delivery, Stage};
use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::approval_rules::chat_result;
use crate::prelude::*;
use attnd_base::agents::chat_page::PageAsked;
use attnd_base::asks::one_of;
use attnd_base::conversations::chat_failure::failure_of;
use attnd_base::daemon::route::Nothing;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::plugins::harness_models::ModelScope;

/// A message to one chat, whose answer names the request.
pub trait ToChat: Command + DeserializeOwned + Serialize + Send + Sync + 'static {
    fn session(&self) -> &str;
    fn request(&self) -> &str;
    /// Whether a page answers it, or chat_rows_result when it is refused.
    fn is_page(&self) -> bool;
}

macro_rules! to_chat {
    ($($message:ty $(, $page:ident)?;)*) => {$(
        impl ToChat for $message {
            fn session(&self) -> &str {
                self.session_id.as_str()
            }

            fn request(&self) -> &str {
                &self.request_id
            }

            fn is_page(&self) -> bool {
                to_chat!(@page self $(, $page)?)
            }
        }
    )*};
    (@page $m:ident) => { false };
    (@page $m:ident, page) => { true };
}

to_chat! {
    ChatApproveMessage;
    ChatBackgroundMessage;
    ChatContinueMessage;
    ChatDismissFailureMessage;
    ChatFileDiffMessage, page;
    ChatModelMessage;
    ChatNoteMessage;
    ChatPermissionModeMessage;
    ChatPointFilesMessage, page;
    ChatSendMessage;
    ChatStopMessage;
    ChatTreeMessage, page;
}

fn app<M: ToChat, F: Future<Output = ()> + Send + 'static>(
    f: &mut Features,
    handler: impl Fn(Arc<Daemon>, From<Daemon>, M) -> F + Send + Sync + 'static,
) {
    app_that_goes(f, Beside, handler);
}

fn app_that_goes<M: ToChat, F: Future<Output = ()> + Send + 'static>(
    f: &mut Features,
    way: impl Chooses<Daemon, M>,
    handler: impl Fn(Arc<Daemon>, From<Daemon>, M) -> F + Send + Sync + 'static,
) {
    f.commands.app(
        handler,
        way,
        within_profile(|d: &Daemon, profile, m: &M| {
            Box::pin(d.require_chat_in_profile(profile, m.session()))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &M, refusal| {
                if m.is_page() {
                    let request = Some(m.request().into());
                    return d.refuse_rows(client, &request, refusal.reason().into());
                }
                let refused = Err(refusal.reason().into());
                d.send_to_client(client, &chat_result(m.request(), refused));
            }),
            ..Rules::default()
        },
    );
}

pub fn register(f: &mut Features) {
    app(f, Daemon::receive_chat_send);
    app(f, Daemon::receive_chat_approve);
    app(f, Daemon::receive_chat_note);
    app(f, Daemon::receive_chat_point_files);
    app(f, Daemon::receive_chat_tree);
    app(f, Daemon::receive_chat_file_diff);
    app(f, Daemon::receive_to_chat::<ChatStopMessage>);
    app(f, Daemon::receive_to_chat::<ChatBackgroundMessage>);
    app(f, Daemon::receive_to_chat::<ChatContinueMessage>);
    app(f, Daemon::receive_to_chat::<ChatDismissFailureMessage>);
    app_that_goes(
        f,
        |_: &Daemon, m: &ChatModelMessage| {
            Way::InOrderBeside(format!("chat-pick/{}", m.session_id))
        },
        Daemon::receive_to_chat::<ChatModelMessage>,
    );
    app(f, Daemon::receive_to_chat::<ChatPermissionModeMessage>);
    f.commands.machine(false, Daemon::stop_chat);
    f.commands.machine(false, Daemon::background_chat_call);
    f.commands.machine(false, Daemon::approve_chat_call);
    f.commands.machine(false, Daemon::continue_chat);
    f.commands.machine(false, Daemon::dismiss_chat_failure);
    f.commands.machine(false, Daemon::choose_chat_model);
    f.commands
        .machine(false, Daemon::choose_chat_permission_mode);
    f.setting_check(&setting::NEW_CHAT_HARNESS, |d, _, value| async move {
        match harness_id(&value) {
            id if id.is_empty() => Ok(()),
            id => d.harnesses().adapter(&id, Kind::Chat).map(drop),
        }
    });
    f.setting_check(&setting::NEW_CHAT_MODEL, |d, _, value| async move {
        if value.trim() == d.setting(&setting::NEW_CHAT_MODEL).trim() {
            return Ok(());
        }
        let target = LaunchTarget {
            host: String::new(),
            profile: String::new(),
            harness: d.new_chat_harness().await,
            kind: Kind::Chat,
        };
        let accepted = d.accept_saved_model(d.life.ctx(), &target, &value).await;
        accepted.map_err(|err| err.to_string())
    });
    f.setting_check(&setting::LAUNCHER_LISTS, |_, _, value| async move {
        let choices = [
            setting::LAUNCHER_LISTS_CLIS_FIRST,
            setting::LAUNCHER_LISTS_CHATS_FIRST,
            setting::LAUNCHER_LISTS_CLIS,
            setting::LAUNCHER_LISTS_CHATS,
        ];
        one_of("launcher lists", &value, &choices)
    });
    f.setting_check(&setting::MODEL_TIER_OVERRIDES, |_, _, value| async move {
        modeltiers::parse_overrides(&value).map(drop)
    });
}

fn harness_id(agent: &str) -> String {
    to_lower(agent).trim().to_string()
}

/// What an act of a chat tells the app beside that it is done.
#[derive(Default)]
pub struct Answer {
    pub note: Option<String>,
}

#[methods]
impl Daemon {
    async fn receive_chat_send(self: Arc<Self>, from: From<Self>, m: ChatSendMessage) {
        let profile = from.client.selected_profile();
        let sent = async {
            self.send_to_chat(self.life.ctx(), &profile, &m).await?;
            Ok(Answer::default())
        };
        self.in_chat_profile(&from, &m, sent).await;
    }

    async fn receive_chat_note(self: Arc<Self>, from: From<Self>, m: ChatNoteMessage) {
        let asked = m.clone();
        let written = async {
            let ChatNoteResult { note } = self.call(self.life.ctx(), asked).await?;
            Ok(Answer { note: Some(note) })
        };
        self.in_chat_profile(&from, &m, written).await;
    }

    async fn receive_chat_tree(self: Arc<Self>, from: From<Self>, m: ChatTreeMessage) {
        self.show_chat_page(&from, PageAsked::Tree(m)).await;
    }

    async fn receive_chat_file_diff(self: Arc<Self>, from: From<Self>, m: ChatFileDiffMessage) {
        self.show_chat_page(&from, PageAsked::FileDiff(m)).await;
    }

    async fn receive_chat_point_files(self: Arc<Self>, from: From<Self>, m: ChatPointFilesMessage) {
        self.show_chat_page(&from, PageAsked::Files(m)).await;
    }

    async fn receive_chat_approve(self: Arc<Self>, from: From<Self>, m: ChatApproveMessage) {
        let answered = async {
            self.answer_chat_call(self.life.ctx(), m.clone()).await?;
            Ok(Answer::default())
        };
        self.in_chat_profile(&from, &m, answered).await;
    }

    async fn receive_to_chat<M: ToChat + Clone>(self: Arc<Self>, from: From<Self>, m: M) {
        let asked = m.clone();
        let done = async {
            let Nothing {} = self.call(self.life.ctx(), asked).await?;
            Ok(Answer::default())
        };
        self.in_chat_profile(&from, &m, done).await;
    }

    /// Does what the message asks when its chat is in the profile that the app had selected, and answers the app if it is
    /// still there, with what the act has to tell it.
    async fn in_chat_profile(
        &self,
        from: &From<Self>,
        m: &impl ToChat,
        act: impl Future<Output = Result<Answer, PartError>>,
    ) {
        let own = self.chat_profile_for(&from.profile, m.session()).await;
        let (done, answer) = match own {
            Err(err) => (Err(err.into()), Answer::default()),
            Ok(()) => {
                let done = act.await;
                if from.ctx.err().is_some() {
                    return;
                }
                match done {
                    Ok(answer) => (Ok(Vec::new()), answer),
                    Err(err) => (Err(err), Answer::default()),
                }
            }
        };
        let mut result = chat_result(m.request(), done);
        result.note = answer.note;
        self.send_to_client(&from.client, &result);
    }

    pub async fn send_to_chat(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        m: &ChatSendMessage,
    ) -> Result<(), PartError> {
        let goes = m.place.is_some();
        let note = m.note.clone().filter(|note| !note.trim().is_empty());
        if note.is_some() && !goes {
            return Err("a summary goes only with a message that takes the chat back".into());
        }
        let restore_files = m.restore_files.unwrap_or_default();
        if restore_files && !goes {
            return Err("files go back only with a message that takes the chat back".into());
        }
        let ids = m.pictures.as_deref().unwrap_or_default();
        let parsed = match parse_builtin_chat_command(&m.text) {
            Ok(parsed) => parsed,
            Err(invalid) => {
                let name = invalid.name();
                if !ids.is_empty() {
                    return Err(format!("/{name} takes no pictures").into());
                }
                if goes {
                    return Err(format!("/{name} goes on only from where the chat is").into());
                }
                return Err(invalid.usage().into());
            }
        };
        if let Some(cmd) = parsed {
            let name = cmd.name();
            if !ids.is_empty() {
                return Err(format!("/{name} takes no pictures").into());
            }
            if goes {
                return Err(format!("/{name} goes on only from where the chat is").into());
            }
            match cmd {
                BuiltinChatCommand::Compact => {}
                BuiltinChatCommand::Effort(Some(level)) => {
                    let chosen = ChatModelMessage {
                        request_id: m.request_id.clone(),
                        session_id: m.session_id.clone(),
                        effort: Some(level.to_owned()),
                        ..ChatModelMessage::new()
                    };
                    let Nothing {} = self.call(ctx, chosen).await?;
                    return Ok(());
                }
                BuiltinChatCommand::Effort(None) => {
                    let usage =
                        bare_effort_usage(self, ctx, profile, m.session_id.as_str()).await?;
                    return Err(usage.into());
                }
                BuiltinChatCommand::Model(Some(model)) => {
                    return switch_chat_model_command(self, ctx, profile, m, model).await;
                }
                BuiltinChatCommand::Model(None) => {
                    let usage = bare_model_usage(self, ctx, profile, m.session_id.as_str()).await?;
                    return Err(usage.into());
                }
            }
        }
        let compacts = matches!(parsed, Some(BuiltinChatCommand::Compact));
        let mut delivery = match compacts {
            true => Delivery::chat_compact(&m.request_id),
            false => Delivery::composed(&m.request_id, &m.text),
        };
        delivery.comes_back = !compacts;
        delivery.send_anyway = m.send_anyway.unwrap_or_default();
        delivery.after_turn = !compacts && m.after_turn.unwrap_or_default();
        delivery.place = m.place;
        delivery.note = note.unwrap_or_default();
        delivery.restore_files = restore_files;
        delivery.pictures = self
            .chat_pictures(profile, m.session_id.as_str(), ids)
            .await?;
        let placed = Attempt::from_result(
            self.call(ctx, delivery.message(m.session_id.as_str()))
                .await?,
        );
        match placed.err {
            Some(err) if placed.stage != Stage::Placed => Err(err.into()),
            _ => Ok(()),
        }
    }

    async fn stored_chat_request(
        &self,
        session: &str,
        request: &str,
    ) -> Result<Option<StoredRequest>, Error> {
        if request.is_empty() {
            return Ok(None);
        }
        let log = self.open_chat_log().await?;
        log.asked(session);
        log.chat(session).request(request).await
    }

    async fn refuse_chat_request(
        &self,
        session: &str,
        request: &str,
        command: RequestCommand,
        err: PartError,
    ) -> Result<(), PartError> {
        if request.is_empty() || is_storage_failure(&err) {
            return Err(err);
        }
        let Ok(log) = self.open_chat_log().await else {
            return Err(err);
        };
        let failure = failure_of(&err);
        match log
            .chat(session)
            .record_request(AdmitRequest::refused(request, command, failure))
            .await
        {
            Ok(stored) => stored.into_result(),
            Err(_) => Err(err),
        }
    }

    pub async fn answer_chat_call(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: ChatApproveMessage,
    ) -> Result<(), PartError> {
        let session = m.session_id.clone();
        let Nothing {} = self.call(ctx, m).await?;
        self.broadcast_session_state_changed(session.as_str()).await;
        Ok(())
    }

    async fn stop_chat(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatStopMessage,
    ) -> Result<Nothing, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        if let Some(call) = &m.call {
            let (session, request) = (m.session_id.as_str(), &m.request_id);
            let stopped = chat.act_on_call(&ctx, session, request, call, CallAct::STOP);
            stopped.await?;
            return Ok(Nothing {});
        }
        chat.interrupt(
            &ctx,
            m.session_id.as_str(),
            &m.request_id,
            m.target.as_ref(),
        )
        .await?;
        Ok(Nothing {})
    }

    async fn background_chat_call(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatBackgroundMessage,
    ) -> Result<Nothing, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        let (session, request) = (m.session_id.as_str(), &m.request_id);
        let moved = chat.act_on_call(&ctx, session, request, &m.call, CallAct::BACKGROUND);
        moved.await?;
        Ok(Nothing {})
    }

    async fn approve_chat_call(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatApproveMessage,
    ) -> Result<Nothing, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        if let Some(existing) = self
            .stored_chat_request(m.session_id.as_str(), &m.request_id)
            .await?
        {
            existing.into_result()?;
            return Ok(Nothing {});
        }
        let choice = match ApprovalChoice::read(m.choice.as_str()) {
            Some(choice) => choice,
            None => {
                let err: PartError =
                    format!("a chat takes no answer {}", quote(m.choice.as_str())).into();
                self.refuse_chat_request(
                    m.session_id.as_str(),
                    &m.request_id,
                    RequestCommand::Approve,
                    err,
                )
                .await?;
                return Ok(Nothing {});
            }
        };
        let approval = Approval {
            choice,
            patterns: m.patterns.unwrap_or_default(),
            words: m.words.unwrap_or_default(),
        };
        chat.approve(
            &ctx,
            m.session_id.as_str(),
            &m.request_id,
            &m.call,
            approval,
        )
        .await?;
        Ok(Nothing {})
    }

    async fn continue_chat(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatContinueMessage,
    ) -> Result<Nothing, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        chat.continue_run(&ctx, m.session_id.as_str(), &m.request_id)
            .await?;
        Ok(Nothing {})
    }

    async fn dismiss_chat_failure(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatDismissFailureMessage,
    ) -> Result<Nothing, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        let target = m.target.as_deref().unwrap_or_default();
        chat.dismiss_failure(&ctx, m.session_id.as_str(), &m.request_id, target)
            .await?;
        Ok(Nothing {})
    }

    pub async fn chat_picked_harness(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
    ) -> Result<String, PartError> {
        let current = chat_current_selection(self, ctx, session).await?;
        Ok(current.harness)
    }

    pub async fn choose_chat_model(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatModelMessage,
    ) -> Result<Nothing, PartError> {
        let to = Choice {
            harness: m.harness.unwrap_or_default(),
            model: m.model,
            effort: m.effort.unwrap_or_default(),
        };
        self.change_chat_model(
            &ctx,
            m.session_id.as_str(),
            &m.request_id,
            to,
            ModelGiven::Picked,
        )
        .await?;
        Ok(Nothing {})
    }

    /// Puts a chat on what another chat runs on, also when its harness no longer lists that model.
    pub async fn match_chat_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        to: Choice,
    ) -> Result<(), PartError> {
        self.change_chat_model(ctx, session, "", to, ModelGiven::Recorded)
            .await
    }

    async fn change_chat_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        request: &str,
        mut to: Choice,
        given: ModelGiven,
    ) -> Result<(), PartError> {
        let _ = self.chat_of(session).await?;
        if let Some(existing) = self.stored_chat_request(session, request).await? {
            return existing.into_result();
        }
        let turn = ctx
            .wait(self.chats.picking.lock(session.to_string()))
            .await?;
        let _switching = ctx
            .wait(self.chats.switching.lock(session.to_string()))
            .await?;
        let chat = self.chat_of(session).await?;
        let agent = self.agent_of(session).await;
        if to.harness.is_empty() {
            to.harness = agent.clone();
        }
        to.effort = to.effort.trim().to_string();
        let leaves = to.harness != agent;
        if leaves && let Err(err) = self.harnesses().adapter(&to.harness, Kind::Chat) {
            let words = format!("a chat cannot switch to {}: {err}", to.harness);
            let err: PartError = refuse(REFUSAL_INVALID_INPUT, words).into();
            return self
                .refuse_chat_request(session, request, RequestCommand::Model, err)
                .await;
        }
        let picked = given == ModelGiven::Picked;
        let head = self.open_chat_log().await?.chat(session).head().await?;
        let desired = Some(&head.desired).filter(|desired| desired.harness == to.harness);
        let desired = desired.map_or("", |desired| desired.model.id());
        if to.model.is_empty() {
            to.model = desired.into();
        }
        let model_given = match !picked || to.model == desired {
            true if !to.model.is_empty() => ModelGiven::Recorded,
            _ => ModelGiven::Picked,
        };
        if model_given == ModelGiven::Picked && (leaves || !to.model.is_empty()) {
            let model = self.chat_launch_model(ctx, session, &to.harness, &to.model);
            to.model = match model.await {
                Ok(model) => model.into(),
                Err(err) => {
                    return self
                        .refuse_chat_request(session, request, RequestCommand::Model, err)
                        .await;
                }
            };
        }
        if picked && !to.effort.is_empty() {
            to.effort = match self
                .validate_chat_effort(ctx, session, &to.harness, &to.model, &head, &to.effort)
                .await
            {
                Ok(effort) => effort,
                Err(err) => {
                    return self
                        .refuse_chat_request(session, request, RequestCommand::Model, err)
                        .await;
                }
            };
        }
        if leaves {
            chat.leave(ctx, session, request, to, Box::new(turn))
                .await?;
            return Ok(());
        }
        chat.model(ctx, session, request, &to.model, &to.effort, model_given)
            .await?;
        self.card_module_changed(RESERVED_NAME);
        Ok(())
    }

    fn harness_display_name(&self, harness: &str) -> String {
        self.harnesses()
            .find(harness)
            .map_or_else(|_| harness.into(), |found| found.display_name)
    }

    async fn validate_chat_effort(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        harness: &str,
        model: &str,
        head: &chatlog::Head,
        effort: &str,
    ) -> Result<String, PartError> {
        let facts = self.adapter(harness, Kind::Chat)?.facts();
        let name = self.harness_display_name(harness);
        if !facts.options.effort_pin {
            let words = format!("{name} does not support reasoning effort in a chat");
            return Err(refuse(REFUSAL_INVALID_INPUT, words).into());
        }
        let effective = effective_model_id(harness, model, head);
        let scope = ModelScope {
            profile: self.session_profile_owner(session).await,
            harness: harness.into(),
            kind: Kind::Chat.as_str().into(),
        };
        let mut catalog = match self.models_of_harness(ctx, &scope, false).await {
            Ok(catalog) => catalog,
            Err(_) => self
                .models_of_harness(ctx, &scope, true)
                .await
                .map_err(|err| {
                    refuse(
                        REFUSAL_INVALID_INPUT,
                        format!("cannot verify reasoning effort for {name}: {err}"),
                    )
                })?,
        };
        let mut matched = find_effective_model(&catalog.models, effective).cloned();
        if matched.is_none()
            && let Ok(refreshed) = self.models_of_harness(ctx, &scope, true).await
        {
            catalog = refreshed;
            matched = find_effective_model(&catalog.models, effective).cloned();
        }
        let Some(listed) = matched else {
            let words = if effective.is_empty() {
                format!("cannot verify reasoning effort for {name}: active model is unknown")
            } else {
                format!(
                    "cannot verify reasoning effort for model {}: not listed by {name}",
                    quote(effective)
                )
            };
            return Err(refuse(REFUSAL_INVALID_INPUT, words).into());
        };
        if listed.effort_support == attn_protocol::ModelCapabilitySupport::Unsupported {
            let words = format!(
                "model {} does not support reasoning effort",
                quote(&listed.id)
            );
            return Err(refuse(REFUSAL_INVALID_INPUT, words).into());
        }
        if listed.effort_levels.is_empty() {
            let words = format!(
                "reasoning effort levels for model {} are unavailable",
                quote(&listed.id)
            );
            return Err(refuse(REFUSAL_INVALID_INPUT, words).into());
        }
        normalize_effort(effort, &listed.effort_levels).ok_or_else(|| {
            let words = format!(
                "invalid effort {} for model {}; available levels: {}",
                quote(effort),
                quote(&listed.id),
                listed.effort_levels.join(", ")
            );
            refuse(REFUSAL_INVALID_INPUT, words).into()
        })
    }

    /// The exact model for a chat that runs on this machine.
    async fn chat_launch_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        harness: &str,
        model: &str,
    ) -> Result<LaunchModel, Error> {
        let target = LaunchTarget {
            host: String::new(),
            profile: self.session_profile_owner(session).await,
            harness: harness.into(),
            kind: Kind::Chat,
        };
        self.chosen_model(ctx, &target, model.into()).await
    }

    async fn choose_chat_permission_mode(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatPermissionModeMessage,
    ) -> Result<Nothing, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        chat.permission_mode(&ctx, m.session_id.as_str(), &m.request_id, m.mode.as_str())
            .await?;
        Ok(Nothing {})
    }

    /// Ends what waits in a chat for the user, who acted elsewhere.
    pub async fn user_acted_in_chat(&self, session: &str) {
        let acted = async {
            let chat = self.chat_of(session).await?;
            chat.user_acted(self.life.ctx(), session).await
        };
        if let Err(err) = acted.await {
            self.logf(&format!(
                "asks: end what waits for the user in chat {session}: {err}"
            ));
        }
    }

    pub async fn new_chat_harness(&self) -> String {
        let set = harness_id(&self.setting(&setting::NEW_CHAT_HARNESS));
        if !set.is_empty() {
            return set;
        }
        for harness in self.harnesses().all() {
            if self.offered(&harness.id, Kind::Chat).await {
                return harness.id;
            }
        }
        String::new()
    }

    /// Names the harness, the model and the effort of a new chat whose launch names no harness.
    pub async fn take_new_chat_default(&self, m: &mut SpawnSessionMessage) {
        if !harness_id(&m.agent).is_empty() || m.kind != Some(attn_protocol::SessionKind::Chat) {
            return;
        }
        m.agent = self.new_chat_harness().await;
        let fields = [
            (&mut m.model, &setting::NEW_CHAT_MODEL),
            (&mut m.effort, &setting::NEW_CHAT_EFFORT),
        ];
        for (field, setting) in fields {
            let value = self.setting(setting).trim().to_string();
            if field.as_deref().unwrap_or_default().trim().is_empty() && !value.is_empty() {
                *field = Some(value);
            }
        }
    }
}

struct ChatSelection {
    host: String,
    harness: String,
    model: String,
    effort: String,
}

struct HostChatCatalog {
    display_name: String,
    model_pin: Option<bool>,
    effort_pin: Option<bool>,
    models: Vec<HarnessModel>,
}

async fn switch_chat_model_command(
    d: &Arc<Daemon>,
    ctx: &CancelCtx,
    profile: &str,
    m: &ChatSendMessage,
    model: &str,
) -> Result<(), PartError> {
    let current = chat_current_selection(d, ctx, m.session_id.as_str()).await?;
    let kept_effort = if current.effort.is_empty() {
        None
    } else {
        kept_effort_for_model(d, ctx, &current, profile, model).await
    };
    let chosen = ChatModelMessage {
        request_id: m.request_id.clone(),
        session_id: m.session_id.clone(),
        model: model.to_owned(),
        effort: kept_effort,
        ..ChatModelMessage::new()
    };
    let Nothing {} = d.call(ctx, chosen).await?;
    Ok(())
}

async fn kept_effort_for_model(
    d: &Arc<Daemon>,
    ctx: &CancelCtx,
    current: &ChatSelection,
    profile: &str,
    target_model: &str,
) -> Option<String> {
    let mut catalog =
        chat_host_catalog(d, ctx, &current.host, profile, &current.harness, false).await;
    let mut matched = find_target_model(&catalog.models, target_model).cloned();
    if matched.is_none() {
        catalog = chat_host_catalog(d, ctx, &current.host, profile, &current.harness, true).await;
        matched = find_target_model(&catalog.models, target_model).cloned();
    }
    if catalog.effort_pin == Some(false) {
        return None;
    }
    let target = matched?;
    if target.effort_support == attn_protocol::ModelCapabilitySupport::Unsupported {
        return None;
    }
    normalize_effort(&current.effort, &target.effort_levels)
}

async fn bare_effort_usage(
    d: &Arc<Daemon>,
    ctx: &CancelCtx,
    profile: &str,
    session: &str,
) -> Result<String, PartError> {
    let current = chat_current_selection(d, ctx, session).await?;
    let catalog = chat_host_catalog(d, ctx, &current.host, profile, &current.harness, false).await;
    if catalog.effort_pin == Some(false) {
        return Ok(format!(
            "{} does not support reasoning effort in a chat.",
            catalog.display_name
        ));
    }
    let effective = find_effective_model(&catalog.models, &current.model);
    if let Some(model) =
        effective.filter(|m| m.effort_support == attn_protocol::ModelCapabilitySupport::Unsupported)
    {
        return Ok(format!(
            "Reasoning effort is not configurable for model {}.",
            model.id
        ));
    }
    let shown = if current.effort.is_empty() {
        "default"
    } else {
        &current.effort
    };
    match effective.filter(|m| !m.effort_levels.is_empty()) {
        Some(model) => Ok(format!(
            "Current effort: {shown}. Use /effort <level> ({}).",
            model.effort_levels.join(", ")
        )),
        None => Ok(format!("Current effort: {shown}. Use /effort <level>.")),
    }
}

async fn bare_model_usage(
    d: &Arc<Daemon>,
    ctx: &CancelCtx,
    profile: &str,
    session: &str,
) -> Result<String, PartError> {
    let current = chat_current_selection(d, ctx, session).await?;
    let catalog = chat_host_catalog(d, ctx, &current.host, profile, &current.harness, false).await;
    if catalog.model_pin == Some(false) {
        return Ok(format!(
            "{} does not support switching models in a chat.",
            catalog.display_name
        ));
    }
    let shown = if !current.model.is_empty() {
        current.model.as_str()
    } else if let Some(default) = catalog.models.iter().find(|m| m.default == Some(true)) {
        default.id.as_str()
    } else {
        "default"
    };
    Ok(format!("Current model: {shown}. Use /model <id>."))
}

async fn chat_host_catalog(
    d: &Arc<Daemon>,
    ctx: &CancelCtx,
    host: &str,
    profile: &str,
    harness: &str,
    refresh: bool,
) -> HostChatCatalog {
    let asked = AgentCatalogMessage {
        host: host.into(),
        models_for: Some(harness.into()),
        models_kind: Some(attn_protocol::SessionKind::Chat),
        profile_id: Some(ProfileID::new(profile)),
        refresh_models: refresh.then_some(true),
        ..AgentCatalogMessage::default()
    };
    let answer: Result<AgentCatalogResult, _> = d.call(ctx, asked).await;
    let result = match answer {
        Ok(catalog) => Some(catalog),
        Err(_) => {
            let fallback = AgentCatalogMessage {
                host: host.into(),
                ..AgentCatalogMessage::default()
            };
            d.call(ctx, fallback).await.ok()
        }
    };
    let Some(result) = result else {
        return HostChatCatalog {
            display_name: d.harness_display_name(harness),
            model_pin: None,
            effort_pin: None,
            models: Vec::new(),
        };
    };
    let listed = result.harnesses.iter().find(|h| h.id == harness);
    let chat = listed.and_then(|h| h.chat.as_ref());
    HostChatCatalog {
        display_name: listed.map_or_else(|| d.harness_display_name(harness), |h| h.name.clone()),
        model_pin: chat.map(|c| c.options.model_pin),
        effort_pin: chat.map(|c| c.options.effort_pin),
        models: result.models.unwrap_or_default(),
    }
}

async fn chat_current_selection(
    d: &Arc<Daemon>,
    ctx: &CancelCtx,
    session: &str,
) -> Result<ChatSelection, PartError> {
    let host = d.session_host(session).await;
    let shown = if host.is_empty() {
        let _ = d.chat_of(session).await?;
        let head = d.open_chat_log().await?.chat(session).head().await?;
        current_model(&head.desired, &head.applied)
    } else {
        read_remote_chat_model(d, ctx, session).await?
    };
    let harness = match shown.as_ref().map(|m| m.harness.as_str()) {
        Some(harness) if !harness.is_empty() => harness.to_owned(),
        _ => d.agent_of(session).await,
    };
    Ok(ChatSelection {
        host,
        harness,
        model: shown
            .as_ref()
            .and_then(|m| m.model.clone())
            .unwrap_or_default(),
        effort: shown
            .as_ref()
            .and_then(|m| m.effort.clone())
            .unwrap_or_default(),
    })
}

async fn read_remote_chat_model(
    d: &Arc<Daemon>,
    ctx: &CancelCtx,
    session: &str,
) -> Result<Option<ChatModelSelection>, PartError> {
    let (tx, rx) = oneshot::channel::<Result<Option<ChatModelSelection>, String>>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let send_tx = tx.clone();
    let end_tx = tx.clone();
    let lost_tx = tx;
    let screen = Screen {
        send: Box::new(move |message| {
            let Some(tx) = send_tx.lock().take() else {
                return;
            };
            let _ = tx.send(decode_initial_chat_model(&message));
        }),
        end: Box::new(move |reason| {
            if let Some(tx) = end_tx.lock().take() {
                let _ = tx.send(Err(reason.to_owned()));
            }
        }),
        lost: Box::new(move |reason| {
            if let Some(tx) = lost_tx.lock().take() {
                let _ = tx.send(Err(reason.to_owned()));
            }
        }),
    };
    let watch = ChatWatchMessage {
        session_id: SessionID::new(session),
        courier: format!("cmd-{}", Uuid::new_v4()),
        resume: None,
        ..ChatWatchMessage::new()
    };
    let route = d
        .route_courier(&watch, screen)
        .await
        .map_err(|err| PartError::from(err.reason))?;
    let model = ctx.wait(rx).await;
    route.close();
    model
        .map_err(|ended| PartError::from(ended.to_string()))?
        .map_err(|_| PartError::from("chat state unavailable"))?
        .map_err(PartError::from)
}

fn effective_model_id<'a>(harness: &str, model: &'a str, head: &'a chatlog::Head) -> &'a str {
    if !model.is_empty() {
        model
    } else if head.desired.harness == harness && !head.desired.model.id().is_empty() {
        head.desired.model.id()
    } else if head.applied.harness == harness && !head.applied.model.is_empty() {
        &head.applied.model
    } else {
        ""
    }
}

fn find_effective_model<'a>(models: &'a [HarnessModel], id: &str) -> Option<&'a HarnessModel> {
    if !id.is_empty() {
        models.iter().find(|m| m.id == id)
    } else {
        models.iter().find(|m| m.default == Some(true))
    }
}

fn find_target_model<'a>(models: &'a [HarnessModel], target: &str) -> Option<&'a HarnessModel> {
    match ModelChoice::from(target) {
        ModelChoice::Unset => models.iter().find(|m| m.default == Some(true)),
        ModelChoice::Named(id) => models.iter().find(|m| m.id == id),
    }
}

fn decode_initial_chat_model(
    message: &CourierMessage,
) -> Result<Option<ChatModelSelection>, String> {
    let mut inflater = Inflater::default();
    let load = inflater.inflate(&message.deflated, message.fresh)?;
    #[derive(Deserialize)]
    struct LoadItem {
        #[serde(rename = "_tag")]
        tag: String,
        timeline: Option<TimelineState>,
    }
    #[derive(Deserialize)]
    struct TimelineState {
        state: ModelState,
    }
    #[derive(Deserialize)]
    struct ModelState {
        model: Option<ChatModelSelection>,
    }
    let items: Vec<LoadItem> = serde_json::from_slice(&load).map_err(|err| err.to_string())?;
    items
        .into_iter()
        .find_map(|item| (item.tag == "timeline").then_some(item.timeline).flatten())
        .map(|timeline| timeline.state.model)
        .ok_or_else(|| "chat timeline carried no state".to_string())
}
