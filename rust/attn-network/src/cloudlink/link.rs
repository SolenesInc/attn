use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_foundation::http::Proxies;
use attn_rt::golang::duration_string;
use attn_rt::{CancelCtx, CtxError, Lifetime, clock, random};
use parking_lot::Mutex;
use reqwest::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex as Turn, OnceCell};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::cloud_relay::{
    Allowlist, DialError, PairingWindow, Socket, dial_home, fetch_push_silent, register,
};
use super::noise::relay_token;
use super::session::Session;
use super::{Home, Identity, Pairing, Phone, b64};
use crate::http;
use crate::json;

const PAIRING_LIFETIME: Duration = Duration::from_mins(10);

/// Bounds dial, challenge and ready. The Cloud Relay round trip measured 42 ms at p50.
pub(super) const CONNECT_WITHIN: Duration = Duration::from_secs(15);

/// A reconnect through the same Cloud Relay took about 100 ms (s-9ywtg5), so the first retry waits that long.
const FIRST_RETRY: Duration = Duration::from_millis(100);
const LAST_RETRY: Duration = Duration::from_secs(10);

const EXPIRY_TIMER: &str = "pairing-code-expiry";

pub struct Config {
    pub cloud_url: String,
    pub home_name: String,
    pub identity: Identity,
    pub home: Arc<dyn Home>,
    /// Tells the Cloud Relay of codes that expire.
    pub life: Lifetime,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Connecting,
    Connected,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Connecting => "connecting",
            State::Connected => "connected",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub error: String,
    pub home_id: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PairingCode {
    pub profile_id: String,
    pub pairing_id: String,
    pub expires_at: SystemTime,
    /// The same moment on the clock that nobody sets.
    ends: Duration,
    pub qr: String,
    pub old_phone_app: bool,
    secret: Vec<u8>,
    holder: Option<u64>,
}

/// What a phone scans.
#[derive(Serialize)]
pub struct Qr<'a> {
    pub v: i64,
    pub cloud: &'a str,
    pub home_id: &'a str,
    pub home_name: &'a str,
    pub home_noise_pub: String,
    pub profile_id: &'a str,
    pub profile_name: &'a str,
    pub pairing_id: &'a str,
    pub secret: String,
}

pub struct Link {
    pub(super) cfg: Config,
    client: OnceCell<Client>,
    held: Mutex<Held>,
    /// Held while a code becomes a pairing, and while an allowlist is read: a list never lacks a phone that is in between.
    pairing: Turn<()>,
}

struct Held {
    status: Status,
    /// By profile.
    codes: BTreeMap<String, PairingCode>,
    old_phone_apps: BTreeSet<Phone>,
    session: Option<Arc<Session>>,
    next_connect: CancellationToken,
}

impl Held {
    fn drop_expired(&mut self) {
        let now = clock::process().monotonic();
        self.codes.retain(|_, code| now < code.ends);
    }

    fn code(&mut self, pairing_id: &str) -> Option<&mut PairingCode> {
        self.drop_expired();
        self.codes
            .values_mut()
            .find(|code| code.pairing_id == pairing_id)
    }

    fn live_codes(&mut self) -> Vec<PairingCode> {
        self.drop_expired();
        let mut codes: Vec<PairingCode> = self.codes.values().cloned().collect();
        codes.sort_by_key(|code| code.ends);
        codes
    }
}

/// The pairing window of a new code. Unless it opens, also when nobody waits for that any more, the code is forgotten.
struct Window<'a> {
    link: &'a Link,
    pairing_id: &'a str,
    is_open: bool,
}

impl Drop for Window<'_> {
    fn drop(&mut self) {
        if self.is_open {
            return;
        }
        let mut held = self.link.held.lock();
        held.codes
            .retain(|_, code| code.pairing_id != self.pairing_id);
        drop(held);
        self.link.cfg.home.changed();
    }
}

impl Link {
    pub async fn new(cfg: Config) -> Arc<Link> {
        let status = Status {
            home_id: cfg.identity.home_id().await,
            ..Status::default()
        };
        Arc::new(Link {
            cfg,
            client: OnceCell::new(),
            held: Mutex::new(Held {
                status,
                codes: BTreeMap::new(),
                old_phone_apps: BTreeSet::new(),
                session: None,
                next_connect: CancellationToken::new(),
            }),
            pairing: Turn::new(()),
        })
    }

    pub fn home_name(&self) -> &str {
        &self.cfg.home_name
    }

