//! The phones paired with this home, and its link to Attn Cloud, through which they reach it.

use std::collections::BTreeSet;
use std::env;
use std::sync::{Arc, Weak};
use std::time::SystemTime;

use attn_foundation::config::CLOUD_URL_ENV;
use attn_foundation::setting::PHONE_ACCESS_ENABLED;
use attn_network::cloudlink;
use attn_network::cloudlink::{Config, Home, Identity, Link, Pairing, Phone, PushKey, Stream};
use attn_protocol::{
    PhoneLink, PhonePairBeginMessage, PhonePairBeginResultMessage, PhonePairCancelMessage,
    PhonePairCancelResultMessage, PhonePairing, PhonePairingCode, PhonePairingPushPrefsSetMessage,
    PhonePairingPushPrefsSetResultMessage, PhonePairingRevokeMessage,
    PhonePairingRevokeResultMessage, PhonesGetMessage, PhonesUpdatedMessage, ProfileID, Session,
    SessionPushBell, SessionPushBellClearMessage, SessionPushBellClearResultMessage,
    SessionPushBellSetMessage, SessionPushBellSetResultMessage,
};
use attn_rt::bus::{Event, Handled};
use attn_rt::golang::{parse_rfc3339, quote, rfc3339, rfc3339_nano};
use attn_rt::receive::{Beside, From, Recovery, Rules, own_view, within_profile};
use attn_rt::{BoxFuture, files, golang};
use attn_store as store;
use attn_store::{PhonePushBell, PhonePushKey, valid_phone_push_level};
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;

use crate::phone_push::{PHONE_PUSH_CONSUMER, PHONE_PUSH_FACTS};
use crate::prelude::*;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::daemon::facts::{PHONES_CHANGED, SESSION_PUSH_BELL_CHANGED};
use attnd_base::daemon::home_name::home_display_name;
use attnd_base::phones::pairing::PHONES_UPDATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::phones::home_gateway::HomeGatewayPhone;
use attnd_state::phones::pairing::{Linked, Running};
use attnd_state::phones::phone_push::PhonePushes;

const DEFAULT_CLOUD_URL: &str = "https://cloud.attn.codes";

const OUTPOST_UNLINKED: &str = "this daemon is an outpost; phones reach its agents through its home, so turn on phone access there";

fn cloud_url() -> String {
    let url = env::var(CLOUD_URL_ENV).unwrap_or_default();
    match url.trim() {
        "" => DEFAULT_CLOUD_URL.into(),
        url => url.trim_end_matches('/').into(),
    }
}

