use std::future::ready;
use std::sync::Arc;

use attn_foundation::launchmodel::LaunchModel;
use attn_harness::Error;
use attn_harness::chatlog::{
    Add, CallAct, Change, Data, FailureKind, Input, Notice, NoticeEvent, SessionRef,
};
use attn_rt::{CancelCtx, gojson, golang, pausepoint, random};
use futures_util::future::BoxFuture;

use super::Attnx;
use super::server::{self, ProgramAct};
use super::state::{Config, Offered, Saved, is_in_server};
use super::stream::{Stream, StreamContext, StreamStep};
use super::transport::profile_of;
use super::wire::{Command, Message, PROTOCOL_VERSION};
use crate::chat::{self, Acted, Asked, Chat, Exit, Got, Spawn, Spawning, Step, call_id};
use crate::{approval, points};

/// How often in a row attn starts an attnx again that ends in the middle of a run and stores nothing. Receipt: attnx itself
/// gives a model call up after 4 starts (RETRIES in attnx-agent/src/generation.rs) and never starts a command twice, so
/// only an attnx that cannot work gets this far. The recorded plays get to 2. Nothing waits between two starts, so this
/// number is all that ends them.
const MAX_CUT: i64 = 10;

const TOO_OLD: &str =
    "this attnx is too old for a chat that went back to an earlier message, so it needs an update";

pub(super) struct Mapper {
    pub(super) main: Stream,
    pub(super) attnx: Arc<Attnx>,
    journal: String,
    /// The state that the last step left.
    cached: Option<Saved>,
}

impl Mapper {
    pub(super) fn new(chat: Arc<Chat>, attnx: Arc<Attnx>) -> Mapper {
        Mapper {
            main: Stream::new(chat),
            attnx,
            journal: String::new(),
            cached: None,
        }
    }

    async fn read(&mut self, st: &mut Step) -> Result<(), Error> {
        let ctx = self.main.chat.host().life().ctx().clone();
        let saved = self.state(&st.head.journal.host).await?;
        self.main.sync(&saved.session, st.head.position).await?;
        self.main.sync_stopping(&saved.stream);
        let mut drv = DriverStep {
            config: Config::at(&st.head),
            stored: st.stored.clone(),
            s: saved,
            got_at: 0,
            end: 0,
            exit: None,
            failure: None,
            m: self,
            st,
        };
        for got in std::mem::take(&mut drv.st.got) {
            (drv.got_at, drv.end) = (got.at, got.end);
            match got.what {
                Got::Exited(exit) => drv.exited(exit).await,
                Got::Line { unterminated, .. } if unterminated => {}
                Got::Line { text, .. } => {
                    if !drv.m.main.turn.can_open(drv.st) {
                        continue;
                    }
                    drv.line(&text).await;
                }
            }
        }
        (drv.got_at, drv.end) = (0, 0);
        let is_ready = drv.is_ready();
        if is_ready && !drv.s.session.is_empty() && !drv.config.stream.stop_on_open {
            approval::answer(&mut drv.main_stream()).await;
            drv.configure().await?;
            drv.main_stream().pump(&ctx).await?;
            drv.main_stream().ask_beside().await;
            drv.m.attnx.ask_usage(&drv.st.applied.model);
        }
        if let Some(err) = drv.failure.take() {
            return Err(err);
        }
        let is_ready = drv.is_ready();
        let exited = drv.exit.is_some();
        drv.main_stream().finish(is_ready, exited).await;
        let asked = drv.asked();
        drv.st.has_asked(asked);
        drv.save()
    }

    async fn state(&mut self, journal: &str) -> Result<Saved, Error> {
        if let Some(cached) = self.cached.as_ref().filter(|_| self.journal == journal) {
            return Ok(cached.clone());
        }
        let raw = self.main.chat.log().state().await?;
        self.journal = journal.into();
        Saved::decode(&raw)
    }
}

