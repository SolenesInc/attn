//! Whose call it is when the attnx server of a profile calls attn's tools. The server has one credential, and each call says
//! which chat it is from.

use std::future::ready;

use attn_harness::harness::{
    Authenticated, CallerResolver, Identified, Refusal, ResolvedCaller, chat_anchor,
};
use attn_harness::{Error, RawJson};
use attn_protocol::{SessionID, SessionKind};
use attn_rt::gojson::{self, from_json};
use futures_util::future::BoxFuture;

use super::Harness;

const SUBJECT_PREFIX: &str = "attnx:";

from_json! {
    struct CallMeta {
        #[serde(rename = "attn/actor")]
        actor: CallActor,
    }

    struct CallActor {
        session: String,
        anchor: String,
    }
}

/// What the credential of a profile's server is for.
pub(super) fn subject_of(profile: &str) -> String {
    format!("{SUBJECT_PREFIX}{profile}")
}

fn profile_of(subject: &str) -> &str {
    subject.strip_prefix(SUBJECT_PREFIX).unwrap_or_default()
}

impl CallerResolver for Harness {
    fn owns_credential(&self, subject: &str) -> bool {
        subject.starts_with(SUBJECT_PREFIX)
    }

    fn authenticate(&self, subject: &str) -> Result<Authenticated, Error> {
        Ok(Authenticated {
            who: format!("attnx server of profile {}", profile_of(subject)),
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

    fn resolve_caller<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<ResolvedCaller>> {
        Box::pin(ready(None))
    }
}

impl Harness {
    async fn identify(&self, profile: &str, meta: &RawJson) -> Identified {
        let meta: CallMeta = gojson::read(meta.text().as_bytes()).unwrap_or_default();
        let CallActor { session, anchor } = meta.actor;
        let who = match session.is_empty() {
            true => format!("attnx server of profile {profile}"),
            false => format!("chat {session}"),
        };
        let held = self.chats.host().sessions().get(&session).await;
        let is_its_own = held.is_some_and(|held| {
            held.profile_id.as_str() == profile
                && held.agent == *self.chats.id()
                && held.kind == SessionKind::Chat
        });
        if session.is_empty() || !is_its_own || chat_anchor(&session).as_str() != anchor {
            let message = format!("this call did not come from an open chat in profile {profile}");
            return Identified {
                who,
                refusal: Some(Refusal {
                    code: "no_session".into(),
                    message,
                    fix: "Call this tool from an open chat in this profile.".into(),
                }),
                ..Identified::default()
            };
        }
        Identified {
            session: SessionID::new(session),
            who,
            refusal: None,
        }
    }
}