    pub fn status(&self) -> Status {
        self.held.lock().status.clone()
    }

    /// Cancelled at the next connection to the Cloud Relay.
    pub fn next_connect(&self) -> CancellationToken {
        self.held.lock().next_connect.clone()
    }

    fn announce_connect(&self) {
        let next = CancellationToken::new();
        std::mem::replace(&mut self.held.lock().next_connect, next).cancel();
    }

    async fn set_status(&self, state: State, error: String) {
        let home_id = self.cfg.identity.home_id().await;
        self.held.lock().status = Status {
            state,
            error,
            home_id,
        };
        self.cfg.home.changed();
    }

    pub(super) fn session(&self) -> Option<Arc<Session>> {
        self.held.lock().session.clone()
    }

    pub fn pairing_codes(&self) -> Vec<PairingCode> {
        self.held.lock().live_codes()
    }

    /// A code for one phone, which takes the place of the profile's last one. It is good once the Cloud Relay has opened its
    /// window. The holder ends it with `cancel_pairing_codes_held_by`.
    pub async fn new_pairing_code(
        self: &Arc<Self>,
        profile_id: &str,
        profile_name: &str,
        holder: Option<u64>,
    ) -> Result<PairingCode, String> {
        let home_id = self.cfg.identity.home_id().await;
        if home_id.is_empty() {
            let status = self.status().error;
            let why = if status.is_empty() {
                "still connecting"
            } else {
                &status
            };
            return Err(format!(
                "this home has not registered with Attn Cloud yet ({why}); a QR code needs its home id"
            ));
        }
        let secret = random::bytes(32);
        let pairing_id = b64(&random::bytes(9));
        let qr = json::write(&Qr {
            v: 1,
            cloud: &self.cfg.cloud_url,
            home_id: &home_id,
            home_name: &self.cfg.home_name,
            home_noise_pub: b64(&self.cfg.identity.noise_pub()),
            profile_id,
            profile_name,
            pairing_id: &pairing_id,
            secret: b64(&secret),
        })?;
        let code = PairingCode {
            profile_id: profile_id.into(),
            pairing_id,
            expires_at: clock::process().wall() + PAIRING_LIFETIME,
            ends: clock::process().monotonic() + PAIRING_LIFETIME,
            qr,
            old_phone_app: false,
            secret,
            holder,
        };
        let session = {
            let mut held = self.held.lock();
            held.codes.insert(profile_id.into(), code.clone());
            held.session.clone()
        };
        self.tell_of_expiry();
        self.cfg.home.changed();
        let Some(session) = session else {
            return Ok(code);
        };
        let mut window = Window {
            link: self,
            pairing_id: &code.pairing_id,
            is_open: false,
        };
        let opened = session.allowlist_applied().await;
        window.is_open = opened.is_ok();
        drop(window);
        opened.map_err(|err| format!("the Cloud Relay did not open the pairing window: {err}"))?;
        Ok(code)
    }

    fn tell_of_expiry(self: &Arc<Self>) {
        let link = self.clone();
        self.cfg.life.go(EXPIRY_TIMER, async move {
            let mut expired = clock::process().new_timer(EXPIRY_TIMER, PAIRING_LIFETIME);
            if link.cfg.life.ctx().wait(expired.fired()).await.is_ok() {
                link.send_allowlist().await;
            }
        });
    }

    /// The phones whose app is too old for this home's handshake.
    pub fn old_phone_apps(&self) -> BTreeSet<Phone> {
        self.held.lock().old_phone_apps.clone()
    }

    pub(super) fn refused_old_phone_app(&self, phone: Phone) {
        self.held.lock().old_phone_apps.insert(phone);
        self.cfg.home.changed();
    }

    pub(super) fn refused_old_phone_app_on_pairing_code(
        &self,
        pairing_id: &str,
    ) -> Result<(), String> {
        match self.held.lock().code(pairing_id) {
            None => {
                return Err(format!(
                    "pairing code {pairing_id} was already used or expired"
                ));
            }
            Some(code) => code.old_phone_app = true,
        }
        self.cfg.home.changed();
        Ok(())
    }

    pub(super) fn answered_phone_app(&self, phone: &Phone) {
        let was_old = self.held.lock().old_phone_apps.remove(phone);
        if was_old {
            self.cfg.home.changed();
        }
    }

    pub async fn cancel_pairing_code(&self, profile_id: &str) {
        self.cancel_codes(|code| code.profile_id == profile_id)
            .await;
    }

