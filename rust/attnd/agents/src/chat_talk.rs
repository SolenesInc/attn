//! What a person sends to a chat, and what they choose for it.

use std::sync::Arc;

use attn_foundation::command::refuse;
use attn_foundation::launchmodel::LaunchModel;
use attn_foundation::protocol::SESSION_KIND_CHAT;
use attn_foundation::{modeltiers, setting};
use attn_harness::harness::{Approval, ApprovalChoice, Choice, Kind, ModelGiven};
use attn_harness::{Error, Named};
use attn_modules::modules::RESERVED_NAME;
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{
    ChatApproveMessage, ChatContinueMessage, ChatFileDiffMessage, ChatModelMessage,
    ChatNoteMessage, ChatNoteResult, ChatPermissionModeMessage, ChatPointFilesMessage,
    ChatSendMessage, ChatStopMessage, ChatTreeMessage, Command, SpawnSessionMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules, within_profile};
use attn_session_monitor::{Delivery, Stage};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::approval_rules::chat_result;
use crate::prelude::*;
use attnd_base::agents::chat_page::PageAsked;
use attnd_base::asks::one_of;
use attnd_base::daemon::route::Nothing;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const COMPACT: &str = "/compact";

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
                &self.session_id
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
    ChatContinueMessage;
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
    f.commands.app(
        handler,
        Beside,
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
    app(f, Daemon::receive_to_chat::<ChatContinueMessage>);
    app(f, Daemon::receive_to_chat::<ChatModelMessage>);
    app(f, Daemon::receive_to_chat::<ChatPermissionModeMessage>);
    f.commands.machine(false, Daemon::stop_chat);
    f.commands.machine(false, Daemon::approve_chat_call);
    f.commands.machine(false, Daemon::continue_chat);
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
        let compacts = m.text.trim() == COMPACT;
        if compacts && !ids.is_empty() {
            return Err("/compact takes no pictures".into());
        }
        if compacts && m.place.is_some() {
            return Err("/compact goes on only from where the chat is".into());
        }
        let mut delivery = match compacts {
            true => Delivery::chat_compact(&m.request_id),
            false => Delivery::composed(&m.request_id, &m.text),
        };
        delivery.send_anyway = m.send_anyway.unwrap_or_default();
        delivery.after_turn = !compacts && m.after_turn.unwrap_or_default();
        delivery.place = m.place;
        delivery.note = note.unwrap_or_default();
        delivery.restore_files = restore_files;
        delivery.pictures = self.chat_pictures(profile, &m.session_id, ids).await?;
        let placed = self.place_delivery(ctx, &m.session_id, &delivery).await;
        match placed.err {
            Some(err) if placed.stage != Stage::Placed => Err(err.into()),
            _ => Ok(()),
        }
    }

    pub async fn answer_chat_call(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: ChatApproveMessage,
    ) -> Result<(), PartError> {
        let session = m.session_id.clone();
        let Nothing {} = self.call(ctx, m).await?;
        self.broadcast_session_state_changed(&session).await;
        Ok(())
    }

    async fn stop_chat(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatStopMessage,
    ) -> Result<Nothing, PartError> {
        let chat = self.chat_of(&m.session_id).await?;
        chat.interrupt(&ctx, &m.session_id, &m.request_id, m.target.as_ref())
            .await?;
        Ok(Nothing {})
    }

    async fn approve_chat_call(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatApproveMessage,
    ) -> Result<Nothing, PartError> {
        let chat = self.chat_of(&m.session_id).await?;
        let approval = Approval {
            choice: ApprovalChoice::read(&m.choice)
                .ok_or_else(|| format!("a chat takes no answer {}", quote(&m.choice)))?,
            patterns: m.patterns.unwrap_or_default(),
            words: m.words.unwrap_or_default(),
        };
        chat.approve(&ctx, &m.session_id, &m.call, approval).await?;
        Ok(Nothing {})
    }

    async fn continue_chat(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatContinueMessage,
    ) -> Result<Nothing, PartError> {
        let chat = self.chat_of(&m.session_id).await?;
        chat.continue_run(&ctx, &m.session_id).await?;
        Ok(Nothing {})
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
        self.change_chat_model(&ctx, &m.session_id, to, ModelGiven::Picked)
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
        self.change_chat_model(ctx, session, to, ModelGiven::Recorded)
            .await
    }

    async fn change_chat_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        mut to: Choice,
        given: ModelGiven,
    ) -> Result<(), PartError> {
        let _switching = ctx
            .wait(self.chats.switching.lock(session.to_string()))
            .await?;
        let chat = self.chat_of(session).await?;
        let agent = self.agent_of(session).await;
        if to.harness.is_empty() {
            to.harness = agent.clone();
        }
        let leaves = to.harness != agent;
        if leaves && let Err(err) = self.harnesses().adapter(&to.harness, Kind::Chat) {
            let words = format!("a chat cannot switch to {}: {err}", to.harness);
            return Err(refuse(REFUSAL_INVALID_INPUT, words).into());
        }
        let head = self.open_chat_log().await?.chat(session).head().await?;
        let desired = Some(&head.desired).filter(|desired| desired.harness == to.harness);
        let desired = desired.map_or("", |desired| desired.model.id());
        if to.model.is_empty() {
            to.model = desired.into();
        }
        let given = match given == ModelGiven::Recorded || to.model == desired {
            true if !to.model.is_empty() => ModelGiven::Recorded,
            _ => ModelGiven::Picked,
        };
        if given == ModelGiven::Picked && (leaves || !to.model.is_empty()) {
            let model = self.chat_launch_model(ctx, session, &to.harness, &to.model);
            to.model = model.await?.into();
        }
        if leaves {
            chat.leave(ctx, session, to).await?;
            return Ok(());
        }
        chat.model(ctx, session, &to.model, &to.effort, given)
            .await?;
        self.card_module_changed(RESERVED_NAME);
        Ok(())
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
        let chat = self.chat_of(&m.session_id).await?;
        chat.permission_mode(&ctx, &m.session_id, &m.mode).await?;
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
        if !harness_id(&m.agent).is_empty() || m.kind.as_deref() != Some(SESSION_KIND_CHAT) {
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
