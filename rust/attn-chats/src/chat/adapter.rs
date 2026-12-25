use std::future::ready;
use std::sync::Arc;

use attn_harness::harness::{
    Accounts, Adapter, AdapterFacts, Approval, Card, ChatPart, Choice, Command, Conversation,
    ConversationStore, Ending, Health, LaunchRequest, Models, Planned, RecoverPoint, RowsQuery,
    SessionFacts, TerminalEvent,
};
use attn_harness::{Error, RawJson};
use attn_machine::courier;
use attn_protocol::ChatStopTarget;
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
        Box::pin(self.chats().setting_changed(key))
    }
}

/// The harness of a protocol, as the daemon uses it.
pub struct Chats<P>(pub P);

impl<P: Protocol> Adapter for Chats<P> {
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
        Box::pin(async move {
            self.0.chats().launch(ctx, req).await?;
            Ok(Command::default())
        })
    }

    fn conversation(&self, session: &SessionFacts) -> Box<dyn Conversation> {
        self.0.chats().conversation(&session.session)
    }

    fn end<'a>(&'a self, ctx: &'a CancelCtx, ending: Ending) -> BoxFuture<'a, ()> {
        Box::pin(self.0.chats().end(ctx, ending))
    }

    fn terminal<'a>(&'a self, _: &'a str, _: TerminalEvent) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn start<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        self.0.start();
        Box::pin(ready(Ok(())))
    }

    fn recover<'a>(&'a self, ctx: &'a CancelCtx, point: RecoverPoint) -> BoxFuture<'a, ()> {
        Box::pin(self.0.chats().recover(ctx, point))
    }

    fn setting_changed<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ()> {
        self.0.setting_changed(key)
    }

    fn released<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(ready(()))
    }

    fn conversations(&self) -> Arc<dyn ConversationStore> {
        Arc::new(self.0.chats().clone())
    }

    fn accounts(&self) -> Option<&dyn Accounts> {
        Some(&self.0)
    }
}

impl<P: Protocol> ChatPart for Chats<P> {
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
        Box::pin(self.0.chats().interrupt(ctx, session, request, target))
    }

    fn continue_run<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.chats().continue_run(ctx, session))
    }

    fn user_acted<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.chats().user_acted(session))
    }

    fn model<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        model: &'a str,
        effort: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(self.0.chats().model(ctx, session, model, effort))
    }

    fn permission_mode<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
        mode: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.chats().permission_mode(session, mode))
    }

    fn leave<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        to: Choice,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.chats().leave(ctx, session, to))
    }

    fn approve<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        call: &'a str,
        approval: Approval,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.chats().approve(ctx, session, call, approval))
    }

    fn sync<'a>(&'a self, _: &'a CancelCtx, session: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.chats().sync(session))
    }

    fn place<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
        card: Card,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(self.0.chats().place(session, card))
    }
}
