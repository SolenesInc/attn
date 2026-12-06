//! Focus-gated desktop audio channels: detects attention transitions inside the facts callback
//! with zero timers, zero repaints, and zero idle CPU.

mod native;
mod packs;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use attn_client::{Connection, Facts, Slices, SystemProbe, setting};
use attn_protocol::{Ask, Session};
use serde::{Deserialize, Serialize};

use crate::State;
use crate::sidebar::model::AgentState;
use crate::sidebar::queue;

pub(crate) use native::native_player;

pub const ENABLED: &str = "desktop_audio_enabled";
pub const VOLUME: &str = "desktop_audio_volume";
pub const PACK: &str = "desktop_audio_pack";
pub const CHANNELS: &str = "desktop_audio_channels";

pub const DEFAULT_VOLUME: f32 = 0.7;

const COALESCE_MS: i64 = 250;

const AUDIO_SLICES: Slices = Slices::SESSIONS
    .union(Slices::OUTPOSTS)
    .union(Slices::SETTINGS)
    .union(Slices::NOTIFICATIONS)
    .union(Slices::ASKS)
    .union(Slices::GARDEN)
    .union(Slices::PROFILES);

const SESSION_SLICES: Slices = Slices::SESSIONS
    .union(Slices::OUTPOSTS)
    .union(Slices::SETTINGS);

const ASK_SLICES: Slices = Slices::ASKS
    .union(Slices::SESSIONS)
    .union(Slices::GARDEN)
    .union(Slices::PROFILES);

/// Semantic audio channels in strict priority order (lowest discriminant wins).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Channel {
    Approval = 1,
    Error = 2,
    Ask = 3,
    TurnOwed = 4,
    DelegateDone = 5,
}

impl Channel {
    pub(crate) const ALL: [Channel; 5] = [
        Channel::Approval,
        Channel::Error,
        Channel::Ask,
        Channel::TurnOwed,
        Channel::DelegateDone,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Channel::Approval => "approval",
            Channel::Error => "error",
            Channel::Ask => "ask",
            Channel::TurnOwed => "turn_owed",
            Channel::DelegateDone => "delegate_done",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Channel> {
        match id {
            "approval" => Some(Channel::Approval),
            "error" => Some(Channel::Error),
            "ask" => Some(Channel::Ask),
            "turn_owed" => Some(Channel::TurnOwed),
            "delegate_done" => Some(Channel::DelegateDone),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Channel::Approval => "Needs approval",
            Channel::Error => "Errors",
            Channel::Ask => "Asks",
            Channel::TurnOwed => "Owed turns",
            Channel::DelegateDone => "Delegations and automations",
        }
    }

    pub(crate) fn description(self) -> &'static str {
        match self {
            Channel::Approval => "When an agent stops for permission.",
            Channel::Error => {
                "When an agent hits an error, a launch fails, or a critical alert arrives."
            }
            Channel::Ask => "When a new open ask arrives.",
            Channel::TurnOwed => "When an agent finishes and waits for you.",
            Channel::DelegateDone => "When a delegated agent or automation run finishes or closes.",
        }
    }

    pub(crate) fn default_gate(self) -> Gate {
        match self {
            Channel::Approval => Gate::Always,
            Channel::Error => Gate::Always,
            Channel::Ask => Gate::Blurred,
            Channel::TurnOwed => Gate::Blurred,
            Channel::DelegateDone => Gate::Off,
        }
    }

