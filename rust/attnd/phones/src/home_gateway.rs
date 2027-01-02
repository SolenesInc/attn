//! The Home Gateway: what a paired phone sees of its profile, kept current while it is connected.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

use attn_foundation::protocol::{AGENT_SHELL, FRAME_PART};
use attn_foundation::setting::{BOARD_ENABLED, GARDEN_TENDER_RESUME, PHONE_ACCESS_ENABLED};
use attn_foundation::who::Actor;
use attn_garden::crew::Member;
use attn_garden::garden;
use attn_harness::attention::excluded;
use attn_harness::harness::Kind;
use attn_links::homegateway::*;
use attn_modules::modules::RESERVED_NAME;
use attn_network::cloudlink::{Phone, Stream};
use attn_protocol::go_values::{CREW_KEY_REF_PREFIX, MAX_SOCKET_FRAME_BYTES};
use attn_protocol::{
    ClosedDispatcher, LaunchStep, QueueOrder, Session, SessionDelegationRole, SessionID,
};
use attn_rt::bus::Event;
use attn_rt::golang::{parse_rfc3339, quote, tolerant_json};
use attn_rt::keyed::KeyedOrder;
use attn_rt::{CancelCtx, docstore, files};
use attn_store::{PhonePushBell, effective_phone_push_bell};
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use parking_lot::Mutex;
use serde::Deserialize;
use tokio::sync::{Notify, mpsc, oneshot};

use crate::home_gateway_cards::HeldCard;
use crate::phone_push_rules::home_gateway_push_rules;
use crate::prelude::*;
use attnd_base::asks::reading::some_text;
use attnd_base::crew::crew_start::CrewStartRequest;
use attnd_base::crew::members::CrewAsker;
use attnd_base::daemon::facts::{
    ARTIFACT_CHANGED, ASK_AMENDED, ASK_CLOSED, ASK_COMMAND_ENDED, ASK_OPENED, ASK_PASSED,
    AUTOMATION_CHANGED, BOT_CHANGED, CREW_BOUND, CREW_REGISTERED, CREW_RELEASED, CREW_UPDATED,
    OUTPOST_CHANGED, PHONES_CHANGED, PLUGIN_DISCONNECTED, PLUGIN_DRIVER_REGISTERED,
    PROFILE_ARRANGEMENT_CHANGED, PROFILE_RENAMED, SEED_WAIT_VIEW_CHANGED, SESSION_CLOSED,
    SESSION_LAUNCH_CHANGED, SESSION_REGISTERED, SESSION_REREGISTERED, SESSION_RESPAWNED,
    SESSION_STATE_CHANGED, SESSION_TERMINATED, SESSION_TITLE_CHANGED, SESSION_UNREGISTERED,
    SETTING_CHANGED,
};
use attnd_base::daemon::home_name::home_display_name;
use attnd_base::daemon::websocket::next_client_id;
use attnd_base::garden::push::{is_beds_fact, is_seeds_fact};
use attnd_base::phones::home_gateway_commands::{
    crew_start_unread, read_address, sessions_closed_unread,
};
use attnd_base::repositories::ws_pr::{AUTHOR_MUTE_CHANGED, REPO_MUTE_CHANGED};
use attnd_base::sessions::launch_request::name_after_repository;
use attnd_base::sessions::session_resolve::NotOneSession;
use attnd_macros::methods;
use attnd_state::agents::chat_watch::ChatWatches;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::desktops_files::home_gateway_files::PhoneFiles;
use attnd_state::phones::home_gateway::{HomeGatewayConns, HomeGatewayPhone, PhoneConn};
use attnd_state::phones::home_gateway_cards::{CardResult, PhoneCards};
use attnd_state::phones::home_gateway_chat::PhoneQueue;
use attnd_state::phones::home_gateway_surfaces::SurfaceResult;
use attnd_state::phones::home_gateway_terminal::PhoneTerminals;
use attnd_state::phones::home_gateway_watches::PhoneWatches;

const LAUNCH_API: i64 = 11;

pub const WAIT_API: i64 = 12;

pub const ASK_CONDITIONAL_API: i64 = 15;

pub const PUSH_BELL_API: i64 = 16;

/// The first phone api whose app handles a silent clear push and reads `turn_owed`.
pub const PUSH_CLEAR_API: i64 = 17;

const PUSH_RULES_API: i64 = 24;

pub const ATTN_DOC_API: i64 = 26;

const CHAT_API: i64 = 34;

const MENTIONS_API: i64 = 37;

pub const CHAT_DRAFTS_API: i64 = 38;

const BOT_ROWS_API: i64 = 50;

pub const BOTS_API: i64 = 52;

pub const BOT_DETAILS_API: i64 = 53;

/// The first phone api whose app draws a module that needs module API 2.
pub const MODULE_API_2_API: i64 = 55;

/// The first phone api whose app draws a module that needs module API 3.
pub const MODULE_API_3_API: i64 = 62;

/// The first phone api whose app draws a module that needs module API 4.
pub const MODULE_API_4_API: i64 = 64;

/// The first phone api whose app draws a module that needs module API 5.
pub const MODULE_API_5_API: i64 = 68;

/// The first phone api whose app draws a module that needs module API 6.
pub const MODULE_API_6_API: i64 = 71;

pub const BOARD_API: i64 = 56;

pub const FAILURE_API: i64 = 58;

pub const AGENT_LOGO_API: i64 = 59;
/// The first api whose phone shows the queue with its asks.
const QUEUE_API: i64 = 65;

