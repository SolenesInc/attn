use std::future::ready;
use std::sync::Arc;

use attn_harness::chatlog::CallAct;
use attn_harness::harness::{
    Accounts, Adapter, AdapterFacts, Approval, CallerResolver, Card, ChatPart, Choice, Command,
    Conversation, ConversationStore, Ending, FilesOf, Health, LaunchRequest, ModelGiven, Models,
    PickTurn, Planned, RecoverPoint, Refused, Released, RowsQuery, SessionFacts, TerminalEvent,
};
use attn_harness::{Error, RawJson};
use attn_machine::courier;
use attn_protocol::{ChatFileDiff, ChatPointFiles, ChatStopTarget, ChatTree};
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;

use super::Harness;

/// What the chats of one protocol do in their own way.
pub trait Protocol: Accounts + 'static {
    fn chats(&self) -> &Harness;

    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        profile: &'a str,
        refresh: bool,
    ) -> BoxFuture<'a, Result<Models, Error>>;

    fn health<'a>(&'a self, _ctx: &'a CancelCtx) -> BoxFuture<'a, Health> {
        Box::pin(self.chats().health())
    }

    fn start(&self) {}

    fn setting_changed<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ()> {
        let key = key.to_string();
        self.chats()
            .to_the_end(|chats| async move { chats.setting_changed(&key).await })
    }

    fn recover<'a>(&'a self, ctx: &'a CancelCtx, point: RecoverPoint) -> BoxFuture<'a, ()> {
        let ctx = ctx.clone();
        self.chats()
            .to_the_end(|chats| async move { chats.recover(&ctx, point).await })
    }

    fn terminal<'a>(&'a self, _terminal: &'a str, _event: TerminalEvent) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn released<'a>(&'a self, _profile: &'a str, _why: Released) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    /// A chat closed, and its agent has been told to end.
    fn ended<'a>(&'a self, _profile: &'a str, _session: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(ready(()))
    }

    fn caller_resolver(&self) -> Option<&dyn CallerResolver> {
        None
    }
}

/// The harness of a protocol, as the daemon uses it.
pub struct Chats(Arc<dyn Protocol>);

impl Chats {
    pub(crate) fn new(protocol: impl Protocol) -> Chats {
        let protocol: Arc<dyn Protocol> = Arc::new(protocol);
        protocol.chats().deps().gate.lock().register(&protocol);
        Chats(protocol)
    }
}

impl Adapter for Chats {
    fn facts(&self) -> AdapterFacts {
        self.0.chats().facts()
    }

    fn health<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Health> {
        self.0.health(ctx)
    }

    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        profile: &'a str,
        refresh: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        self.0.models(ctx, profile, refresh)
    }

    fn plan(&self, req: &LaunchRequest) -> Result<Planned, Error> {
        Ok(self.0.chats().plan(req))
    }

    fn launch<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: LaunchRequest,
    ) -> BoxFuture<'a, Result<Command, Error>> {
        let ctx = ctx.clone();
        self.0.chats().to_the_end(|chats| async move {
            chats.launch(&ctx, req).await?;
            Ok(Command::default())
        })
    }

    fn conversation(&self, session: &SessionFacts) -> Box<dyn Conversation> {
        self.0.chats().conversation(session.session.as_str())
    }

    fn end<'a>(&'a self, _: &'a CancelCtx, ending: Ending) -> BoxFuture<'a, ()> {
        let (protocol, session) = (self.0.clone(), ending.session.clone());
        let profile = ending.profile.clone();
        self.0.chats().to_the_end(|chats| async move {
            chats.end(ending).await;
            protocol.ended(&profile, session.as_str()).await;
        })
    }

    fn terminal<'a>(&'a self, terminal: &'a str, event: TerminalEvent) -> BoxFuture<'a, ()> {
        self.0.terminal(terminal, event)
    }

    fn start<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        self.0.start();
        Box::pin(ready(Ok(())))
    }

    fn recover<'a>(&'a self, ctx: &'a CancelCtx, point: RecoverPoint) -> BoxFuture<'a, ()> {
        self.0.recover(ctx, point)
    }

    fn setting_changed<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ()> {
        self.0.setting_changed(key)
    }

    fn released<'a>(&'a self, profile: &'a str, why: Released) -> BoxFuture<'a, ()> {
        self.0.released(profile, why)
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        self.0.stop()
    }

    fn caller_resolver(&self) -> Option<&dyn CallerResolver> {
        self.0.caller_resolver()
    }

    fn conversations(&self) -> Arc<dyn ConversationStore> {
        Arc::new(self.0.chats().clone())
    }

    fn accounts(&self) -> Option<&dyn Accounts> {
        Some(&*self.0)
    }
}

impl ChatPart for Chats {
    fn timeline<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<courier::Source, Error>> {
        Box::pin(self.0.chats().timeline(session))
    }

