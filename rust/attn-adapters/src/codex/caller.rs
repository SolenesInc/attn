//! Which session a call of the shared server is from. All conversations of a profile use one credential, and Codex names
//! the conversation in each call.

use attn_harness::harness::{
    Authenticated, CallerResolver, Identified, Refusal, ResolvedCaller, ServerCaller,
    parse_server_caller,
};
use attn_harness::{Error, RawJson};
use attn_rt::gojson;
use futures_util::future::BoxFuture;

use super::harness::CodexHarness;
use super::hidden::NamedThread;

pub const SHARED_PROFILE_ENV: &str = "ATTN_CODEX_SHARED_PROFILE";
pub const THREAD_ENV: &str = "CODEX_THREAD_ID";
pub const SHARED_CODEX_SERVER_PREFIX: &str = "codex:";

fn profile_of(subject: &str) -> &str {
    let profile = subject.strip_prefix(SHARED_CODEX_SERVER_PREFIX);
    profile.unwrap_or(subject)
}

impl CallerResolver for CodexHarness {
    fn owns_credential(&self, subject: &str) -> bool {
        subject.starts_with(SHARED_CODEX_SERVER_PREFIX)
    }

    fn authenticate(&self, subject: &str) -> Result<Authenticated, Error> {
        Ok(Authenticated {
            who: format!("shared Codex of profile {}", profile_of(subject)),
            per_call: true,
            ..Authenticated::default()
        })
    }

    fn identify_call<'a>(
        &'a self,
        subject: &'a str,
        meta: &'a RawJson,
    ) -> BoxFuture<'a, Identified> {
        Box::pin(self.identify(profile_of(subject), meta))
    }

    fn resolve_caller<'a>(&'a self, caller: &'a str) -> BoxFuture<'a, Option<ResolvedCaller>> {
        Box::pin(async move {
            let caller = parse_server_caller(caller)?;
            if caller.variable != THREAD_ENV || caller.scope.is_empty() {
                return None;
            }
            let (session, view) = self.shared.resolve_caller(&caller).await;
            Some(ResolvedCaller {
                session,
                view,
                profile: caller.scope,
            })
        })
    }
}

impl CodexHarness {
    async fn identify(&self, profile: &str, meta: &RawJson) -> Identified {
        let named = gojson::read::<NamedThread>(meta.text().as_bytes());
        let named = named.unwrap_or_default().thread;
        let conversation = named.trim();
        let refused = |who, code: &str, message, fix: &str| Identified {
            who,
            refusal: Some(Refusal {
                code: code.into(),
                message,
                fix: fix.into(),
            }),
            ..Identified::default()
        };
        if conversation.is_empty() {
            return refused(
                format!("shared Codex of profile {profile}"),
                "no_conversation",
                "the call's _meta names no Codex conversation in threadId".into(),
                "Call the tool from a Codex conversation; Codex names it in _meta.threadId.",
            );
        }
        let who = format!("shared Codex conversation {conversation}");
        let caller = ServerCaller {
            variable: THREAD_ENV.into(),
            scope: profile.into(),
            conversation: conversation.into(),
        };
        let (session, _) = self.shared.resolve_caller(&caller).await;
        if session.is_empty() {
            return refused(
                who,
                "no_session",
                format!("no session of profile {profile} holds Codex conversation {conversation}"),
                "Call the tool from a conversation that an attn session shows.",
            );
        }
        Identified {
            session,
            who,
            refusal: None,
        }
    }
}