const QUEUE_ORDER_API: i64 = 66;
const QUEUE_FOLD_API: i64 = 67;

const SESSION_RENAMED: &str = "session.renamed";

const SESSION_RECONCILED: &str = "session.reconciled";

const WORKTREE_SESSIONS_REMOVED: &str = "worktree.sessions.removed";

const WORKTREE_CREATED: &str = "worktree.created";

const WORKTREE_DELETED: &str = "worktree.deleted";

const CONVERSATION_KEPT_CHANGED: &str = "conversation.kept.changed";

const SEED_AUTHORIZATION_TYPED: &str = "seed_authorization.typed";

const INBOX_RING_RETURNED: &str = "inbox.ring_returned";

const SEED_BODY_EDITED: &str = "garden.seed.body.edited";

const SEED_PLANTED: &str = "garden.seed.planted";

const OF_STATE: [&str; 28] = [
    SESSION_REGISTERED,
    SESSION_REREGISTERED,
    SESSION_STATE_CHANGED,
    SESSION_LAUNCH_CHANGED,
    SESSION_TITLE_CHANGED,
    SESSION_RENAMED,
    SESSION_UNREGISTERED,
    SESSION_CLOSED,
    SESSION_TERMINATED,
    SESSION_RECONCILED,
    WORKTREE_SESSIONS_REMOVED,
    OUTPOST_CHANGED,
    PLUGIN_DRIVER_REGISTERED,
    PLUGIN_DISCONNECTED,
    PROFILE_ARRANGEMENT_CHANGED,
    PROFILE_RENAMED,
    SETTING_CHANGED,
    ASK_OPENED,
    ASK_PASSED,
    ASK_AMENDED,
    ASK_CLOSED,
    ASK_COMMAND_ENDED,
    CREW_REGISTERED,
    CREW_BOUND,
    CREW_RELEASED,
    CREW_UPDATED,
    BOT_CHANGED,
    PHONES_CHANGED,
];

/// Whether a card reads attn's own data anew after the event.
fn changes_attn_data(name: &str) -> bool {
    const FAMILIES: [&str; 5] = ["session.", "pr.", "notification.", "ask.", "crew."];
    const EVENTS: [&str; 9] = [
        PROFILE_ARRANGEMENT_CHANGED,
        REPO_MUTE_CHANGED,
        AUTHOR_MUTE_CHANGED,
        OUTPOST_CHANGED,
        SETTING_CHANGED,
        AUTOMATION_CHANGED,
        PHONES_CHANGED,
        BOT_CHANGED,
        SEED_WAIT_VIEW_CHANGED,
    ];
    EVENTS.contains(&name) || FAMILIES.iter().any(|family| name.starts_with(family))
}

#[methods]
impl HomeGatewayPhone {
    pub fn paired(&self) -> Phone {
        Phone {
            id: self.id.clone(),
            profile_id: self.profile_id.clone(),
        }
    }
}

/// What the phone was sent last, so that only a change is sent again.
#[derive(Default)]
pub struct Sent {
    sessions: Option<HomeGatewaySessions>,
    push_prefs: Option<HomeGatewayPushPrefs>,
    pub ask_ids: Option<Vec<String>>,
    pub asks: HashMap<String, Vec<u8>>,
    pub seed_ids: Option<Vec<String>>,
    pub seeds: HashMap<String, HomeGatewaySeed>,
    pub cards: HashMap<String, HeldCard>,
}

#[methods]
impl HomeGatewayConns {
    fn add(&self, conn: Arc<PhoneConn>) {
        self.0.lock().push(conn);
    }

    fn remove(&self, conn: &Arc<PhoneConn>) {
        self.0.lock().retain(|held| !Arc::ptr_eq(held, conn));
    }

    fn has_conns(&self) -> bool {
        !self.0.lock().is_empty()
    }

    fn signal(&self, signal: impl Fn(&PhoneConn)) {
        for conn in self.0.lock().iter() {
            signal(conn);
        }
    }

    pub fn nudge(&self) {
        self.signal(|conn| conn.changed.notify_one());
    }

    fn nudge_garden(&self) {
        self.signal(|conn| conn.garden_changed.notify_one());
    }

    fn seed_changed(&self, seed: &str) {
        self.signal(|conn| {
            conn.changed_seeds.lock().insert(seed.into());
            conn.seeds_changed.notify_one();
        });
    }

    fn artifact_changed(&self, artifact: &str) {
        self.signal(|conn| conn.artifacts.note_changed(artifact));
    }

    pub fn surface_changed(&self, surface: &str) {
        self.signal(|conn| conn.surfaces.note_changed(surface));
    }

    pub fn card_changed(&self, module: &str) {
        self.signal(|conn| conn.cards.changes.note_changed(module));
    }

    pub fn every_card_changed(&self) {
        self.signal(|conn| conn.cards.changes.note_every_changed());
    }

    pub fn draft_changed(&self, profile: &str, session: &str) {
        self.signal(|conn| {
            if conn.phone.profile_id == profile {
                conn.changed_drafts.lock().insert(session.into());
                conn.drafts_changed.notify_one();
            }
        });
    }
}

