//! How a phone closes a session and opens it again.

use std::sync::Arc;

use attn_foundation::who::Actor;
use attn_links::homegateway::*;
use attn_protocol::SessionReopenAction;
use attn_store::SessionClose;

use crate::prelude::*;
use attnd_base::phones::home_gateway_commands::{session_close_unread, session_reopen_unread};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.gateway(
        "session_close",
        session_close_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewayClose", async move {
                let HomeGatewaySessionClose {
                    request_id,
                    session_id,
                    ..
                } = asked;
                let closed = d.close_from_phone(&conn.phone.profile_id, &session_id);
                let answer = HomeGatewaySessionCloseResult {
                    request_id,
                    error: closed.await.err(),
                    ..HomeGatewaySessionCloseResult::new()
                };
                let _ = conn.send(&answer).await;
            });
            Ok(())
        },
    );
    f.gateway(
        "session_reopen",
        session_reopen_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewayReopen", async move {
                let HomeGatewaySessionReopen {
                    request_id,
                    session_id,
                    ..
                } = asked;
                let opened = d.reopen_from_phone(&conn.phone.profile_id, &session_id);
                let answer = HomeGatewaySessionReopenResult {
                    request_id,
                    error: opened.await.err(),
                    ..HomeGatewaySessionReopenResult::new()
                };
                let _ = conn.send(&answer).await;
            });
            Ok(())
        },
    );
}

#[methods]
impl Daemon {
    async fn close_from_phone(self: &Arc<Self>, profile: &str, id: &str) -> Result<(), String> {
        let open = self.store.for_profile(profile).session(id).await;
        if open.is_none() {
            return Err(format!(
                "session {id} is not an open session of this pairing's profile"
            ));
        }
        let closed = SessionClose {
            by: Some(Actor::USER),
            ..SessionClose::default()
        };
        let closing = self.begin_session_close_as_user(id, closed, None);
        let teardown = closing.await.map_err(|err| err.to_string())?;
        self.finish_session_close(teardown).await;
        Ok(())
    }

    async fn reopen_from_phone(self: &Arc<Self>, profile: &str, id: &str) -> Result<(), String> {
        let in_profile = self.require_session_in_profile(profile, id).await;
        in_profile.map_err(|denied| denied.reason)?;
        let reopened = self.reopen_session(id, &SessionReopenAction::Reopen, None);
        reopened.await.map(|_| ()).map_err(|err| err.to_string())
    }
}