impl chat::Mapper for Mapper {
    fn spawn<'a>(
        &'a mut self,
        ctx: &'a CancelCtx,
        spawning: Spawning,
    ) -> BoxFuture<'a, Result<Spawn, Error>> {
        Box::pin(self.start(ctx, spawning))
    }

    fn step<'a>(&'a mut self, st: &'a mut Step) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.read(st))
    }

    fn working<'a>(&'a mut self, _: &'a CancelCtx) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(self.main.is_working())
    }

    fn steers<'a>(&'a mut self, _: &'a CancelCtx) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(self.main.is_working())
    }

    /// attnx keeps the turns that leave in the same file, as a conversation that the chat's config names.
    fn keep<'a>(
        &'a mut self,
        _: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<Option<SessionRef>, Error>> {
        let kept = SessionRef {
            session: session.into(),
            ..SessionRef::default()
        };
        Box::pin(ready(Ok(Some(kept))))
    }

    fn cut<'a>(
        &'a mut self,
        _: &'a CancelCtx,
        session: &'a str,
        at: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<SessionRef, Error>> {
        let cut = SessionRef {
            session: session.into(),
            at: at.into(),
        };
        Box::pin(ready(Ok(cut)))
    }

    fn act_on_call<'a>(
        &'a mut self,
        ctx: &'a CancelCtx,
        request: &'a str,
        call: &'a str,
        act: CallAct,
    ) -> BoxFuture<'a, Result<Acted, Error>> {
        Box::pin(async move {
            let chat = &self.main.chat;
            let head = chat.log().head().await?;
            let of_session = call_id(&head.agent_session, "");
            let (Some(servers), Some(call)) =
                (self.attnx.servers(), call.strip_prefix(&of_session))
            else {
                return Ok(Acted::Nothing);
            };
            let request = match request {
                "" => random::hex(8),
                request => request.into(),
            };
            let asked = ProgramAct {
                request: &format!("attn/{}/{act}/{request}", chat.id()),
                call,
                op: match act == CallAct::STOP {
                    true => server::STOP,
                    false => server::MOVE,
                },
            };
            let conversation = Config::at(&head).stream.conversation;
            let server = servers.server(&profile_of(chat).await?);
            let acted = servers.act_on_program(ctx, &server, conversation, asked);
            acted.await
        })
    }

    fn offered(&self, _: &str) -> chat::Offered {
        let models = self
            .attnx
            .connections
            .read()
            .map(|catalog| catalog.models.iter().map(|m| m.id.clone()).collect());
        chat::Offered {
            current: String::new(),
            models,
        }
    }

    fn compacts_at(&self, _: &str, model: &str) -> Option<i64> {
        self.attnx.connections.compact_at(model)
    }
}

/// One step of the chat, with what it sends and changes.
struct DriverStep<'a> {
    m: &'a mut Mapper,
    st: &'a mut Step,
    s: Saved,
    config: Config,
    stored: Vec<Input>,
    /// The time and the end in the journal of the line that is read, and zeros past the last.
    got_at: i64,
    end: i64,
    exit: Option<Exit>,
    failure: Option<Error>,
}