pub fn register(f: &mut Features) {
    f.step(Step::ConfigurePhoneAccess, |d, _| async move {
        d.configure_phone_access().await;
        Ok(())
    });
    f.setting_changed([&PHONE_ACCESS_ENABLED], |d, _| async move {
        d.configure_phone_access().await;
    });
    f.snapshot(PHONES_UPDATED, |d, profile| async move {
        d.phones_fields(&profile).await
    });
    f.projections.on([PHONES_CHANGED], |d, _| async move {
        d.project_snapshot(PHONES_UPDATED).await;
    });
    f.client_gone(|d, client| async move { d.end_phone_pairing_codes_held_by(&client).await });
    f.left_profile(|d, client| async move { d.end_phone_pairing_codes_held_by(&client).await });
    f.commands.app(
        Daemon::handle_phones_get,
        Beside,
        own_view(),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    macro_rules! refusing {
        ($result:ident) => {
            Rules {
                refuses: Some(|d, client, m, refusal| {
                    d.send_to_client(
                        client,
                        &$result {
                            request_id: m.request_id.clone(),
                            error: Some(refusal.reason().into()),
                            ..$result::new()
                        },
                    );
                }),
                ..Rules::default()
            }
        };
    }
    macro_rules! of_phone {
        ($handler:ident, $asked:ident, $result:ident) => {
            f.commands.app(
                Daemon::$handler,
                Beside,
                within_profile(|d: &Daemon, profile, m: &$asked| {
                    Box::pin(d.require_client_profile_id(profile, &m.profile_id))
                }),
                Recovery::Served,
                refusing!($result),
            );
        };
    }
    macro_rules! of_session {
        ($handler:ident, $asked:ident, $result:ident) => {
            f.commands.app(
                Daemon::$handler,
                Beside,
                within_profile(|d: &Daemon, profile, m: &$asked| {
                    Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
                }),
                Recovery::Served,
                refusing!($result),
            );
        };
    }
    of_phone!(
        handle_phone_pair_begin,
        PhonePairBeginMessage,
        PhonePairBeginResultMessage
    );
    of_phone!(
        handle_phone_pair_cancel,
        PhonePairCancelMessage,
        PhonePairCancelResultMessage
    );
    of_phone!(
        handle_phone_pairing_revoke,
        PhonePairingRevokeMessage,
        PhonePairingRevokeResultMessage
    );
    of_phone!(
        handle_phone_pairing_push_prefs_set,
        PhonePairingPushPrefsSetMessage,
        PhonePairingPushPrefsSetResultMessage
    );
    of_session!(
        handle_session_push_bell_set,
        SessionPushBellSetMessage,
        SessionPushBellSetResultMessage
    );
    of_session!(
        handle_session_push_bell_clear,
        SessionPushBellClearMessage,
        SessionPushBellClearResultMessage
    );
}

struct PhoneHome(Weak<Daemon>);

impl PhoneHome {
    pub fn with<T: Send + 'static, F: Future<Output = Result<T, String>> + Send + 'static>(
        &self,
        work: impl FnOnce(Arc<Daemon>) -> F + Send + 'static,
    ) -> BoxFuture<Result<T, String>> {
        let d = self.0.upgrade();
        Box::pin(async move { work(d.ok_or(attnd_state::daemon::STOPPING)?).await })
    }
}

pub(super) fn cloudlink_pairing(stored: store::PhonePairing) -> Pairing {
    Pairing {
        phone_id: stored.phone_id,
        profile_id: stored.profile_id,
        phone_sign_pub: stored.phone_sign_pub,
        phone_noise_pub: stored.phone_noise_pub,
        name: stored.name,
        push_key: stored.push_key.map(cloudlink_push_key),
        api: stored.api,
    }
}

fn cloudlink_push_key(PhonePushKey { id, key }: PhonePushKey) -> PushKey {
    PushKey { id, key }
}

impl Home for PhoneHome {
    fn pairings(&self) -> BoxFuture<Result<Vec<Pairing>, String>> {
        self.with(|d| async move {
            let stored = d
                .store
                .across_profiles("cloud link lists phone pairings across all profiles")
                .phone_pairings()
                .await;
            let stored = stored.map_err(|err| err.to_string())?;
            Ok(stored.into_iter().map(cloudlink_pairing).collect())
        })
    }

    fn add_pairing(&self, pairing: Pairing) -> BoxFuture<Result<(), String>> {
        self.with(|d| async move {
            let (id, profile) = (pairing.phone_id, pairing.profile_id);
            let name = match pairing.name.is_empty() {
                true => format!("Phone {}", id.get(..6).unwrap_or(&id)),
                false => pairing.name,
            };
            let added = d.store.add_phone_pairing(store::PhonePairing {
                phone_id: id.clone(),
                profile_id: profile.clone(),
                phone_sign_pub: pairing.phone_sign_pub,
                phone_noise_pub: pairing.phone_noise_pub,
                name: name.clone(),
                created_at: Some(d.clock.wall()),
                ..store::PhonePairing::default()
            });
            added.await.map_err(|err| err.to_string())?;
            d.logf(&format!(
                "phones: paired phone {id} ({name}) with profile {profile}"
            ));
            Ok(())
        })
    }

    fn push_key(&self, phone: Phone, fresh: PushKey) -> BoxFuture<Result<PushKey, String>> {
        self.with(|d| async move {
            let PushKey { id, key } = fresh;
            let fresh = PhonePushKey { id, key };
            let kept = d
                .store
                .phone_push_key(&phone.id, &phone.profile_id, fresh)
                .await;
            kept.map(cloudlink_push_key).map_err(|err| err.to_string())
        })
    }

    fn serve(&self, phone: Phone, stream: Stream, push_key: PushKey) -> BoxFuture<()> {
        let d = self.0.upgrade();
        Box::pin(async move {
            let Some(d) = d else {
                return;
            };
            d.touch_phone_pairing(&phone).await;
            let served = HomeGatewayPhone {
                id: phone.id.clone(),
                profile_id: phone.profile_id.clone(),
                push_key,
            };
            let why = d.serve_home_gateway(served, stream).await;
            d.touch_phone_pairing(&phone).await;
            let Phone { id, profile_id } = phone;
            d.logf(&format!(
                "phones: phone {id} left profile {profile_id}: {why}"
            ));
        })
    }

    fn changed(&self) {
        if let Some(d) = self.0.upgrade() {
            let told = d.clone();
            d.life.go("phonesChanged", async move {
                told.publish_ephemeral(EphemeralFact::PhonesLinkChanged {
                    profile_id: String::new(),
                })
                .await;
            });
        }
    }

    fn logf(&self, line: &str) {
        if let Some(d) = self.0.upgrade() {
            d.logf(line);
        }
    }
}

fn phones_changed(profile: &str) -> Vec<Event> {
    vec![Event::new(PHONES_CHANGED, profile)]
}

fn no_pairing(phone: &str, profile: &str) -> String {
    format!("phone {phone} has no pairing with profile {profile}")
}

fn wire_pairing_code(code: cloudlink::PairingCode) -> PhonePairingCode {
    PhonePairingCode {
        profile_id: ProfileID::new(code.profile_id),
        expires_at: rfc3339(code.expires_at),
        qr: code.qr,
        old_phone_app: code.old_phone_app.then_some(true),
    }
}

fn push_bell_facts(session: &str, on_every_phone: bool) -> Vec<Event> {
    on_every_phone
        .then(|| Event::new(SESSION_PUSH_BELL_CHANGED, session))
        .into_iter()
        .collect()
}

fn wire_session_push_bell(bell: PhonePushBell) -> SessionPushBell {
    SessionPushBell {
        level: attn_protocol::PhonePushLevel::from_wire(bell.level),
        until: bell.until.map(rfc3339_nano),
    }
}

fn parse_optional_time(text: Option<&str>, field: &str) -> Result<Option<SystemTime>, String> {
    let text = text.unwrap_or_default().trim();
    if text.is_empty() {
        return Ok(None);
    }
    let parsed = parse_rfc3339(text);
    parsed
        .map(Some)
        .ok_or_else(|| format!("{field} must be an RFC3339 timestamp"))
}

/// What a phone's push preferences become. None keeps what it has.
#[derive(Default, PartialEq)]
pub struct PushPrefsChange {
    pub default_level: Option<String>,
    pub paused: Option<bool>,
    pub paused_until: Option<SystemTime>,
}

#[methods]
impl Daemon {
    async fn configure_phone_access(self: &Arc<Self>) {
        let configuring = self.phones.configuring.lock().await;
        if !self.phone_access_enabled() {
            self.stop_cloud_link("").await;
            if let Err(err) = self.store.forget_held_phone_pushes().await {
                self.logf(&format!("phone push: forgetting held pushes: {err}"));
            }
        } else if !self.enrollment_status().is_home() {
            self.stop_cloud_link(OUTPOST_UNLINKED).await;
        } else if let Some(idle) = self.role.idle_reason() {
            self.stop_cloud_link(idle).await;
        } else {
            self.start_cloud_link().await;
        }
        drop(configuring);
        self.publish_ephemeral(EphemeralFact::PhonesLinkChanged {
            profile_id: String::new(),
        })
        .await;
    }

    async fn start_cloud_link(self: &Arc<Self>) {
        let _starting = self.phones.starting.lock().await;
        if self.cloud_link().is_some() {
            return;
        }
        let root = self.data_root.to_string_lossy().into_owned();
        let load = {
            let root = root.clone();
            files::run(move |fs| Identity::load(fs, &root))
        };
        let identity = match load.await {
            Ok(identity) => identity,
            Err(err) => {
                let why = format!(
                    "phone access is on, but this home's Attn Cloud keys could not be loaded: {err}. Move cloud_sign_key and cloud_noise_key out of {root} and turn phone access off and on to create new keys; every phone then pairs again"
                );
                self.logf(&format!("cloudlink: {why}"));
                self.phones.linked.lock().why_unlinked = why;
                return;
            }
        };
        let Some(home) = self.role.context() else {
            return;
        };
        let link = Link::new(Config {
            cloud_url: cloud_url(),
            home_name: files::outside(|_| home_display_name()).await,
            identity,
            home: Arc::new(PhoneHome(Arc::downgrade(self))),
            life: self.life.clone(),
        })
        .await;
        let (ctx, stop) = home.with_cancel();
        let (ending, ended) = oneshot::channel::<()>();
        let running = link.clone();
        let (pushes, pushing) = PhonePushes::new(self, &link);
        let started = self.life.go("cloudLink", async move {
            tokio::join!(running.run(&ctx), pushing.run(ctx.clone()));
            drop(ending);
        });
        if !started {
            return;
        }
        let told = pushes.clone();
        *self.phones.linked.lock() = Linked {
            running: Some(Running {
                link,
                pushes,
                stop,
                ended,
            }),
            why_unlinked: String::new(),
        };
        let handle = move |ctx, event| {
            let told = told.clone();
            async move {
                match told.handle(ctx, event).await {
                    Ok(()) => Handled::Done,
                    Err(err) => Handled::Retry(err),
                }
            }
        };
        let facts = PHONE_PUSH_FACTS.into();
        let registered = self.bus.register(PHONE_PUSH_CONSUMER, facts, handle).await;
        if let Err(err) = registered {
            self.logf(&format!("phone push: {err}"));
        }
    }

    pub(super) fn phone_pushes(&self) -> Option<Arc<PhonePushes>> {
        let linked = self.phones.linked.lock();
        linked
            .running
            .as_ref()
            .map(|running| running.pushes.clone())
    }

    async fn stop_cloud_link(&self, why_unlinked: &str) {
        let running = {
            let mut linked = self.phones.linked.lock();
            linked.why_unlinked = why_unlinked.into();
            linked.running.take()
        };
        if let Some(Running { stop, ended, .. }) = running {
            if let Err(err) = self.bus.unregister(PHONE_PUSH_CONSUMER).await {
                self.logf(&format!("phone push: {err}"));
            }
            drop(stop);
            let _ = ended.await;
        }
    }

    pub fn cloud_link(&self) -> Option<Arc<Link>> {
        let linked = self.phones.linked.lock();
        linked.running.as_ref().map(|running| running.link.clone())
    }

    async fn started_cloud_link(&self) -> Result<Arc<Link>, String> {
        let _starting = self.phones.starting.lock().await;
        let linked = self.phones.linked.lock();
        let running = linked.running.as_ref();
        running
            .map(|running| running.link.clone())
            .ok_or_else(|| linked.why_unlinked.clone())
    }

    async fn touch_phone_pairing(&self, phone: &Phone) {
        let Phone { id, profile_id } = phone;
        let seen = self.clock.wall();
        let facts = phones_changed(profile_id);
        match self
            .store
            .touch_phone_pairing(id, profile_id, seen, facts)
            .await
        {
            Ok(()) => self.announce_committed().await,
            Err(err) => {
                self.logf(&format!(
                    "phones: recording when phone {id} was last seen: {err}"
                ));
                self.publish_ephemeral(EphemeralFact::PhonesLinkChanged {
                    profile_id: profile_id.into(),
                })
                .await;
            }
        }
    }

    async fn phones_fields(&self, profile: &str) -> Result<Map<String, Value>, String> {
        let shown = json!(self.phones_snapshot(profile).await);
        let Value::Object(mut fields) = shown else {
            return Err("the phones are no object".into());
        };
        fields.remove("event");
        Ok(fields)
    }

    pub async fn phones_snapshot(&self, profile: &str) -> PhonesUpdatedMessage {
        let link = self.started_cloud_link().await;
        let why_unlinked = link.as_ref().err().cloned().unwrap_or_default();
        let mut shown = PhonesUpdatedMessage {
            link: PhoneLink {
                state: attn_protocol::PhoneLinkState::Off,
                cloud_url: cloud_url(),
                error: Some(why_unlinked).filter(|why| !why.is_empty()),
                ..PhoneLink::default()
            },
            ..PhonesUpdatedMessage::new()
        };
        let (mut connected, mut old_phone_apps) = (BTreeSet::new(), BTreeSet::new());
        if let Ok(link) = link {
            let status = link.status();
            shown.link.state = attn_protocol::PhoneLinkState::from_wire(status.state.as_str());
            if !status.error.is_empty() {
                shown.link.error = Some(status.error);
            }
            shown.link.home_id = Some(status.home_id).filter(|id| !id.is_empty());
            let codes = link.pairing_codes().into_iter();
            let codes = codes.filter(|code| !profile.is_empty() && code.profile_id == profile);
            shown.pairing_codes = codes.map(wire_pairing_code).collect();
            (connected, old_phone_apps) = (link.connected(), link.old_phone_apps());
        }
        if profile.is_empty() {
            return shown;
        }
        let store = self.store.for_profile(profile);
        let pairings = store.active_phone_pairings(self.clock.now());
        let pairings = pairings.await.unwrap_or_else(|err| {
            self.logf(&format!("phones snapshot: {err}"));
            Vec::new()
        });
        let at = |time: Option<SystemTime>| rfc3339(time.unwrap_or_else(golang::zero_time));
        let pairings = pairings.into_iter().map(|pairing| {
            let phone = Phone {
                id: pairing.phone_id.clone(),
                profile_id: pairing.profile_id.clone(),
            };
            let paused_until = pairing.push_paused_until.filter(|_| pairing.push_paused);
            PhonePairing {
                device_id: pairing.phone_id,
                profile_id: ProfileID::new(pairing.profile_id),
                name: pairing.name,
                created_at: at(pairing.created_at),
                last_seen_at: at(pairing.last_seen_at),
                connected: connected.contains(&phone),
                old_phone_app: old_phone_apps.contains(&phone).then_some(true),
                push_default: Some(attn_protocol::PhonePushLevel::from_wire(
                    pairing.push_default,
                )),
                push_paused: pairing.push_paused.then_some(true),
                push_paused_until: paused_until.map(rfc3339_nano),
            }
        });
        shown.pairings = pairings.collect();
        shown
    }

    async fn handle_phones_get(self: Arc<Self>, from: From<Self>, _: PhonesGetMessage) {
        let shown = self.phones_snapshot(&from.profile).await;
        self.send_to_client(&from.client, &shown);
    }

    async fn handle_phone_pair_begin(self: Arc<Self>, from: From<Self>, m: PhonePairBeginMessage) {
        let mut result = PhonePairBeginResultMessage {
            request_id: m.request_id,
            ..PhonePairBeginResultMessage::new()
        };
        match self
            .begin_phone_pairing(&from.client, m.profile_id.as_str())
            .await
        {
            Err(err) => result.error = Some(err),
            Ok(code) => (result.success, result.pairing_code) = (true, Some(code)),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn begin_phone_pairing(
        &self,
        client: &WsClient,
        profile: &str,
    ) -> Result<PhonePairingCode, String> {
        let link = self.started_cloud_link().await;
        let link = link.map_err(|why| match why.is_empty() {
            true => PHONE_ACCESS_ENABLED.refusal(),
            false => why,
        })?;
        let found = self.store.get_profile(profile).await.ok();
        let Some(profile) = found.filter(|profile| !profile.deleted()) else {
            return Err(format!("profile {} is not on this home", quote(profile)));
        };
        let code = link
            .new_pairing_code(profile.id.as_str(), &profile.name, Some(client.id))
            .await?;
        if client.gone.is_cancelled() {
            link.cancel_pairing_codes_held_by(client.id).await;
        }
        Ok(wire_pairing_code(code))
    }

    async fn end_phone_pairing_codes_held_by(&self, client: &WsClient) {
        if let Some(link) = self.cloud_link() {
            link.cancel_pairing_codes_held_by(client.id).await;
        }
    }

    async fn handle_phone_pair_cancel(
        self: Arc<Self>,
        from: From<Self>,
        m: PhonePairCancelMessage,
    ) {
        if let Some(link) = self.cloud_link() {
            link.cancel_pairing_code(m.profile_id.as_str()).await;
        }
        let result = PhonePairCancelResultMessage {
            request_id: m.request_id,
            success: true,
            ..PhonePairCancelResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn handle_phone_pairing_revoke(
        self: Arc<Self>,
        from: From<Self>,
        m: PhonePairingRevokeMessage,
    ) {
        let phone = Phone {
            id: m.device_id,
            profile_id: m.profile_id.into_inner(),
        };
        let removed = self.remove_phone_pairing(&phone).await;
        if removed.is_ok() {
            self.phone_pairing_removed(&phone).await;
        }
        let result = PhonePairingRevokeResultMessage {
            request_id: m.request_id,
            success: removed.is_ok(),
            error: removed.err(),
            ..PhonePairingRevokeResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    /// Whoever calls it calls `phone_pairing_removed` next, which cuts the phone.
    pub async fn remove_phone_pairing(&self, phone: &Phone) -> Result<(), String> {
        let Phone { id, profile_id } = phone;
        let facts = phones_changed(profile_id);
        let store = self.store.for_profile(profile_id);
        match store.remove_phone_pairing(id, facts).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(no_pairing(id, profile_id)),
            Err(err) => Err(err.to_string()),
        }
    }

    pub async fn phone_pairing_removed(&self, phone: &Phone) {
        let Phone { id, profile_id } = phone;
        self.logf(&format!(
            "phones: revoked phone {id} from profile {profile_id}"
        ));
        if let Some(link) = self.cloud_link() {
            link.revoked(phone).await;
        }
        self.announce_committed().await;
    }

    async fn handle_phone_pairing_push_prefs_set(
        self: Arc<Self>,
        from: From<Self>,
        m: PhonePairingPushPrefsSetMessage,
    ) {
        let set = async {
            let change = PushPrefsChange {
                default_level: m.default_level.map(|level| level.as_str().to_owned()),
                paused: m.paused,
                paused_until: parse_optional_time(m.paused_until.as_deref(), "paused_until")?,
            };
            self.set_phone_pairing_push_prefs(&m.device_id, m.profile_id.as_str(), change)
                .await
        };
        let set = set.await;
        let result = PhonePairingPushPrefsSetResultMessage {
            request_id: m.request_id,
            success: set.is_ok(),
            error: set.err(),
            ..PhonePairingPushPrefsSetResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    pub async fn set_phone_pairing_push_prefs(
        &self,
        phone: &str,
        profile: &str,
        change: PushPrefsChange,
    ) -> Result<(), String> {
        let now = self.clock.now();
        let store = self.store.for_profile(profile);
        let pairings = store.active_phone_pairings(now).await;
        let pairings = pairings.map_err(|err| err.to_string())?;
        let current = pairings.into_iter().find(|of| of.phone_id == phone);
        let current = current.ok_or_else(|| no_pairing(phone, profile))?;
        let level = change.default_level.unwrap_or(current.push_default);
        if !valid_phone_push_level(&level) {
            return Err(format!("invalid push level {}", quote(&level)));
        }
        let (paused, until) = match (change.paused, change.paused_until) {
            (Some(false), _) => (false, None),
            (_, Some(until)) if until <= now => {
                return Err("paused_until must be in the future".into());
            }
            (Some(true), until) | (None, until @ Some(_)) => (true, until),
            (None, None) => (current.push_paused, current.push_paused_until),
        };
        let facts = phones_changed(profile);
        let updated = store.set_phone_pairing_push_prefs(phone, &level, paused, until, facts);
        if !updated.await.map_err(|err| err.to_string())? {
            return Err(no_pairing(phone, profile));
        }
        self.announce_committed().await;
        Ok(())
    }

    async fn handle_session_push_bell_set(
        self: Arc<Self>,
        from: From<Self>,
        m: SessionPushBellSetMessage,
    ) {
        let profile = from.profile.clone();
        let set = async {
            let bell = PhonePushBell {
                session_id: m.session_id.as_str().trim().into(),
                level: m.level.as_str().to_owned(),
                until: parse_optional_time(m.until.as_deref(), "until")?,
                ..PhonePushBell::default()
            };
            self.set_session_push_bell(&profile, bell).await
        };
        let set = set.await;
        let result = SessionPushBellSetResultMessage {
            request_id: m.request_id,
            success: set.is_ok(),
            error: set.err(),
            ..SessionPushBellSetResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn handle_session_push_bell_clear(
        self: Arc<Self>,
        from: From<Self>,
        m: SessionPushBellClearMessage,
    ) {
        let profile = from.profile.clone();
        let cleared = self
            .clear_session_push_bell(&profile, "", m.session_id.as_str().trim())
            .await;
        let result = SessionPushBellClearResultMessage {
            request_id: m.request_id,
            success: cleared.is_ok(),
            error: cleared.err(),
            ..SessionPushBellClearResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    /// The profile of a live session, when it is the given one. An empty profile stands for any.
    async fn profile_of_live_session(&self, profile: &str, id: &str) -> Result<ProfileID, String> {
        let session = match profile {
            "" => {
                self.store
                    .across_profiles("unscoped push bell lookup resolves session profile")
                    .session(id)
                    .await
            }
            profile => self.store.for_profile(profile).session(id).await,
        };
        session
            .map(|session| session.profile_id)
            .ok_or_else(|| format!("no live session {id}"))
    }

    /// Sets how loud a session is on the bell's phone, or on every phone when it names none.
    pub async fn set_session_push_bell(
        self: &Arc<Self>,
        profile: &str,
        bell: PhonePushBell,
    ) -> Result<(), String> {
        if !valid_phone_push_level(&bell.level) {
            return Err(format!("invalid push level {}", quote(&bell.level)));
        }
        let session = bell.session_id.clone();
        let profile = self.profile_of_live_session(profile, &session).await?;
        if bell.until.is_some_and(|until| until <= self.clock.now()) {
            return Err("until must be in the future".into());
        }
        let on_every_phone = bell.device_id.is_empty();
        let store = self.store.for_profile(profile.as_str());
        let facts = push_bell_facts(&session, on_every_phone);
        let set = store.set_phone_push_bell(bell, facts).await;
        set.map_err(|err| err.to_string())?;
        self.push_bell_committed().await;
        Ok(())
    }

    pub async fn clear_session_push_bell(
        self: &Arc<Self>,
        profile: &str,
        phone: &str,
        session: &str,
    ) -> Result<bool, String> {
        let profile = self.profile_of_live_session(profile, session).await?;
        let store = self.store.for_profile(profile.as_str());
        let facts = push_bell_facts(session, phone.is_empty());
        let cleared = store.clear_phone_push_bell(phone, session, facts).await;
        let cleared = cleared.map_err(|err| err.to_string())?;
        if cleared {
            self.push_bell_committed().await;
        }
        Ok(cleared)
    }

    /// Adds how loud each session is on every phone.
    pub async fn show_push_bells(&self, sessions: &mut [Session]) {
        let bells = self.store.live_all_phones_session_bells(self.clock.now());
        let mut bells = bells.await.unwrap_or_default();
        for session in sessions {
            let bell = bells.remove(&session.id);
            session.push_bell = bell.map(wire_session_push_bell);
        }
    }

    async fn push_bell_committed(self: &Arc<Self>) {
        self.announce_committed().await;
        self.phones.conns.nudge();
    }
}
