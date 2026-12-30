//! How a message of a phone is read and answered when it does not read, and what a phone changes of its own pairing.

use std::collections::HashSet;
use std::sync::Arc;

use attn_garden::crew::{HARNESS_LOGO_PNG_SIDE, rasterize_monochrome_svg};
use attn_links::homegateway::*;
use attn_rt::files;
use attn_rt::golang::quote;
use attn_store::PhonePushBell;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;

use crate::pairing::PushPrefsChange;
use crate::phone_push_rules::parse_home_gateway_push_rules;
use crate::prelude::*;
use attnd_base::daemon::facts::{PLUGIN_DISCONNECTED, PLUGIN_DRIVER_REGISTERED};
use attnd_base::phones::home_gateway_commands::{
    harness_logo_unread, pairing_revoke_unread, push_bell_clear_unread, push_bell_set_unread,
    push_prefs_set_unread,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

pub fn register(f: &mut Features) {
    f.reactions.on(
        [PLUGIN_DRIVER_REGISTERED, PLUGIN_DISCONNECTED],
        |d, _| async move {
            d.prune_harness_logo_pngs();
        },
    );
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
    f.gateway(
        "harness_logo",
        harness_logo_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewayHarnessLogo", async move {
                d.home_gateway_harness_logo(&conn, asked).await;
            });
            Ok(())
        },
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

    fn prune_harness_logo_pngs(&self) {
        let offered: HashSet<String> = self
            .harnesses()
            .all()
            .into_iter()
            .map(|harness| harness.logo.hash())
            .filter(|hash| !hash.is_empty())
            .collect();
        self.phones
            .harness_logo_pngs
            .lock()
            .retain(|hash, _| offered.contains(hash));
    }

    async fn home_gateway_harness_logo(&self, conn: &PhoneConn, asked: HomeGatewayHarnessLogo) {
        let hash = asked.hash.trim().to_string();
        let harnesses = self.harnesses().all();
        let offered_hashes: HashSet<String> = harnesses
            .iter()
            .map(|harness| harness.logo.hash())
            .filter(|hash| !hash.is_empty())
            .collect();
        self.phones
            .harness_logo_pngs
            .lock()
            .retain(|cached, _| offered_hashes.contains(cached));
        let offered = (!hash.is_empty())
            .then(|| {
                harnesses
                    .into_iter()
                    .find(|harness| harness.logo.hash() == hash)
                    .map(|harness| harness.logo)
            })
            .flatten();
        let rendered = match offered {
            None => Err(format!("no harness has logo {hash}")),
            Some(logo) => {
                let cached = self.phones.harness_logo_pngs.lock().get(&hash).cloned();
                match cached {
                    Some(cached) => cached,
                    None => {
                        let result = files::outside(move |_| {
                            rasterize_monochrome_svg(logo.view, &logo.body, HARNESS_LOGO_PNG_SIDE)
                                .map(|png| BASE64_STANDARD.encode(png))
                        })
                        .await;
                        if self
                            .harnesses()
                            .all()
                            .into_iter()
                            .any(|harness| harness.logo.hash() == hash)
                        {
                            self.phones
                                .harness_logo_pngs
                                .lock()
                                .insert(hash.clone(), result.clone());
                        }
                        result
                    }
                }
            }
        };
        let (png_base64, error) = match rendered {
            Ok(png) => (Some(png), None),
            Err(err) => (None, Some(err)),
        };
        let answer = HomeGatewayHarnessLogoResult {
            request_id: asked.request_id,
            hash,
            png_base64,
            error,
            ..HomeGatewayHarnessLogoResult::new()
        };
        if let Err(err) = conn.send(&answer).await {
            self.logf(&format!(
                "Home Gateway: answering the harness logo of phone {}: {err}",
                conn.phone.id
            ));
        }
    }
}