    pub async fn cancel_pairing_codes_held_by(&self, holder: u64) {
        self.cancel_codes(|code| code.holder == Some(holder)).await;
    }

    async fn cancel_codes(&self, matches: impl Fn(&PairingCode) -> bool) {
        let ended = {
            let codes = &mut self.held.lock().codes;
            let held = codes.len();
            codes.retain(|_, code| !matches(code));
            codes.len() < held
        };
        if ended {
            self.cfg.home.changed();
            self.send_allowlist().await;
        }
    }

    pub(super) fn secret_for(&self, pairing_id: &str) -> Result<Vec<u8>, String> {
        let mut held = self.held.lock();
        let code = held.code(pairing_id);
        code.map(|code| code.secret.clone()).ok_or_else(|| {
            let lifetime = duration_string(PAIRING_LIFETIME);
            format!("pairing code {pairing_id} was already used or expired after {lifetime}; show a new one")
        })
    }

    /// Stores the pairing under the code's profile, and ends the code once it is stored.
    pub(super) async fn spend_pairing_code(
        &self,
        pairing_id: &str,
        mut pairing: Pairing,
    ) -> Result<Pairing, String> {
        let _turn = self.pairing.lock().await;
        let code = self.held.lock().code(pairing_id).cloned();
        let Some(code) = code else {
            return Err(format!(
                "pairing code {pairing_id} was used by another phone first or expired; show a new one"
            ));
        };
        pairing.profile_id = code.profile_id;
        self.cfg.home.add_pairing(pairing.clone()).await?;
        self.held
            .lock()
            .codes
            .retain(|_, held| held.pairing_id != code.pairing_id);
        Ok(pairing)
    }

    pub fn connected(&self) -> BTreeSet<Phone> {
        self.session()
            .map(|session| session.connected())
            .unwrap_or_default()
    }

    /// Closes the phone's connections. Its pairing is already gone from the home.
    pub async fn revoked(&self, phone: &Phone) {
        self.close_where(|connected| connected == phone).await;
    }

    pub async fn profile_removed(&self, profile_id: &str) {
        self.held.lock().codes.remove(profile_id);
        self.close_where(|connected| connected.profile_id == profile_id)
            .await;
    }

    async fn close_where(&self, matches: impl Fn(&Phone) -> bool) {
        self.send_allowlist().await;
        if let Some(session) = self.session() {
            session.close_phones(matches).await;
        }
    }

    pub(super) async fn send_allowlist(&self) {
        let Some(session) = self.session() else {
            return;
        };
        if let Err(err) = session.send_allowlist().await {
            let line = format!("cloudlink: sending the allowlist: {err}");
            self.cfg.home.logf(&line);
        }
    }

    pub(super) async fn allowlist(&self) -> Result<Allowlist, String> {
        let _turn = self.pairing.lock().await;
        let mut phones: Vec<String> = Vec::new();
        for pairing in self.cfg.home.pairings().await? {
            let key = b64(&pairing.phone_sign_pub);
            if !phones.contains(&key) {
                phones.push(key);
            }
        }
        let codes = self.pairing_codes().into_iter();
        let pairings = codes.map(|code| {
            let until = code.expires_at.duration_since(UNIX_EPOCH);
            PairingWindow {
                token_hash: b64(&Sha256::digest(relay_token(&code.secret))),
                until: i64::try_from(until.unwrap_or_default().as_millis()).unwrap_or(i64::MAX),
            }
        });
        Ok(Allowlist {
            phones,
            pairings: pairings.collect(),
        })
    }

    pub(super) async fn pairing_of(
        &self,
        phone_id: &str,
        profile_id: &str,
        phone_noise_pub: &[u8],
    ) -> Result<Pairing, String> {
        let pairing = self.find_pairing(phone_id, profile_id).await?;
        if pairing.phone_noise_pub != phone_noise_pub {
            return Err(
                "a paired phone presented a Noise key other than the one it paired with".into(),
            );
        }
        Ok(pairing)
    }

    pub(super) async fn find_pairing(
        &self,
        phone_id: &str,
        profile_id: &str,
    ) -> Result<Pairing, String> {
        let pairings = self.cfg.home.pairings().await?;
        let found = pairings
            .into_iter()
            .find(|pairing| pairing.phone_id == phone_id && pairing.profile_id == profile_id);
        found.ok_or_else(|| {
            let profile = attn_rt::golang::quote(profile_id);
            format!("phone {phone_id} has no pairing with profile {profile} on this home; it was revoked or never paired")
        })
    }