#[methods]
impl PhoneConn {
    fn new(
        ctx: CancelCtx,
        phone: HomeGatewayPhone,
        stream: Stream,
        surface_results: mpsc::UnboundedSender<SurfaceResult>,
        card_results: mpsc::UnboundedSender<CardResult>,
    ) -> PhoneConn {
        PhoneConn {
            ctx,
            files: PhoneFiles::default(),
            id: next_client_id(),
            terminals: PhoneTerminals::default(),
            order: KeyedOrder::default(),
            chats: ChatWatches::default(),
            chat_queue: PhoneQueue::default(),
            artifacts: PhoneWatches::default(),
            surfaces: PhoneWatches::default(),
            surface_results,
            cards: PhoneCards::default(),
            card_results,
            phone,
            caller: Actor::USER,
            stream,
            sending: tokio::sync::Mutex::default(),
            api: OnceLock::new(),
            changed: Notify::new(),
            garden_changed: Notify::new(),
            seeds_changed: Notify::new(),
            changed_seeds: Mutex::default(),
            drafts_changed: Notify::new(),
            changed_drafts: Mutex::default(),
            pinged: Notify::new(),
        }
    }

    pub fn take_changed_seeds(&self) -> BTreeSet<String> {
        std::mem::take(&mut *self.changed_seeds.lock())
    }

    pub fn take_changed_drafts(&self) -> BTreeSet<String> {
        std::mem::take(&mut *self.changed_drafts.lock())
    }

    /// None when nobody wants the message any more once its turn has come.
    pub async fn send_frame_if(
        &self,
        message: &[u8],
        wanted: impl Fn() -> bool,
    ) -> Option<Result<(), String>> {
        let _sending = self.sending.lock().await;
        if !wanted() {
            return None;
        }
        Some(self.send_parts(message).await)
    }

    async fn refuse(&self, message: &str) -> Result<(), String> {
        self.send(&HomeGatewayRefused {
            message: message.into(),
            ..HomeGatewayRefused::new()
        })
        .await?;
        let phone = &self.phone.id;
        Err(format!("the Home Gateway refused phone {phone}: {message}"))
    }
}

/// Puts the parts of a message together. None while parts are missing.
fn join(parts: &mut Vec<u8>, frame: Vec<u8>) -> Result<Option<Vec<u8>>, String> {
    let (last, part) = match frame[..] {
        [FRAME_PART, last @ (0 | 1), ref part @ ..] => (last, part),
        [FRAME_PART, ..] => return Err("this phone sent a malformed part of a message".into()),
        _ => return Ok(Some(frame)),
    };
    if parts.len() + part.len() > MAX_SOCKET_FRAME_BYTES as usize {
        let limit = MAX_SOCKET_FRAME_BYTES >> 20;
        return Err(format!("this phone sent a message larger than {limit} MiB"));
    }
    parts.extend_from_slice(part);
    Ok((last == 1).then(|| std::mem::take(parts)))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Heading {
    cmd: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct InboxRingReturned {
    authorized_seeds: Option<Vec<String>>,
}

pub fn register(f: &mut Features) {
    f.reactions.on(["*"], |d, event| async move {
        d.home_gateway_fact(&event).await;
    });
    f.gateway(
        "crew_start",
        crew_start_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewayCrewStart", async move {
                d.home_gateway_crew_start(&conn, asked).await;
            });
            Ok(())
        },
    );
    f.gateway(
        "sessions_closed",
        sessions_closed_unread,
        |d, conn, asked| async move { d.home_gateway_sessions_closed(&conn, asked).await },
    );
}

fn state_of(state: &attn_protocol::SessionState) -> &'static str {
    match state {
        attn_protocol::SessionState::Working => HOME_GATEWAY_SESSION_STATE_WORKING,
        attn_protocol::SessionState::WaitingInput => HOME_GATEWAY_SESSION_STATE_WAITING,
        attn_protocol::SessionState::PendingApproval => HOME_GATEWAY_SESSION_STATE_NEEDS_APPROVAL,
        attn_protocol::SessionState::Idle => HOME_GATEWAY_SESSION_STATE_IDLE,
        attn_protocol::SessionState::Scheduled => HOME_GATEWAY_SESSION_STATE_SCHEDULED,
        attn_protocol::SessionState::Launching => HOME_GATEWAY_SESSION_STATE_LAUNCHING,
        attn_protocol::SessionState::Recoverable => HOME_GATEWAY_SESSION_STATE_RECOVERABLE,
        attn_protocol::SessionState::Unknown | attn_protocol::SessionState::Unrecognized(_) => {
            HOME_GATEWAY_SESSION_STATE_UNKNOWN
        }
    }
}

fn launch_of(steps: &[LaunchStep]) -> Option<HomeGatewayLaunch> {
    let step = steps
        .iter()
        .find(|step| step.state != attn_protocol::LaunchStepState::Done)?;
    Some(HomeGatewayLaunch {
        step: step.label.clone(),
        error: step.error.clone(),
    })
}

fn closed_dispatcher_of(closed: ClosedDispatcher) -> HomeGatewayClosedDispatcher {
    HomeGatewayClosedDispatcher {
        id: closed.entry.id.into_inner(),
        title: closed.entry.label,
        agent: closed.entry.agent,
        delegation_role: closed.delegation_role.map(role_of),
        dispatcher_session_id: closed.dispatcher_session_id.map(SessionID::into_inner),
    }
}

fn order_of(order: QueueOrder) -> HomeGatewayQueueOrder {
    let places = order.places.into_iter().map(|place| HomeGatewayQueuePlace {
        session_id: place.session_id.map(SessionID::into_inner),
        ask_id: place.ask_id,
        next: place.next,
    });
    HomeGatewayQueueOrder {
        revision: order.revision,
        places: places.collect(),
    }
}