    fn rows<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
        query: RowsQuery,
    ) -> BoxFuture<'a, Result<RawJson, Error>> {
        Box::pin(self.0.chats().rows(session, query))
    }

    fn interrupt<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        request: &'a str,
        target: Option<&'a ChatStopTarget>,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let (ctx, session, request, target) = (
            ctx.clone(),
            session.to_string(),
            request.to_string(),
            target.cloned(),
        );
        self.0.chats().to_the_end(|chats| async move {
            chats
                .interrupt(&ctx, &session, &request, target.as_ref())
                .await
        })
    }

    fn act_on_call<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        request: &'a str,
        call: &'a str,
        act: CallAct,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let (ctx, session, request, call) = (
            ctx.clone(),
            session.to_string(),
            request.to_string(),
            call.to_string(),
        );
        self.0.chats().to_the_end(|chats| async move {
            let chat = chats.held_chat(&session).await?;
            chat.act_on_call(&ctx, &request, &call, act).await
        })
    }

    fn continue_run<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        request: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let (ctx, session, request) = (ctx.clone(), session.to_string(), request.to_string());
        self.0.chats().to_the_end(|chats| async move {
            chats
                .held_chat(&session)
                .await?
                .resume(&ctx, &request)
                .await
        })
    }

    fn dismiss_failure<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        request: &'a str,
        target: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let (ctx, session, request, target) = (
            ctx.clone(),
            session.to_string(),
            request.to_string(),
            target.to_string(),
        );
        self.0.chats().to_the_end(|chats| async move {
            let chat = chats.held_chat(&session).await?;
            chat.dismiss_failure(&ctx, &request, &target).await
        })
    }

    fn user_acted<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let session = session.to_string();
        self.0
            .chats()
            .to_the_end(|chats| async move { chats.user_acted(&session).await })
    }

    fn tree<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<ChatTree, Error>> {
        Box::pin(async move { self.0.chats().tree(session).await })
    }

    fn note<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        place: i64,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(self.0.chats().note(ctx, session, place))
    }

    fn point_files<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        of: FilesOf,
    ) -> BoxFuture<'a, Result<ChatPointFiles, Error>> {
        Box::pin(async move { self.0.chats().point_files(ctx, session, of).await })
    }

    fn file_diff<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        of: FilesOf,
        path: &'a str,
    ) -> BoxFuture<'a, Result<ChatFileDiff, Error>> {
        Box::pin(async move { self.0.chats().file_diff(ctx, session, of, path).await })
    }

    fn model<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        request: &'a str,
        model: &'a str,
        effort: &'a str,
        given: ModelGiven,
    ) -> BoxFuture<'a, Result<String, Error>> {
        let (ctx, session, request, model, effort) = (
            ctx.clone(),
            session.to_string(),
            request.to_string(),
            model.to_string(),
            effort.to_string(),
        );
        self.0.chats().to_the_end(|chats| async move {
            chats
                .model(&ctx, &session, &request, &model, &effort, given)
                .await
        })
    }

    fn permission_mode<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
        request: &'a str,
        mode: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let (session, request, mode) = (session.to_string(), request.to_string(), mode.to_string());
        self.0.chats().to_the_end(|chats| async move {
            chats.permission_mode(&session, &request, &mode).await
        })
    }

    fn leave<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        request: &'a str,
        to: Choice,
        turn: PickTurn,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let (ctx, session, request) = (ctx.clone(), session.to_string(), request.to_string());
        self.0.chats().to_the_end(|chats| async move {
            chats.leave(&ctx, &session, &request, to, turn).await
        })
    }

    fn goes_on_with<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        let session = session.to_string();
        self.0
            .chats()
            .to_the_end(|chats| async move { chats.goes_on_with(&session).await })
    }

    fn approve<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        request: &'a str,
        call: &'a str,
        approval: Approval,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let (ctx, session, request, call) = (
            ctx.clone(),
            session.to_string(),
            request.to_string(),
            call.to_string(),
        );
        self.0.chats().to_the_end(|chats| async move {
            chats
                .approve(&ctx, &session, &request, &call, approval)
                .await
        })
    }

    fn sync<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
        refused: Refused,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let session = session.to_string();
        self.0
            .chats()
            .to_the_end(|chats| async move { chats.sync(&session, refused).await })
    }

    fn hear<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.chats().hear(ctx, session))
    }

    fn send<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        text: String,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        let (ctx, session) = (ctx.clone(), session.to_string());
        self.0
            .chats()
            .to_the_end(|chats| async move { chats.send(&ctx, &session, text).await })
    }

    fn react<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        emoji: String,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let (ctx, session) = (ctx.clone(), session.to_string());
        self.0
            .chats()
            .to_the_end(|chats| async move { chats.react(&ctx, &session, emoji).await })
    }

    fn place<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        card: Card,
    ) -> BoxFuture<'a, Result<String, Error>> {
        let (ctx, session) = (ctx.clone(), session.to_string());
        self.0
            .chats()
            .to_the_end(|chats| async move { chats.place(&ctx, &session, card).await })
    }
}