    /// Keeps the home connected until the context ends. Await it to its end: it waits for the phones it serves.
    #[expect(clippy::disallowed_methods, reason = "it paces retries of a socket")]
    pub async fn run(self: &Arc<Self>, ctx: &CancelCtx) {
        let mut wait = FIRST_RETRY;
        loop {
            let (connected, lost) = self.connect(ctx).await;
            if ctx.err().is_some() {
                return;
            }
            if connected >= LAST_RETRY {
                wait = FIRST_RETRY;
            }
            let after = duration_string(wait);
            self.cfg.home.logf(&format!(
                "cloudlink: lost the Cloud Relay ({lost}); reconnecting in {after}"
            ));
            self.set_status(State::Connecting, lost).await;
            if ctx.wait(tokio::time::sleep(wait)).await.is_err() {
                return;
            }
            wait = (wait * 2).min(LAST_RETRY);
        }
    }

    async fn client(&self) -> Result<&Client, String> {
        let made = || http::client(Proxies::of_environment());
        self.client.get_or_try_init(made).await
    }

    async fn registered(&self, ctx: &CancelCtx, client: &Client) -> Result<String, DialError> {
        let Config {
            cloud_url,
            identity,
            home_name,
            ..
        } = &self.cfg;
        let registering = register(client, cloud_url, identity, home_name);
        let id = self.in_time(ctx, registering).await??;
        identity.save_home_id(&id).await?;
        Ok(id)
    }

    async fn in_time<T>(
        &self,
        ctx: &CancelCtx,
        work: impl Future<Output = T>,
    ) -> Result<T, String> {
        ctx.wait(work).await.map_err(|ended| match ended {
            CtxError::DeadlineExceeded => format!(
                "the Cloud Relay at {} did not answer within {}",
                self.cfg.cloud_url,
                duration_string(CONNECT_WITHIN)
            ),
            ended => ended.to_string(),
        })
    }

    /// The connection, and whether it carries silent pushes.
    async fn dial(&self, ctx: &CancelCtx) -> Result<(Socket, bool), String> {
        let (ctx, _guard) = ctx.with_timeout(CONNECT_WITHIN);
        let client = self.client().await?;
        let dialed = async {
            let mut home_id = self.cfg.identity.home_id().await;
            if home_id.is_empty() {
                home_id = self.registered(&ctx, client).await?;
            }
            let Config {
                cloud_url,
                identity,
                ..
            } = &self.cfg;
            let first = dial_home(client, cloud_url, identity, &home_id);
            match self.in_time(&ctx, first).await? {
                Err(DialError::UnknownHome) => {
                    home_id = self.registered(&ctx, client).await?;
                    let again = dial_home(client, cloud_url, identity, &home_id);
                    self.in_time(&ctx, again).await?
                }
                dialed => dialed,
            }
        };
        let socket = dialed.await.map_err(|err| match err {
            DialError::UnknownHome => "the Cloud does not know this home".into(),
            DialError::Failed(why) => why,
        })?;
        let version = fetch_push_silent(client, &self.cfg.cloud_url);
        let push_silent = match self.in_time(&ctx, version).await {
            Ok(Ok(push_silent)) => push_silent,
            Ok(Err(err)) | Err(err) => {
                self.cfg.home.logf(&format!(
                    "cloudlink: reading Cloud Relay version (silent pushes disabled): {err}"
                ));
                false
            }
        };
        Ok((socket, push_silent))
    }

    /// Serves one connection. Answers how long it lasted and why it ended.
    async fn connect(self: &Arc<Self>, ctx: &CancelCtx) -> (Duration, String) {
        let (socket, push_silent) = match self.dial(ctx).await {
            Err(err) => return (Duration::ZERO, err),
            Ok(dialed) => dialed,
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "it measures how long a socket lasted"
        )]
        let began = Instant::now();
        let (ctx, _guard) = ctx.with_cancel();
        let (session, incoming) = Session::new(self.clone(), socket, push_silent, ctx);
        self.held.lock().session = Some(session.clone());
        let lost = match session.send_allowlist().await {
            Err(err) => err,
            Ok(()) => {
                self.set_status(State::Connected, String::new()).await;
                self.announce_connect();
                session.serve(incoming).await
            }
        };
        self.held.lock().session = None;
        session.end().await;
        (began.elapsed(), lost)
    }
}