fn role_of(role: SessionDelegationRole) -> HomeGatewayDelegationRole {
    HomeGatewayDelegationRole {
        name: role.name,
        icon: role.icon,
        builtin: role.builtin.map(|b| b.as_str().to_owned()),
    }
}

fn bell_of(bell: PhonePushBell) -> HomeGatewayPushBell {
    let scope = match bell.device_id.is_empty() {
        true => HOME_GATEWAY_PUSH_BELL_SCOPE_SESSION,
        false => HOME_GATEWAY_PUSH_BELL_SCOPE_PHONE,
    };
    HomeGatewayPushBell {
        level: bell.level,
        scope: scope.into(),
        until: bell.until.map(Into::into),
    }
}

fn turn_owed(session: &Session) -> bool {
    session.turn_opened_at.is_some() && !excluded(session.agent == AGENT_SHELL)
}

fn icon_png(member: &Member) -> Option<String> {
    let png = &member.icon_png.0;
    (!png.is_empty()).then(|| BASE64_STANDARD.encode(png))
}

#[derive(Default)]
pub struct Roster {
    by_session: HashMap<String, Member>,
    between_sessions: Vec<HomeGatewayCrewMemberBetweenSessions>,
}

#[methods]
impl Daemon {
    pub fn phone_access_enabled(&self) -> bool {
        self.on(&PHONE_ACCESS_ENABLED)
    }

    async fn home_gateway_fact(self: &Arc<Self>, event: &Event) {
        let conns = &self.phones.conns;
        if !conns.has_conns() {
            return;
        }
        let name = &event.name[..];
        if OF_STATE.contains(&name) || self.may_strand_shown_asks(event).await {
            conns.nudge();
        }
        if name.starts_with("garden.seed.") && ![SEED_BODY_EDITED, SEED_PLANTED].contains(&name) {
            conns.seed_changed(&event.subject);
        }
        if name == docstore::CHANGED {
            let bodies = format!("{}/{}/", garden::NAMESPACE, garden::COLLECTION_SEED_BODIES);
            if let Some(seed) = event.subject.strip_prefix(&bodies)
                && !seed.is_empty()
            {
                conns.seed_changed(seed);
            }
        }
        let is_garden = name == docstore::CHANGED
            && (is_seeds_fact(&event.subject) || is_beds_fact(&event.subject));
        if is_garden || changes_attn_data(name) {
            conns.card_changed(RESERVED_NAME);
        }
        if name == ARTIFACT_CHANGED {
            conns.artifact_changed(&event.subject);
        }
        if self.home_gateway_garden_changed(event).await {
            conns.nudge_garden();
        }
    }

    async fn home_gateway_garden_changed(&self, event: &Event) -> bool {
        match &event.name[..] {
            SESSION_REGISTERED
            | SESSION_UNREGISTERED
            | SESSION_RESPAWNED
            | CONVERSATION_KEPT_CHANGED
            | SEED_AUTHORIZATION_TYPED => true,
            docstore::CHANGED | docstore::COLLECTION_REMOVED | docstore::COLLECTION_REDECLARED => {
                is_seeds_fact(&event.subject) || is_beds_fact(&event.subject)
            }
            SETTING_CHANGED if event.subject == GARDEN_TENDER_RESUME.key => {
                self.any_open_seed_wait().await
            }
            OUTPOST_CHANGED | WORKTREE_CREATED | WORKTREE_DELETED | CREW_UPDATED => {
                self.any_open_seed_wait().await
            }
            SEED_WAIT_VIEW_CHANGED => self.seed_wait_open(&event.subject).await,
            INBOX_RING_RETURNED => {
                let returned: Option<InboxRingReturned> = self.decode_fact(event);
                let seeds = returned.and_then(|returned| returned.authorized_seeds);
                seeds.is_some_and(|seeds| !seeds.is_empty())
            }
            _ => false,
        }
    }

    /// Serves a phone until it leaves or the daemon stops, and answers why it ended.
    pub async fn serve_home_gateway(
        self: &Arc<Self>,
        phone: HomeGatewayPhone,
        stream: Stream,
    ) -> String {
        let (surface_results, surfaces) = mpsc::unbounded_channel();
        let (card_results, cards) = mpsc::unbounded_channel();
        let (ctx, _leaving) = self.life.ctx().with_cancel();
        let conn = PhoneConn::new(ctx, phone, stream, surface_results, card_results);
        let conn = Arc::new(conn);
        let Some(_held) = self.life.hold("home-gateway") else {
            conn.stream.close().await;
            return attnd_state::daemon::STOPPING.into();
        };
        let closing_at_stop = async {
            self.life.done().cancelled().await;
            conn.stream.close().await;
            std::future::pending().await
        };
        self.phones.conns.add(conn.clone());
        let ended = tokio::select! {
            ended = self.serve_phone(&conn, surfaces, cards) => ended,
            ended = closing_at_stop => ended,
        };
        conn.chats.leave();
        self.detach_phone_terminals(&conn).await;
        self.phones.conns.remove(&conn);
        conn.stream.close().await;
        ended.err().unwrap_or_default()
    }

