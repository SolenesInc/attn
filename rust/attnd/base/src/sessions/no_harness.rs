//! What stands for a session's harness while none is converted: it keeps no conversations and starts nothing.

use std::collections::HashMap;
use std::sync::Arc;

use attn_harness::harness::{
    Adapter, AdapterFacts, AssistantWindow, Availability, Command, Conversation, ConversationRef,
    ConversationStore, Ending, Health, LaunchRequest, Models, Planned, RecoverPoint, Released,
    SessionFacts, TerminalEvent, no_model_discovery, typed_conversation,
};
use attn_harness::{Error, sessionstate};
use attn_protocol::TranscriptActivityResult;
use attn_rt::CancelCtx;
use attn_transcript::transcript::{EventPage, PageOptions};
use futures_util::future::{BoxFuture, ready};

const NO_HARNESS: &str = "no harness is converted";

fn refused<'a, T: Send + 'a>() -> BoxFuture<'a, Result<T, Error>> {
    Box::pin(ready(Err(NO_HARNESS.into())))
}

pub struct NoHarness;

impl Adapter for NoHarness {
    fn facts(&self) -> AdapterFacts {
        AdapterFacts {
            signals: sessionstate::shell(),
            ..AdapterFacts::default()
        }
    }

    fn health<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Health> {
        Box::pin(ready(Health::default()))
    }

    fn models<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        Box::pin(ready(Ok(no_model_discovery())))
    }

    fn plan(&self, _: &LaunchRequest) -> Result<Planned, Error> {
        Err(NO_HARNESS.into())
    }

    fn launch<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: LaunchRequest,
    ) -> BoxFuture<'a, Result<Command, Error>> {
        refused()
    }

    fn conversation(&self, _: &SessionFacts) -> Box<dyn Conversation> {
        typed_conversation(Some(NO_HARNESS.into()))
    }

    fn end<'a>(&'a self, _: &'a CancelCtx, _: Ending) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn terminal<'a>(&'a self, _: &'a str, _: TerminalEvent) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn start<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        refused()
    }

    fn recover<'a>(&'a self, _: &'a CancelCtx, _: RecoverPoint) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn setting_changed<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn released<'a>(&'a self, _: &'a str, _: Released) -> BoxFuture<'a, ()> {
        Box::pin(ready(()))
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(ready(()))
    }

    fn conversations(&self) -> Arc<dyn ConversationStore> {
        Arc::new(NoHarness)
    }
}

impl ConversationStore for NoHarness {
    fn check<'a>(
        &'a self,
        _: &'a CancelCtx,
        refs: &'a [ConversationRef],
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>> {
        let unknown = refs.iter().map(|asked| {
            let unknown = Availability {
                reason: NO_HARNESS.into(),
                check_failed: true,
                ..Availability::default()
            };
            (asked.clone(), unknown)
        });
        Box::pin(ready(unknown.collect()))
    }

    fn prepare<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        refused()
    }

    fn admit<'a>(&'a self, _: &'a ConversationRef) -> BoxFuture<'a, Result<(), Error>> {
        refused()
    }

    fn page<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>> {
        refused()
    }

    fn last_reply<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: usize,
    ) -> BoxFuture<'a, Result<String, Error>> {
        refused()
    }

    fn window<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
    ) -> BoxFuture<'a, (AssistantWindow, bool)> {
        Box::pin(ready((AssistantWindow::default(), false)))
    }

    fn activity<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<TranscriptActivityResult, Error>> {
        refused()
    }

    fn version<'a>(&'a self, _: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(ready(String::new()))
    }

    fn locate<'a>(&'a self, _: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(ready(String::new()))
    }

    fn id_from_path(&self, _: &str) -> String {
        String::new()
    }
}