impl DriverStep<'_> {
    fn is_in_server(&self) -> bool {
        is_in_server(&self.s.session)
    }

    fn is_ready(&self) -> bool {
        self.exit.is_none() && self.s.opened && !self.s.refused
    }

    /// What the attnx has not answered yet.
    fn asked(&self) -> Option<Asked> {
        if self.exit.is_some() || self.s.refused {
            return None;
        }
        if !self.s.opened {
            return Some(Asked::to_open("open", ""));
        }
        let is_stopping = self.m.main.is_stopping(&self.s.stream);
        is_stopping.then(|| Asked::to_stop(""))
    }

    fn main_stream(&mut self) -> StreamStep<'_> {
        StreamStep {
            stream: &mut self.m.main,
            st: self.st,
            state: &mut self.s.stream,
            config: &mut self.config.stream,
            stored: &mut self.stored,
            failure: &mut self.failure,
            ctx: StreamContext {
                attnx: &self.m.attnx,
                session: &self.s.session,
                models: &self.config.models,
                keys: &self.s.keys,
                release: &self.s.release,
                opened: self.s.opened,
            },
            got_at: self.got_at,
            end: self.end,
        }
    }

    fn at(&self) -> i64 {
        match self.got_at {
            0 => self.st.now(),
            at => at,
        }
    }

    fn save(self) -> Result<(), Error> {
        let state = self.s.encode()?;
        let before = self.m.cached.as_ref().and_then(|saved| saved.encode().ok());
        if before.as_ref() != Some(&state) {
            self.st.set_state(state);
        }
        self.m.cached = Some(self.s);
        let config = golang::json(&self.config)?;
        if config != self.st.head.agent_config {
            self.st.set_agent_config(config);
        }
        Ok(())
    }

    async fn line(&mut self, line: &[u8]) {
        let message: Message = match gojson::parse(line) {
            Ok(message) => message,
            Err(err) => {
                let line = format!("attnx wrote a line attn cannot read: {err}");
                return self.m.main.chat.logf(&line);
            }
        };
        if self.s.refused && !self.s.opened {
            return;
        }
        match &message.kind[..] {
            "problem" => self.problem(message),
            "opened" => self.opened(message).await,
            "lost" => self.lost(message).await,
            "followEnded" => self.unread(message.why).await,
            "rejected" => self.rejected(message).await,
            "refused" if self.s.opened => {
                let line = format!("attnx refused a command: {}", message.why);
                self.m.main.chat.logf(&line);
            }
            "refused" => self.refuse(FailureKind::Unknown, message.why).await,
            _ => {
                if self.main_stream().reduce(message).await {
                    self.s.cut = 0;
                }
            }
        }
    }

    fn problem(&mut self, message: Message) {
        let Message { server, why, .. } = message;
        let text = format!("attnx has a problem with the MCP server {server}: {why}");
        let shown = self.config.shown_problems.entry(server).or_default();
        if shown.insert(why) {
            let id = format!("problem/{}/{}", self.st.agent.id, self.end);
            let said = Notice {
                text,
                ..Notice::default()
            };
            self.main_stream().note(id, said);
        }
    }

    async fn opened(&mut self, message: Message) {
        let speaks = message.protocol;
        if speaks != PROTOCOL_VERSION {
            let reason =
                format!("this attnx speaks protocol {speaks}, and attn speaks {PROTOCOL_VERSION}");
            return self.refuse(FailureKind::AttnFailed, reason).await;
        }
        let needs_conversations = self.config.needs_conversations(&self.st.head);
        if needs_conversations && message.conversation == 0 {
            return self.refuse(FailureKind::AttnFailed, TOO_OLD.into()).await;
        }
        self.s.opened = true;
        let models = message.models.iter().map(|offer| Offered {
            id: offer.model().to_string(),
            window: offer.window,
        });
        self.config.models = models.collect();
        self.main_stream()
            .opened(message.conversation, needs_conversations)
            .await;
    }

    async fn configure(&mut self) -> Result<(), Error> {
        let (mut want, mut has) = (self.st.desired.clone(), self.st.applied.clone());
        if self.st.switching() || want.harness != *self.m.attnx.def.id() || want.model.is_unknown()
        {
            return Ok(());
        }
        let has_new_tools = self.is_in_server() && want.tools_hash != has.tools_hash;
        if has_new_tools {
            has.tools_hash.clone_from(&want.tools_hash);
            self.m.attnx.tell_servers_soon();
        }
        let model_waits = self.main_stream().starts_again_for_a_key();
        if model_waits {
            want.model = LaunchModel::recorded(&has.model);
            want.effort.clone_from(&has.effort);
        }
        let mode = self
            .m
            .attnx
            .def
            .modes
            .get(self.st.permission_mode())
            .copied();
        if want.model.id() == has.model
            && want.effort == has.effort
            && want.instructions_version == has.instructions_version
            && mode.unwrap_or_default() == has.agent_mode
            && !has_new_tools
        {
            if self.st.head.mode_pick.open {
                let agent_mode = has.agent_mode.clone();
                let pick_gen = self.st.head.mode_pick.generation;
                let chat_mode = self.st.permission_mode();
                self.st
                    .confirm_permission_mode(&agent_mode, pick_gen, chat_mode, true);
            }
            return Ok(());
        }
        let tools = self.m.main.chat.tools().await;
        let same_tools = want.tools_hash == has.tools_hash;
        let (setup, mut applied) = self
            .m
            .setup(&want, &tools, &self.s.session, &self.s.dir, has)
            .await?;
        if !model_waits && same_tools {
            applied.desired_gen = self.st.head.desired_gen;
        }
        let agent_mode = applied.agent_mode.clone();
        self.st.set_applied(applied);
        if self.st.head.mode_pick.open {
            let pick_gen = self.st.head.mode_pick.generation;
            let chat_mode = self.st.permission_mode();
            self.st
                .confirm_permission_mode(&agent_mode, pick_gen, chat_mode, true);
        }
        self.st.send(Command::Configure { setup }.encode());
        Ok(())
    }

    async fn exited(&mut self, exit: Exit) {
        self.exit = Some(exit.clone());
        let left = self.main_stream().exited().await;
        if self.st.ending() || self.s.refused {
            return;
        }
        let reason = match () {
            () if exit.host_gone => "the harness host is gone".into(),
            () if exit.stderr.is_empty() => format!("attnx ended with {}", exit.code),
            () => exit.stderr,
        };
        if left || !self.s.opened {
            let line = format!("agent {} exited: {reason}", self.st.agent.id);
            self.m.main.chat.logf(&line);
        }
        if !left {
            return;
        }
        if !self.s.opened && !exit.host_gone {
            return self.refuse(FailureKind::NotStarted, reason).await;
        }
        if self.is_in_server() && exit.code != 0 {
            return self.refuse(FailureKind::AgentExited, reason).await;
        }
        self.s.cut += 1;
        if self.s.cut > MAX_CUT {
            return self.refuse(FailureKind::AgentExited, reason).await;
        }
        self.st.restart(true);
    }

    /// Gives the person their words back, as this agent cannot run the chat.
    async fn refuse(&mut self, kind: FailureKind, reason: String) {
        if self.s.refused {
            return;
        }
        self.s.refused = true;
        self.s.cut = 0;
        self.main_stream().refuse(kind, reason).await;
        if self.exit.is_none() && !self.st.ending() {
            self.st.stop();
        }
    }

    /// Fails the chat where the person sees it, as attnx cannot show what the conversation holds or does.
    async fn unread(&mut self, why: String) {
        if !self.m.main.turn.open {
            self.main_stream().began_itself();
        }
        let reason = format!("Attnx cannot read this chat: {why}");
        self.refuse(FailureKind::AgentExited, reason).await;
    }

    /// Takes back what the server does not carry out. Words for the run that goes on wait for the next one.
    async fn rejected(&mut self, message: Message) {
        let steers = self.main_stream().drop_steer(&message.request);
        if !steers {
            self.refuse(FailureKind::Unknown, message.why).await;
        }
    }

    async fn lost_in_server(&mut self) {
        let is_idle = !self.m.main.turn.open && self.s.stream.sending.is_empty();
        let session = self.s.session.clone();
        self.st.lose_session(&session);
        self.config = std::mem::take(&mut self.config).of_new_session();
        self.s.opened = false;
        if is_idle {
            return self.st.restart(!self.stored.is_empty());
        }
        let why = "Attnx no longer has this chat, but attn still has the full history. Your next message will start a new Attnx session with that history.";
        self.refuse(FailureKind::NotStarted, why.into()).await;
    }

    async fn lost(&mut self, message: Message) {
        if self.is_in_server() {
            return self.lost_in_server().await;
        }
        if self.config.needs_conversations(&self.st.head) && message.conversation == 0 {
            return self.refuse(FailureKind::AttnFailed, TOO_OLD.into()).await;
        }
        pausepoint::at(points::ATTNX_SESSION_LOST).await;
        self.st.forget_agent_session();
        self.config = std::mem::take(&mut self.config).of_new_session();
        let at = self.at();
        self.st.change(Change::Add(Add {
            id: format!("reset/{}", self.st.agent.id),
            data: Data::Notice(Notice {
                event: NoticeEvent::RESET,
                text: "attnx could not find its session, so the next prompt starts a new one"
                    .into(),
                at,
                ..Notice::default()
            }),
        }));
        let why = "attnx had no session to resume".into();
        self.refuse(FailureKind::NotStarted, why).await;
    }
}