    async fn serve_phone(
        self: &Arc<Self>,
        conn: &Arc<PhoneConn>,
        mut surface_results: mpsc::UnboundedReceiver<SurfaceResult>,
        mut card_results: mpsc::UnboundedReceiver<CardResult>,
    ) -> Result<(), String> {
        let mut sent = Sent::default();
        self.home_gateway_welcome(conn, &mut sent).await?;
        let queued = conn.clone();
        let sending = async move { queued.send_queued().await };
        if !self.life.go("homeGatewaySendQueued", sending) {
            return Err(attnd_state::daemon::STOPPING.into());
        }
        let (tell_ended, mut ended) = oneshot::channel();
        let receiving = {
            let (d, conn) = (self.clone(), conn.clone());
            async move {
                let _ = tell_ended.send(d.home_gateway_receive(&conn).await);
            }
        };
        if !self.life.go("homeGatewayReceive", receiving) {
            return Err(attnd_state::daemon::STOPPING.into());
        }
        let mut received = false;
        let left = loop {
            let served = tokio::select! {
                () = conn.changed.notified() => self.send_if_on(conn, async {
                    self.resume_awaiting_phone_terminals(conn);
                    self.home_gateway_send_state(conn, &mut sent).await
                }).await,
                () = conn.garden_changed.notified() => self.send_if_on(conn, async {
                    self.home_gateway_send_garden(conn, &mut sent).await
                }).await,
                () = conn.seeds_changed.notified() => self.send_if_on(conn, async {
                    self.home_gateway_send_seed_changes(conn).await
                }).await,
                () = conn.drafts_changed.notified() => self.home_gateway_send_draft_changes(conn).await,
                () = conn.artifacts.pending.notified() => self.home_gateway_send_artifact_changes(conn).await,
                () = conn.surfaces.pending.notified() => self.home_gateway_send_surface_changes(conn).await,
                Some(result) = surface_results.recv() => {
                    self.home_gateway_send_surface_changes_then_result(conn, &result).await
                }
                () = conn.cards.changes.pending.notified() => {
                    self.home_gateway_send_card_changes(conn, &mut sent).await
                }
                Some(result) = card_results.recv() => {
                    self.home_gateway_send_card_changes_then_result(conn, &mut sent, &result).await
                }
                () = conn.pinged.notified() => conn.send(&HomeGatewayPong::new()).await,
                () = conn.chat_queue.behind.notified() => Err("the phone stopped reading".into()),
                left = &mut ended => {
                    received = true;
                    break left.unwrap_or_else(|_| Err(attnd_state::daemon::STOPPING.into()));
                }
            };
            if let Err(err) = served {
                break Err(err);
            }
        };
        conn.stream.close().await;
        if !received {
            let _ = ended.await;
        }
        left
    }

    async fn send_if_on(
        &self,
        conn: &PhoneConn,
        send: impl Future<Output = Result<(), String>>,
    ) -> Result<(), String> {
        if !self.phone_access_enabled() {
            return conn.refuse(&PHONE_ACCESS_ENABLED.refusal()).await;
        }
        send.await
    }

    async fn home_gateway_welcome(
        self: &Arc<Self>,
        conn: &PhoneConn,
        sent: &mut Sent,
    ) -> Result<(), String> {
        let frame = conn.stream.recv().await.ok_or("EOF")?;
        let hello: Result<HomeGatewayHello, _> = serde_json::from_str(&tolerant_json(&frame));
        let Some(hello) = hello.ok().filter(|hello| hello.cmd == "hello") else {
            return conn.refuse("the first message must be hello").await;
        };
        if !self.phone_access_enabled() {
            return conn.refuse(&PHONE_ACCESS_ENABLED.refusal()).await;
        }
        tokio::select! {
            () = self.terminals_made_ready() => {}
            () = self.life.done().cancelled() => return Err(attnd_state::daemon::STOPPING.into()),
        }
        if hello.api < OLDEST_API_VERSION {
            let api = hello.api;
            let refusal = format!(
                "this phone speaks api {api} and this home serves api {OLDEST_API_VERSION} to {API_VERSION}; update the attn phone app"
            );
            return conn.refuse(&refusal).await;
        }
        let phone = &conn.phone;
        let profile = self.store.get_profile(&phone.profile_id).await;
        let Some(profile) = profile.ok().filter(|profile| !profile.deleted()) else {
            let gone = &phone.profile_id;
            let refusal = format!("profile {gone} is gone from this home; pair the phone again");
            return conn.refuse(&refusal).await;
        };
        let api = hello.api.min(API_VERSION);
        let _ = conn.api.set(api);
        let recorded = self
            .store
            .set_phone_pairing_api(&phone.id, &phone.profile_id, api);
        if let Err(err) = recorded.await {
            let id = &phone.id;
            self.logf(&format!("Home Gateway: recording phone {id}'s api: {err}"));
        }
        if api >= PUSH_BELL_API {
            sent.push_prefs = self.home_gateway_push_prefs(phone, api).await;
        }
        conn.send(&HomeGatewayWelcome {
            api,
            home_name: files::outside(|_| home_display_name()).await,
            profile: HomeGatewayProfile {
                id: profile.id.into_inner(),
                name: profile.name,
            },
            push_key: Some(HomeGatewayPushKey {
                id: BASE64_URL_SAFE_NO_PAD.encode(&phone.push_key.id),
                key: BASE64_URL_SAFE_NO_PAD.encode(&phone.push_key.key),
            }),
            push_prefs: sent.push_prefs.clone(),
            ..HomeGatewayWelcome::new()
        })
        .await?;
        self.home_gateway_send_state(conn, sent).await?;
        self.home_gateway_send_drafts(conn).await?;
        self.home_gateway_send_garden(conn, sent).await
    }

