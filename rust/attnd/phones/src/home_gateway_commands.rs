//! How a message of a phone is read and answered when it does not read, and what a phone changes of its own pairing.

use std::sync::Arc;

use attn_links::homegateway::*;
use attn_rt::golang::quote;
use attn_store::PhonePushBell;

use crate::pairing::PushPrefsChange;
use crate::phone_push_rules::parse_home_gateway_push_rules;
use crate::prelude::*;
use attnd_base::phones::home_gateway_commands::{
    pairing_revoke_unread, push_bell_clear_unread, push_bell_set_unread, push_prefs_set_unread,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

pub fn register(f: &mut Features) {
    f.gateway(
        "pairing_revoke",
        pairing_revoke_unread,
        |d, conn, asked| async move { d.home_gateway_revoke_pairing(&conn, asked).await },
    );
    f.gateway(
        "push_bell_set",
        push_bell_set_unread,
        |d, conn, asked| async move { d.home_gateway_push_bell_set(&conn, asked).await },
    );
    f.gateway(
        "push_bell_clear",
        push_bell_clear_unread,
        |d, conn, asked| async move { d.home_gateway_push_bell_clear(&conn, asked).await },
    );
    f.gateway(
        "push_prefs_set",
        push_prefs_set_unread,
        |d, conn, asked| async move { d.home_gateway_push_prefs_set(&conn, asked).await },
    );
}

/// The phone that a bell is for. Empty for every phone.
fn bell_phone(conn: &PhoneConn, scope: &str) -> Result<String, String> {
    match scope {
        HOME_GATEWAY_PUSH_BELL_SCOPE_PHONE => Ok(conn.phone.id.clone()),
        HOME_GATEWAY_PUSH_BELL_SCOPE_SESSION => Ok(String::new()),
        _ => Err(format!("invalid push bell scope {}", quote(scope))),
    }
}

#[methods]
impl Daemon {
    async fn home_gateway_revoke_pairing(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayPairingRevoke,
    ) -> Result<(), String> {
        let phone = conn.phone.paired();
        let removed = self.remove_phone_pairing(&phone).await;
        let is_removed = removed.is_ok();
        let sent = conn
            .send(&HomeGatewayPairingRevokeResult {
                request_id: asked.request_id,
                error: removed.err(),
                ..HomeGatewayPairingRevokeResult::new()
            })
            .await;
        if !is_removed {
            return sent;
        }
        self.phone_pairing_removed(&phone).await;
        let mut why = format!(
            "phone {} revoked its pairing with profile {}",
            phone.id, phone.profile_id
        );
        if let Err(err) = sent {
            why = format!("{why}\n{err}");
        }
        Err(why)
    }

    async fn home_gateway_push_bell_set(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayPushBellSet,
    ) -> Result<(), String> {
        let set = async {
            let bell = PhonePushBell {
                device_id: bell_phone(conn, &asked.scope)?,
                session_id: asked.session_id.clone(),
                level: asked.level,
                until: asked.until.map(|until| until.at()),
                ..PhonePushBell::default()
            };
            self.set_session_push_bell(&conn.phone.profile_id, bell)
                .await
        };
        let set = set.await;
        conn.send(&HomeGatewayPushBellSetResult {
            request_id: asked.request_id,
            session_id: asked.session_id,
            error: set.err(),
            ..HomeGatewayPushBellSetResult::new()
        })
        .await
    }

    async fn home_gateway_push_bell_clear(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayPushBellClear,
    ) -> Result<(), String> {
        let clear = async {
            let phone = bell_phone(conn, &asked.scope)?;
            self.clear_session_push_bell(&conn.phone.profile_id, &phone, &asked.session_id)
                .await
        };
        let cleared = clear.await;
        conn.send(&HomeGatewayPushBellClearResult {
            request_id: asked.request_id,
            session_id: asked.session_id,
            error: cleared.err(),
            ..HomeGatewayPushBellClearResult::new()
        })
        .await
    }

    async fn home_gateway_push_prefs_set(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayPushPrefsSet,
    ) -> Result<(), String> {
        let request_id = asked.request_id.clone();
        let set = self.set_push_prefs_of_phone(conn, asked).await;
        conn.send(&HomeGatewayPushPrefsSetResult {
            request_id,
            error: set.err(),
            ..HomeGatewayPushPrefsSetResult::new()
        })
        .await
    }

    async fn set_push_prefs_of_phone(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayPushPrefsSet,
    ) -> Result<(), String> {
        let rules = asked.rules.as_ref().map(parse_home_gateway_push_rules);
        let rules = rules.transpose()?;
        let change = PushPrefsChange {
            default_level: asked.default_level,
            paused: asked.paused,
            paused_until: asked.paused_until.map(|until| until.at()),
        };
        let (phone, profile) = (&conn.phone.id, &conn.phone.profile_id);
        if change != PushPrefsChange::default() {
            self.set_phone_pairing_push_prefs(phone, profile, change)
                .await?;
        }
        match rules {
            Some(rules) => self.set_phone_push_rules(profile, &rules).await,
            None => Ok(()),
        }
    }
}
