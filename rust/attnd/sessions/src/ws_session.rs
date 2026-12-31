use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, ListArgs, Then};
use attn_protocol::{
    CallerSessionMessage, ClearWarningsMessage, Profile, QueryMessage, Session, TendedSeed,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{From, Holds, Recovery, Rules, SocketCaller, everyone};
use serde::Serialize;
use serde_json::{Value, json};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.socket(
        Daemon::query,
        everyone::<_, QueryMessage>("the handler shows the caller's own profile"),
        Recovery::Served,
    );
    f.commands.socket(
        Daemon::caller_session,
        everyone::<_, CallerSessionMessage>("returns the caller's own session identity"),
        Recovery::Served,
    );
    f.commands.app(
        Daemon::clear_warnings_app,
        Holds,
        everyone::<_, ClearWarningsMessage>("daemon warnings are daemon-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.catalog_legacy("list", Daemon::run_list);
}

#[derive(Serialize)]
struct Listed {
    sessions: Vec<ListedSession>,
    profiles: Vec<Profile>,
}

#[derive(Serialize)]
struct ListedSession {
    #[serde(flatten)]
    session: Session,
    tended_seeds: Vec<TendedSeed>,
}

#[methods]
impl Daemon {
    async fn caller_session(self: Arc<Self>, from: SocketCaller, _: CallerSessionMessage) -> Value {
        match from.session.as_str() {
            "" => json!({"ok": true}),
            session => json!({"ok": true, "caller_session_id": session}),
        }
    }

    async fn clear_warnings_app(self: Arc<Self>, _: From<Self>, _: ClearWarningsMessage) {
        self.logf("Clearing daemon warnings");
        self.clear_warnings();
    }

    async fn run_list(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: ListArgs,
    ) -> Result<Then, HandlerError> {
        let mut profiles = self.live_protocol_profiles().await?;
        profiles.retain(|profile| caller.sees(profile.id.as_str()));
        let sessions = self.sessions_for_caller(&caller).await;
        let mut sessions = self.sessions_for_broadcast(sessions).await;
        sessions.retain(|session| caller.sees(session.profile_id.as_str()));
        let mut tended = self.tended_seeds(&caller.profile).await?;
        let sessions = sessions.into_iter().map(|session| ListedSession {
            tended_seeds: tended.remove(&session.id).unwrap_or_default(),
            session,
        });
        Then::answer(&Listed {
            sessions: sessions.collect(),
            profiles,
        })
    }

    pub async fn query(self: Arc<Self>, from: SocketCaller, m: QueryMessage) -> Value {
        let filter = m.filter.unwrap_or_default();
        let mut profiles = match self.live_protocol_profiles().await {
            Ok(profiles) => profiles,
            Err(err) => return json!({"ok": false, "error": format!("query: {err}")}),
        };
        let sessions = match from.profile.as_str() {
            "" => {
                self.store
                    .across_profiles("a person's shell has no profile and sees them all")
                    .sessions(&filter)
                    .await
            }
            profile => self.store.for_profile(profile).sessions(&filter).await,
        };
        profiles.retain(|profile| from.profile.is_empty() || profile.id.as_str() == from.profile);
        let sessions = self.sessions_for_broadcast(sessions).await;
        json!({"ok": true, "sessions": sessions, "profiles": profiles})
    }
}