    async fn home_gateway_send_state(
        &self,
        conn: &PhoneConn,
        sent: &mut Sent,
    ) -> Result<(), String> {
        self.home_gateway_send_sessions(conn, sent).await?;
        self.home_gateway_send_asks(conn, sent).await?;
        self.home_gateway_send_push_prefs(conn, sent).await
    }

    async fn home_gateway_push_prefs(
        &self,
        phone: &HomeGatewayPhone,
        api: i64,
    ) -> Option<HomeGatewayPushPrefs> {
        let now = self.clock.now();
        let store = self.store.for_profile(&phone.profile_id);
        let pairings = store.active_phone_pairings(now);
        let pairings = pairings.await.unwrap_or_else(|err| {
            let id = &phone.id;
            self.logf(&format!(
                "Home Gateway: reading push prefs for phone {id}: {err}"
            ));
            Vec::new()
        });
        let pairing = pairings.into_iter().find(|of| of.phone_id == phone.id)?;
        let rules = match api >= PUSH_RULES_API {
            true => Some(self.phone_push_rules(&phone.profile_id).await),
            false => None,
        };
        let paused_until = pairing.push_paused_until.filter(|_| pairing.push_paused);
        Some(HomeGatewayPushPrefs {
            default_level: pairing.push_default,
            paused: pairing.push_paused.then_some(true),
            paused_until: paused_until.map(Into::into),
            rules: rules.as_ref().map(home_gateway_push_rules),
        })
    }

    async fn home_gateway_send_push_prefs(
        &self,
        conn: &PhoneConn,
        sent: &mut Sent,
    ) -> Result<(), String> {
        if conn.api() < PUSH_BELL_API {
            return Ok(());
        }
        let prefs = self.home_gateway_push_prefs(&conn.phone, conn.api()).await;
        let Some(prefs) = prefs.filter(|prefs| sent.push_prefs.as_ref() != Some(prefs)) else {
            return Ok(());
        };
        conn.send(&HomeGatewayPushPrefsEvent {
            push_prefs: prefs.clone(),
            ..HomeGatewayPushPrefsEvent::new()
        })
        .await?;
        sent.push_prefs = Some(prefs);
        Ok(())
    }

    async fn home_gateway_receive(self: &Arc<Self>, conn: &Arc<PhoneConn>) -> Result<(), String> {
        let mut parts = Vec::new();
        let mut unsent = None;
        while let Some(frame) = conn.stream.recv().await {
            let frame = match join(&mut parts, frame) {
                Ok(Some(frame)) => frame,
                Ok(None) => continue,
                Err(why) => return conn.refuse(&why).await,
            };
            if let Err(why) = self.home_gateway_serve_message(conn, &frame).await {
                unsent.get_or_insert(why);
                conn.stream.close().await;
            }
        }
        Err(unsent.unwrap_or_else(|| "EOF".into()))
    }

    /// Fails when the phone cannot be answered.
    async fn home_gateway_serve_message(
        self: &Arc<Self>,
        conn: &Arc<PhoneConn>,
        frame: &[u8],
    ) -> Result<(), String> {
        let heading: Heading = serde_json::from_str(&tolerant_json(frame)).unwrap_or_default();
        let cmd = &heading.cmd[..];
        if cmd == "ping" {
            conn.pinged.notify_one();
            return Ok(());
        }
        if let Some(serve) = self.features.gateway.get(cmd) {
            return serve(self.clone(), conn.clone(), frame).await;
        }
        let (id, named) = (&conn.phone.id, quote(cmd));
        self.logf(&format!(
            "Home Gateway: phone {id} sent {named}, which this home does not serve"
        ));
        let request_id = read_address(frame).request_id.0;
        if request_id.is_empty() {
            return Ok(());
        }
        conn.send(&HomeGatewayUnserved {
            request_id,
            cmd: cmd.into(),
            ..HomeGatewayUnserved::new()
        })
        .await
    }

    async fn home_gateway_send_sessions(
        &self,
        conn: &PhoneConn,
        sent: &mut Sent,
    ) -> Result<(), String> {
        let sessions = self.home_gateway_sessions(&conn.phone, conn.api()).await;
        if sent.sessions.as_ref() == Some(&sessions) {
            return Ok(());
        }
        conn.send(&sessions).await?;
        sent.sessions = Some(sessions);
        Ok(())
    }