    fn index(self) -> usize {
        (self as usize) - 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Gate {
    Off,
    Blurred,
    Focused,
    Always,
}

impl Gate {
    pub(crate) const CHOICES: [(&'static str, &'static str); 4] = [
        ("off", "Off"),
        ("blurred", "When unfocused"),
        ("focused", "When focused"),
        ("always", "Always"),
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Gate::Off => "off",
            Gate::Blurred => "blurred",
            Gate::Focused => "focused",
            Gate::Always => "always",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Gate> {
        match id {
            "off" => Some(Gate::Off),
            "blurred" => Some(Gate::Blurred),
            "focused" => Some(Gate::Focused),
            "always" => Some(Gate::Always),
            _ => None,
        }
    }

    fn allows(self, focus: AppFocus) -> bool {
        match self {
            Gate::Off => false,
            Gate::Always => true,
            Gate::Blurred => focus == AppFocus::Blurred,
            Gate::Focused => focus == AppFocus::Focused,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Pack {
    #[default]
    Subtle,
    Crisp,
    System,
}

impl Pack {
    pub(crate) const CHOICES: [(&'static str, &'static str); 3] = [
        ("subtle", "Subtle"),
        ("crisp", "Crisp"),
        ("system", "System"),
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Pack::Subtle => "subtle",
            Pack::Crisp => "crisp",
            Pack::System => "system",
        }
    }

    fn from_id(id: &str) -> Option<Pack> {
        match id {
            "subtle" => Some(Pack::Subtle),
            "crisp" => Some(Pack::Crisp),
            "system" => Some(Pack::System),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuiltInPack {
    Subtle,
    Crisp,
}

impl BuiltInPack {
    fn from_id(id: &str) -> Option<BuiltInPack> {
        match id {
            "subtle" => Some(BuiltInPack::Subtle),
            "crisp" => Some(BuiltInPack::Crisp),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundSource {
    BuiltIn { pack: BuiltInPack, channel: Channel },
    System(String),
    CustomFile(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayRequest {
    pub channel: Channel,
    pub sound: SoundSource,
    pub fallback: (BuiltInPack, Channel),
    pub volume: f32,
}

pub trait SoundPlayer: Send + Sync {
    fn play(&self, request: &PlayRequest);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AppFocus {
    #[default]
    Unknown,
    Focused,
    Blurred,
}

#[derive(Default)]
struct FocusTracker {
    main: Option<bool>,
    tiles: HashSet<String>,
    seen_tile_event: bool,
}

impl FocusTracker {
    fn set_main(&mut self, focused: bool) {
        self.main = Some(focused);
    }

    fn set_tile(&mut self, key: &str, focused: bool) {
        self.seen_tile_event = true;
        if focused {
            self.tiles.insert(key.to_owned());
        } else {
            self.tiles.remove(key);
        }
    }

    fn remove_tile(&mut self, key: &str) {
        self.tiles.remove(key);
    }

    fn state(&self) -> AppFocus {
        if self.main == Some(true) || !self.tiles.is_empty() {
            AppFocus::Focused
        } else if self.main == Some(false) || self.seen_tile_event {
            AppFocus::Blurred
        } else {
            AppFocus::Unknown
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ChannelOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
}

pub(crate) fn enabled(settings: &BTreeMap<String, String>) -> bool {
    setting::on(settings, ENABLED)
}

pub(crate) fn master_volume(settings: &BTreeMap<String, String>) -> f32 {
    settings
        .get(VOLUME)
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map_or(DEFAULT_VOLUME, |v| v.clamp(0.0, 1.0))
}

pub(crate) fn pack(settings: &BTreeMap<String, String>) -> Pack {
    settings
        .get(PACK)
        .and_then(|v| Pack::from_id(v.trim()))
        .unwrap_or_default()
}

fn parse_channel_overrides(
    settings: &BTreeMap<String, String>,
) -> BTreeMap<String, ChannelOverride> {
    settings
        .get(CHANNELS)
        .map(String::as_str)
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
        .and_then(|raw| serde_json::from_str::<BTreeMap<String, ChannelOverride>>(raw).ok())
        .unwrap_or_default()
}

fn channel_gate_from(overrides: &BTreeMap<String, ChannelOverride>, channel: Channel) -> Gate {
    overrides
        .get(channel.id())
        .and_then(|ov| ov.when.as_deref())
        .and_then(Gate::from_id)
        .unwrap_or_else(|| channel.default_gate())
}

pub(crate) fn channel_gate(settings: &BTreeMap<String, String>, channel: Channel) -> Gate {
    channel_gate_from(&parse_channel_overrides(settings), channel)
}

pub(crate) fn with_channel_gate(
    settings: &BTreeMap<String, String>,
    channel: Channel,
    gate: Gate,
) -> String {
    let mut overrides = parse_channel_overrides(settings);
    overrides.retain(|key, _| Channel::from_id(key).is_some());
    let entry = overrides.entry(channel.id().to_owned()).or_default();
    entry.when = Some(gate.id().to_owned());
    serde_json::to_string(&overrides).unwrap_or_default()
}

pub(crate) fn resolve_sound(settings: &BTreeMap<String, String>, channel: Channel) -> PlayRequest {
    resolve_sound_with_overrides(settings, &parse_channel_overrides(settings), channel)
}

fn effective_volume(
    settings: &BTreeMap<String, String>,
    overrides: &BTreeMap<String, ChannelOverride>,
    channel: Channel,
) -> f32 {
    overrides
        .get(channel.id())
        .and_then(|o| o.volume)
        .filter(|v| v.is_finite())
        .map_or_else(|| master_volume(settings), |v| v.clamp(0.0, 1.0))
}

fn resolve_sound_with_overrides(
    settings: &BTreeMap<String, String>,
    overrides: &BTreeMap<String, ChannelOverride>,
    channel: Channel,
) -> PlayRequest {
    let active_pack = pack(settings);
    let ov = overrides.get(channel.id());
    let volume = effective_volume(settings, overrides, channel);
    let fallback_pack = match active_pack {
        Pack::Subtle | Pack::System => BuiltInPack::Subtle,
        Pack::Crisp => BuiltInPack::Crisp,
    };
    let pack_default = match active_pack {
        Pack::Subtle => SoundSource::BuiltIn {
            pack: BuiltInPack::Subtle,
            channel,
        },
        Pack::Crisp => SoundSource::BuiltIn {
            pack: BuiltInPack::Crisp,
            channel,
        },
        Pack::System => SoundSource::System(packs::system_sound_for(channel).to_owned()),
    };
    let sound = ov
        .and_then(|o| o.sound.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| resolve_custom_sound(raw, channel))
        .unwrap_or(pack_default);
    PlayRequest {
        channel,
        sound,
        fallback: (fallback_pack, channel),
        volume,
    }
}

fn resolve_custom_sound(raw: &str, channel: Channel) -> Option<SoundSource> {
    if let Some((pack_name, ch_name)) = raw.split_once('/')
        && let (Some(built_in), Some(ch)) =
            (BuiltInPack::from_id(pack_name), Channel::from_id(ch_name))
    {
        return Some(SoundSource::BuiltIn {
            pack: built_in,
            channel: ch,
        });
    }
    if let Some(built_in) = BuiltInPack::from_id(raw) {
        return Some(SoundSource::BuiltIn {
            pack: built_in,
            channel,
        });
    }
    if !raw.contains('/')
        && !raw.starts_with('~')
        && let Some(system_name) = packs::canonical_system_sound(raw)
    {
        return Some(SoundSource::System(system_name.to_owned()));
    }
    let path = expand_sound_path(raw);
    path.is_file().then_some(SoundSource::CustomFile(path))
}

fn expand_sound_path(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = crate::frame::folders().home
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SessionSnapshot {
    approval: bool,
    error: bool,
    turn_owed: bool,
    delegate_tracked: bool,
    delegate_done: bool,
}

impl SessionSnapshot {
    fn of(session: &Session, facts: &Facts, now_ms: i64, queue_mode: bool) -> SessionSnapshot {
        let state = AgentState::parse(&session.state);
        let is_shell = session.command_terminal == Some(true);
        let snoozed = queue::is_snoozed(session.turn_snoozed_until.as_deref(), now_ms);
        let offline = crate::outpost::offline(session, facts);
        let approval = !is_shell && !snoozed && !offline && state == AgentState::PendingApproval;
        let error = matches!(
            session.state_reason.as_deref(),
            Some("program_error" | "stop_failed")
        ) || state == AgentState::Unknown
            || session
                .launch
                .as_ref()
                .and_then(crate::launch_tile::failed)
                .is_some();
        let in_automations = queue::in_automations_queue(session);
        let turn_owed = !is_shell
            && !approval
            && !error
            && !snoozed
            && !offline
            && !in_automations
            && if queue_mode {
                session.turn_owed == Some(true)
            } else {
                state == AgentState::WaitingInput
            };
        let delegate_tracked = !is_shell
            && (session
                .dispatcher_session_id
                .as_deref()
                .is_some_and(|id| !id.is_empty())
                || in_automations);
        let marked_finished = session
            .attention
            .as_ref()
            .is_some_and(|attention| attention.verdict == "finished");
        let delegate_done = delegate_tracked
            && !error
            && (marked_finished || matches!(state, AgentState::WaitingInput | AgentState::Idle));
        SessionSnapshot {
            approval,
            error,
            turn_owed,
            delegate_tracked,
            delegate_done,
        }
    }
}

struct Baseline {
    profile: String,
    queue_mode: bool,
    sessions: HashMap<String, SessionSnapshot>,
    live_asks: Option<HashSet<String>>,
    asks_cleared_arc: Option<Arc<Vec<Ask>>>,
    notifications_seeded: bool,
    notification_changes: u64,
    unread_critical: u32,
}

pub struct Audio {
    player: Option<Arc<dyn SoundPlayer>>,
    system: SystemProbe,
    focus: FocusTracker,
    seen: Option<Baseline>,
    last_played_ms: Option<i64>,
}

impl Default for Audio {
    fn default() -> Audio {
        Audio {
            player: None,
            system: SystemProbe::unread(),
            focus: FocusTracker::default(),
            seen: None,
            last_played_ms: None,
        }
    }
}

impl Audio {
    pub(crate) fn set_player(&mut self, player: Arc<dyn SoundPlayer>) {
        self.player = Some(player);
    }

    pub(crate) fn set_system_probe(&mut self, system: SystemProbe) {
        self.system = system;
    }

    pub(crate) fn set_main_focus(&mut self, focused: bool) {
        self.focus.set_main(focused);
    }

    pub(crate) fn set_tile_focus(&mut self, key: &str, focused: bool) {
        self.focus.set_tile(key, focused);
    }

    pub(crate) fn remove_tile_focus(&mut self, key: &str) {
        self.focus.remove_tile(key);
    }

    fn reset_baseline(&mut self) {
        self.seen = None;
    }
}

fn snapshot_sessions(
    facts: &Facts,
    profile: &str,
    now_ms: i64,
    queue_mode: bool,
) -> HashMap<String, SessionSnapshot> {
    facts
        .sessions
        .iter()
        .filter(|s| s.profile_id == profile)
        .map(|s| {
            (
                s.id.clone(),
                SessionSnapshot::of(s, facts, now_ms, queue_mode),
            )
        })
        .collect()
}

fn live_ask_ids(facts: &Facts, now_ms: i64) -> HashSet<String> {
    if facts.asks.is_empty() {
        return HashSet::new();
    }
    crate::asks::Lists::of(facts, now_ms)
        .live
        .into_iter()
        .map(|item| item.ask.id.clone())
        .collect()
}

pub(crate) fn follow(state: &mut State, changed: Slices, home_closed: bool) {
    if state.window.tile.is_some() {
        return;
    }
    if home_closed {
        state.audio.reset_baseline();
    }
    let facts = &state.facts;
    if facts.connection != Connection::Connected || !enabled(&facts.settings) {
        state.audio.reset_baseline();
        return;
    }
    let now_ms = state.window.now_ms;
    let profile = &facts.profiles.selected;
    let queue_mode = setting::on(&facts.settings, queue::QUEUE_MODE);
    let Some(seen) = state.audio.seen.as_mut() else {
        state.audio.seen = Some(Baseline {
            profile: profile.clone(),
            queue_mode,
            sessions: snapshot_sessions(facts, profile, now_ms, queue_mode),
            live_asks: Some(live_ask_ids(facts, now_ms)),
            asks_cleared_arc: None,
            notifications_seeded: true,
            notification_changes: facts.notifications.changes,
            unread_critical: facts.notifications.unread_critical,
        });
        return;
    };
    if seen.profile != *profile {
        *seen = Baseline {
            profile: profile.clone(),
            queue_mode,
            sessions: snapshot_sessions(facts, profile, now_ms, queue_mode),
            live_asks: None,
            asks_cleared_arc: Some(Arc::clone(&facts.asks)),
            notifications_seeded: false,
            notification_changes: facts.notifications.changes,
            unread_critical: facts.notifications.unread_critical,
        };
        return;
    }

    if !changed.intersects(AUDIO_SLICES) {
        return;
    }

    let mut triggered = [false; 5];
    let queue_mode_flipped = seen.queue_mode != queue_mode;
    seen.queue_mode = queue_mode;

    if changed.intersects(SESSION_SLICES) {
        let mut next_sessions = HashMap::with_capacity(seen.sessions.len());
        for session in facts.sessions.iter().filter(|s| s.profile_id == *profile) {
            let curr = SessionSnapshot::of(session, facts, now_ms, queue_mode);
            let prev = seen.sessions.get(&session.id).copied().unwrap_or_default();
            if !prev.approval && curr.approval {
                triggered[Channel::Approval.index()] = true;
            }
            if !prev.error && curr.error {
                triggered[Channel::Error.index()] = true;
            }
            if !queue_mode_flipped && !prev.turn_owed && curr.turn_owed {
                triggered[Channel::TurnOwed.index()] = true;
            }
            if curr.delegate_tracked && !prev.delegate_done && curr.delegate_done {
                triggered[Channel::DelegateDone.index()] = true;
            }
            next_sessions.insert(session.id.clone(), curr);
        }
        for (id, prev) in &seen.sessions {
            if !next_sessions.contains_key(id)
                && prev.delegate_tracked
                && !prev.delegate_done
                && !prev.error
            {
                triggered[Channel::DelegateDone.index()] = true;
            }
        }
        seen.sessions = next_sessions;
    }

    if changed.intersects(Slices::NOTIFICATIONS) {
        if !seen.notifications_seeded {
            seen.notification_changes = facts.notifications.changes;
            seen.unread_critical = facts.notifications.unread_critical;
            seen.notifications_seeded = true;
        } else {
            if facts.notifications.changes > seen.notification_changes
                && facts.notifications.unread_critical > seen.unread_critical
            {
                triggered[Channel::Error.index()] = true;
            }
            seen.notification_changes = facts.notifications.changes;
            seen.unread_critical = facts.notifications.unread_critical;
        }
    }

    if seen.live_asks.is_none() {
        let replaced = seen
            .asks_cleared_arc
            .as_ref()
            .is_none_or(|cleared| !Arc::ptr_eq(cleared, &facts.asks));
        if replaced {
            seen.live_asks = Some(live_ask_ids(facts, now_ms));
            seen.asks_cleared_arc = None;
        }
    } else if changed.intersects(ASK_SLICES) {
        let skip = facts.asks.is_empty() && seen.live_asks.as_ref().is_some_and(HashSet::is_empty);
        if !skip {
            let live = live_ask_ids(facts, now_ms);
            if let Some(prev_asks) = &seen.live_asks
                && live.iter().any(|id| !prev_asks.contains(id))
            {
                triggered[Channel::Ask.index()] = true;
            }
            seen.live_asks = Some(live);
        }
    }

    if !triggered.iter().any(|&fired| fired) {
        return;
    }

    let overrides = parse_channel_overrides(&facts.settings);
    let focus = state.audio.focus.state();
    let winner = Channel::ALL.into_iter().find(|&ch| {
        triggered[ch.index()]
            && channel_gate_from(&overrides, ch).allows(focus)
            && effective_volume(&facts.settings, &overrides, ch) > 0.0
    });
    let Some(channel) = winner else {
        return;
    };
    if let Some(last) = state.audio.last_played_ms
        && now_ms >= last
        && now_ms - last < COALESCE_MS
    {
        return;
    }
    if state.audio.system.read().locked {
        return;
    }
    let request = resolve_sound_with_overrides(&facts.settings, &overrides, channel);
    state.audio.last_played_ms = Some(now_ms);
    if let Some(player) = &state.audio.player {
        player.play(&request);
    }
}

pub(crate) fn preview(state: &State, channel: Channel) {
    let request = resolve_sound(&state.facts.settings, channel);
    if let Some(player) = &state.audio.player {
        player.play(&request);
    }
}