    async fn home_gateway_sessions(
        &self,
        phone: &HomeGatewayPhone,
        api: i64,
    ) -> HomeGatewaySessions {
        let profile = &phone.profile_id;
        let mut roster = self.home_gateway_roster(profile).await;
        let chief = self.chief_of_profile(profile).await;
        let mut launches = self.store.session_launches().await;
        let mut roles = self
            .store
            .session_delegation_roles()
            .await
            .unwrap_or_else(|err| {
                self.logf(&format!("session delegation roles: {err}"));
                HashMap::new()
            });
        let mut bots = self.bots_by_session().await;
        let mut running = self.running_for_bots(profile).await;
        let store = self.store.for_profile(profile);
        let mut bells: HashMap<String, Vec<PhonePushBell>> = HashMap::new();
        if api >= PUSH_BELL_API {
            let live = store.live_phone_push_bells(self.clock.now());
            let live = live.await.unwrap_or_else(|err| {
                self.logf(&format!(
                    "Home Gateway: reading push bells for profile {profile}: {err}"
                ));
                Vec::new()
            });
            for bell in live {
                bells.entry(bell.session_id.clone()).or_default().push(bell);
            }
        }
        let queue_holds_asks = api >= QUEUE_API && self.queue_holds_asks();
        let mut queue = match queue_holds_asks {
            true => self.home_gateway_queue(profile).await,
            false => HashMap::new(),
        };
        let queue_order = match queue_holds_asks && api >= QUEUE_ORDER_API {
            true => self.queue_order(profile).await.map(order_of),
            false => None,
        };
        let folds = queue_order.is_some() && api >= QUEUE_FOLD_API;
        let queue_fold = folds && self.queue_folds(profile).await;
        let mut open = store.sessions("").await;
        if api >= QUEUE_ORDER_API {
            self.show_dispatches_without_waits(&mut open).await;
        }
        let mut sessions = Vec::new();
        let mut for_bots = Vec::new();
        for mut session in open {
            if self.terminals.held_in_place_of_panes(session.id.as_str()) {
                continue;
            }
            let runs_routine = self.keeps_routine_chat(session.id.as_str()).await;
            let worker_of = match runs_routine || !self.bots_on() {
                true => None,
                false => self
                    .bot_of_worker(session.id.as_str())
                    .await
                    .map(|bot| bot.id),
            };
            let works_for_bot = runs_routine || worker_of.is_some();
            if works_for_bot && api < BOT_DETAILS_API {
                continue;
            }
            self.decorate_session_with_monitor_state(&mut session);
            let id = session.id.as_str();
            let state = state_of(&session.state);
            let launch = launches.remove(id);
            name_after_repository(&mut session, launch.as_ref());
            let waits = [
                HOME_GATEWAY_SESSION_STATE_WAITING,
                HOME_GATEWAY_SESSION_STATE_NEEDS_APPROVAL,
            ];
            let since = parse_rfc3339(&session.state_since).filter(|_| waits.contains(&state));
            let title = self.phone_session_title(&mut session);
            let id = session.id.as_str();
            let terminal = self.primary_terminal(id).await;
            let mut out = HomeGatewaySession {
                id: id.into(),
                title,
                agent: session.agent.clone(),
                state: state.into(),
                terminal_id: some_text(terminal.as_str()).filter(|_| launch.is_none()),
                waiting_since: since.map(Into::into),
                chief: (chief.as_ref().map(|id| id.as_str()) == Some(id)).then_some(true),
                delegation_role: roles.remove(id).map(role_of),
                ..HomeGatewaySession::default()
            };
            if let Some(host) = session.host.as_deref().filter(|host| !host.is_empty()) {
                out.host = Some(self.outpost_name(host).await);
                out.offline = !self.outpost_is_connected(host).await;
            }
            if let Some(member) = roster.by_session.remove(id) {
                out.crew_member_icon = some_text(&member.icon);
                out.crew_member_icon_png = icon_png(&member);
                out.crew_member = Some(member.id);
                out.crew_member_name = Some(member.name);
            }
            if api >= LAUNCH_API {
                out.launch = launch.and_then(|launch| launch_of(&launch.steps));
            }
            if api >= CHAT_API {
                out.kind = Some(session.kind.as_str().to_owned());
                let harness = self.harnesses().harness_of(&session.agent);
                out.agent_name = some_text(&harness.display_name);
                if api >= AGENT_LOGO_API {
                    out.agent_logo = some_text(&harness.logo.hash());
                }
            }
            if api >= FAILURE_API {
                out.failure = session
                    .failure
                    .as_ref()
                    .map(|kind| kind.as_str().to_owned());
                out.pick_failure = session
                    .pick_failure
                    .as_ref()
                    .map(|kind| kind.as_str().to_owned());
            }
            let bot = bots.remove(id);
            if api >= BOT_ROWS_API
                && let Some(bot) = &bot
            {
                out.unread = Some(bot.unread).filter(|unread| *unread > 0);
                out.last_line_at = parse_rfc3339(&bot.last_line_at).map(Into::into);
            }
            if api >= BOTS_API
                && let Some(bot) = &bot
            {
                out.description = some_text(&bot.description);
                out.last_line = some_text(&bot.last_line);
                out.running = running.remove(&bot.id);
            }
            if api >= MENTIONS_API {
                out.bot = bot.map(|bot| bot.id);
            }
            if api >= PUSH_CLEAR_API && turn_owed(&session) {
                out.turn_owed = Some(true);
            }
            out.needs_you = queue.remove(id);
            if api >= QUEUE_ORDER_API {
                out.dispatcher_session_id = session
                    .dispatcher_session_id
                    .take()
                    .map(SessionID::into_inner);
                let closed = session.closed_dispatchers.take().unwrap_or_default();
                out.closed_dispatchers = closed.into_iter().map(closed_dispatcher_of).collect();
            }
            let kind = Kind::from_wire(&session.kind).unwrap_or(Kind::Terminal);
            let adapter = self.harnesses().adapter_of(&session.agent, kind);
            out.scroll_to_bottom = some_text(&adapter.facts().scroll_to_bottom);
            if let Some(bells) = bells.get(id) {
                out.push_bell = effective_phone_push_bell(bells, &phone.id).map(bell_of);
            }
            if works_for_bot {
                out.worker_of = worker_of;
                for_bots.push(out);
            } else {
                sessions.push(out);
            }
        }
        HomeGatewaySessions {
            sessions,
            for_bots,
            crew_between_sessions: roster.between_sessions,
            board: (api >= BOARD_API && self.on(&BOARD_ENABLED)).then_some(true),
            queue_holds_asks: queue_holds_asks.then_some(true),
            queue_order,
            queue_fold: queue_fold.then_some(true),
            ..HomeGatewaySessions::new()
        }
    }

    async fn home_gateway_sessions_closed(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewaySessionsClosed,
    ) -> Result<(), String> {
        let store = self.store.for_profile(&conn.phone.profile_id);
        let api = conn.api();
        let mut closed = Vec::new();
        let mut workers = Vec::new();
        let mut logos = Vec::new();
        for id in asked.ids {
            let entry = store.session_ledger_entry(&id).await;
            if let Some(entry) = entry.filter(|entry| entry.closed_at.is_some()) {
                if let Some(worker_seed) = self.seed_of_worker(&id).await {
                    workers.push(HomeGatewayClosedWorker {
                        id: id.clone(),
                        worker_seed,
                    });
                }
                if api >= AGENT_LOGO_API {
                    let hash = self.harnesses().harness_of(&entry.agent).logo.hash();
                    if !hash.is_empty() {
                        logos.push(HomeGatewayClosedLogo {
                            id: id.clone(),
                            agent_logo: hash,
                        });
                    }
                }
                closed.push(id);
            }
        }
        let mut resolved = Vec::new();
        let mut error = None;
        for r#ref in asked.refs {
            match self.resolve_session(&r#ref, &conn.phone.profile_id).await {
                Ok(found) => resolved.push(HomeGatewayResolvedRef {
                    r#ref,
                    session_id: found.id,
                }),
                Err(NotOneSession::Failed(err)) => error = Some(err.to_string()),
                Err(_) => {}
            }
        }
        conn.send(&HomeGatewaySessionsClosedResult {
            request_id: asked.request_id,
            resolved: error.is_none().then_some(resolved),
            error,
            closed,
            workers,
            logos,
            ..HomeGatewaySessionsClosedResult::new()
        })
        .await
    }

    async fn home_gateway_roster(&self, profile: &str) -> Roster {
        let members = match self.read_crew_members().await {
            Ok(roster) => roster.members,
            Err(err) => {
                if !attnd_base::crew::members::undeclared(&err) {
                    self.logf(&format!(
                        "Home Gateway: reading the crew of profile {profile}: {err}"
                    ));
                }
                return Roster::default();
            }
        };
        let mut roster = Roster::default();
        for member in members {
            if member.profile_id != profile {
                continue;
            }
            if self.crew_binding_live(&member).await {
                roster
                    .by_session
                    .insert(member.binding_session.to_string(), member);
                continue;
            }
            if member.retired {
                continue;
            }
            roster
                .between_sessions
                .push(HomeGatewayCrewMemberBetweenSessions {
                    crew_member_icon: some_text(&member.icon),
                    crew_member_icon_png: icon_png(&member),
                    chief: member.chief.then_some(true),
                    crew_member: member.id,
                    crew_member_name: member.name,
                });
        }
        roster
    }

    async fn any_open_seed_wait(&self) -> bool {
        self.store.any_open_seed_wait().await.unwrap_or_else(|err| {
            self.logf(&format!(
                "seed wait: look for open waits to refresh their wake checks: {err}"
            ));
            false
        })
    }

    async fn seed_wait_open(&self, seed: &str) -> bool {
        let row = self.store.seed_wait(seed).await.unwrap_or_else(|err| {
            self.logf(&format!(
                "seed wait: read the wait of {seed} to refresh the garden: {err}"
            ));
            None
        });
        row.is_some_and(|row| row.open())
    }

    async fn home_gateway_crew_start(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayCrewStart,
    ) {
        let asker = CrewAsker {
            profile: attn_protocol::ProfileRef::new(&conn.phone.profile_id),
            ..CrewAsker::default()
        };
        let request = CrewStartRequest {
            requested_by: self.phone_name(&conn.phone).await,
            ..CrewStartRequest::default()
        };
        let member = format!("{CREW_KEY_REF_PREFIX}{}", asked.crew_member);
        let started = self.crew_start_asked(&asker, &member, "", request).await;
        let answer = HomeGatewayCrewStartResult {
            request_id: asked.request_id,
            crew_member: asked.crew_member,
            error: started.err().map(|err| err.to_string()),
            ..HomeGatewayCrewStartResult::new()
        };
        if let Err(err) = conn.send(&answer).await {
            self.logf(&format!(
                "Home Gateway: answering the crew start of phone {}: {err}",
                conn.phone.id
            ));
        }
    }

    async fn phone_name(&self, phone: &HomeGatewayPhone) -> String {
        let pairings = self.store.for_profile(&phone.profile_id);
        let pairings = pairings.phone_pairings().await.unwrap_or_else(|err| {
            self.logf(&format!(
                "phones: reading the name of phone {}: {err}",
                phone.id
            ));
            Vec::new()
        });
        let paired = pairings
            .into_iter()
            .find(|pairing| pairing.phone_id == phone.id);
        paired.map_or_else(|| "a phone".into(), |pairing| pairing.name)
    }

    /// The title of a session on a phone and in its pushes.
    pub fn phone_session_title(&self, session: &mut Session) -> String {
        self.show_shell_title(session);
        let title = session.title.clone().filter(|title| !title.is_empty());
        title.unwrap_or_else(|| session.label.clone())
    }
}
