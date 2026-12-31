use std::collections::HashMap;
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use attn_client::{
    Commands, Connection, Facts, Frame, NotConnected, Pulse, Reach, TerminalEvent, TerminalSink,
};
use attn_protocol::{
    AttachPolicy, AttachResultMessage, AttachSessionMessage, DetachSessionMessage, PtyInputMessage,
    PtyResizeMessage, SetTerminalThemeMessage, TerminalFocusMessage, TerminalID,
    TerminalPointerActivityMessage,
};
use attn_term::attach::{self, Attached, Chunk, Output, Policy, Snapshot, Stream};
use attn_term::mouse::{self, Action, WheelCells};
use attn_term::{FONT_SIZE, Grid, KeyInput, Metrics, SNAPSHOT_FORMAT, Vt, responses};
use attn_ui::colors::{TerminalColors, to_hex};
use rune::{El, Live, Tx, WheelEvent};

mod annotating;
mod blocks;
mod filter;
mod find;
mod ids;
mod input_trace;
mod kitty;
mod latency;
mod links;
mod selection;
mod snapshots;
mod spoken;
mod wheel;

pub(crate) use annotating::{
    Anchor, Annotation, Marking, Miss, Notice, Outcome, Popup, Transcript, Written,
};
pub(crate) use blocks::Part;
pub(crate) use filter::{Filtered, Filtering, filter_field_key};
pub(crate) use find::{Finding, Toward, find_field_key};
pub(crate) use ids::{Answer, Known, Mark, Subject, ask_about_unresolved};
pub(crate) use input_trace::{Decision, Heard, InputTrace, Target, TraceId, Write};
pub(crate) use latency::type_into;
pub(crate) use links::{accelerator, show_opened};
pub(crate) use selection::Release;
pub(crate) use snapshots::miniature_mark;
use wheel::{Turn, WheelGesture};

/// How often a terminal tells the daemon its new size while its tile is being resized.
const RESIZE_INTERVAL: f64 = 0.25;
/// Seconds a synchronized update may hold the screen, as long as Ghostty's renderer waits.
const SYNCHRONIZED_UPDATE_LIMIT: f64 = 1.0;
/// An agent's grid this small is a tile mid-layout, not a size the agent should draw for.
const AGENT_USABLE: (u16, u16) = (21, 11);
/// An attach the daemon refused while the terminal's worker restarts is asked again this often,
/// for this long.
const ATTACH_RETRY: f64 = 0.15;
const ATTACH_RETRY_FOR: f64 = 3.0;
const FIRST_SIZE: (u16, u16) = (80, 24);
/// How often pointer motion over an agent's terminal tells the daemon the user is there:
/// sampled well inside the daemon's five-second quiet window.
const POINTER_ACTIVITY_INTERVAL: f64 = 0.25;
/// The longest a key's frame waits for its echo. A local shell's echo was drawn 5.4 ms after the
/// key at p90 of 80 keys; a key with no echo changes nothing on screen.
const ECHO_WAIT: std::time::Duration = std::time::Duration::from_millis(50);

#[derive(Clone)]
pub struct TerminalInbox {
    own: Arc<Queue>,
    main: Arc<Queue>,
    owners: Arc<Mutex<HashMap<String, Arc<Queue>>>>,
    taken: Pulse,
}

impl Default for TerminalInbox {
    fn default() -> TerminalInbox {
        let main = Arc::new(Queue::default());
        TerminalInbox {
            own: main.clone(),
            main,
            owners: Arc::default(),
            taken: Pulse::default(),
        }
    }
}

#[derive(Default)]
struct Queue {
    events: Mutex<Vec<(Instant, Reach, TerminalEvent)>>,
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Queue {
    fn push(&self, from: Reach, event: TerminalEvent) {
        self.events
            .lock()
            .unwrap()
            .push((input_trace::hop_time(), from, event));
        let wake = self.wake.lock().unwrap().clone();
        if let Some(wake) = wake {
            wake();
        }
    }
}

impl TerminalInbox {
    pub fn beating(taken: Pulse) -> TerminalInbox {
        TerminalInbox {
            taken,
            ..TerminalInbox::default()
        }
    }

    pub fn sink(&self, wake: impl Fn() + Send + Sync + 'static) -> TerminalSink {
        *self.main.wake.lock().unwrap() = Some(Arc::new(wake));
        self.sink_from(Reach::Home)
    }

    pub fn machine_sink(&self) -> TerminalSink {
        self.sink_from(Reach::Machine)
    }

    fn sink_from(&self, from: Reach) -> TerminalSink {
        let (main, owners) = (self.main.clone(), self.owners.clone());
        Box::new(move |event| match terminal_of(&event) {
            Some(id) => {
                let owner = owners.lock().unwrap().get(id).cloned();
                owner.unwrap_or_else(|| main.clone()).push(from, event);
            }
            None => {
                let mut queues: Vec<Arc<Queue>> = vec![main.clone()];
                for queue in owners.lock().unwrap().values() {
                    if !queues.iter().any(|q| Arc::ptr_eq(q, queue)) {
                        queues.push(queue.clone());
                    }
                }
                for queue in queues {
                    queue.push(from, event.clone());
                }
            }
        })
    }

    pub fn for_window(&self, wake: impl Fn() + Send + Sync + 'static) -> TerminalInbox {
        TerminalInbox {
            own: Arc::new(Queue {
                events: Mutex::default(),
                wake: Mutex::new(Some(Arc::new(wake))),
            }),
            main: self.main.clone(),
            owners: self.owners.clone(),
            taken: self.taken.clone(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.own.events.lock().unwrap().is_empty()
    }

    fn is_main(&self) -> bool {
        Arc::ptr_eq(&self.own, &self.main)
    }

    fn take(&self) -> Vec<(Instant, Reach, TerminalEvent)> {
        std::mem::take(&mut *self.own.events.lock().unwrap())
    }

    fn claim(&self, id: &str) {
        let own = self.own.clone();
        self.owners.lock().unwrap().insert(id.to_owned(), own);
    }

    fn release(&self, id: &str) -> bool {
        let mut owners = self.owners.lock().unwrap();
        let owned = owners
            .get(id)
            .is_some_and(|owner| Arc::ptr_eq(owner, &self.own));
        if owned {
            owners.remove(id);
        }
        owned
    }
}

fn terminal_of(event: &TerminalEvent) -> Option<&str> {
    match event {
        TerminalEvent::Frame(Frame::PtyOutput { terminal, .. })
        | TerminalEvent::Frame(Frame::KittyImage { terminal, .. }) => Some(terminal),
        TerminalEvent::Attached(result) => Some(result.id.as_str()),
        TerminalEvent::Resized(resized) => Some(resized.id.as_str()),
        TerminalEvent::Placements(described) => Some(described.id.as_str()),
        TerminalEvent::ImageResult(result) => Some(result.id.as_str()),
        TerminalEvent::Snapshot(result) => Some(result.id.as_str()),
        TerminalEvent::Desync(desync) => Some(desync.id.as_str()),
        TerminalEvent::Respawned(respawned) => Some(respawned.id.as_str()),
        TerminalEvent::Exited(exited) => Some(exited.id.as_str()),
        TerminalEvent::MessagesChanged(_) => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Typed {
    Taken,
    Refused,
    Nowhere,
}

#[derive(Clone, Default)]
pub(crate) struct HeldInput(Arc<Mutex<HashMap<String, Keys>>>);

type Keys = Vec<(Held, TraceId)>;

enum Held {
    Bytes(Vec<u8>),
    Paste(String),
}

impl HeldInput {
    fn hold(&self, id: &str, data: &[u8], trace: &TraceId) {
        self.keep(id, Held::Bytes(data.to_vec()), trace);
    }

    pub(crate) fn hold_paste(&self, id: &str, text: &str, trace: &TraceId) {
        self.keep(id, Held::Paste(text.to_owned()), trace);
    }

    fn keep(&self, id: &str, input: Held, trace: &TraceId) {
        let mut held = self.0.lock().unwrap();
        held.entry(id.to_owned())
            .or_default()
            .push((input, trace.clone()));
    }

    fn take(&self, id: &str) -> Keys {
        self.0.lock().unwrap().remove(id).unwrap_or_default()
    }

    fn follow(&self, facts: &Facts) {
        let mut held = self.0.lock().unwrap();
        if !held.is_empty() && facts.connection == Connection::Connected {
            held.retain(|id, _| crate::desktop::kept_terminals(facts).any(|kept| kept == id));
        }
    }
}

#[derive(Default)]
pub struct Terminals {
    pub(crate) inbox: TerminalInbox,
    panes: HashMap<TerminalID, Term>,
    hidden: HashMap<TerminalID, Hidden>,
    snapshots: HashMap<TerminalID, snapshots::Snapshot>,
    pub(crate) links: Links,
    daemon_instance: String,
    machine_instance: String,
    focused: Option<TerminalID>,
    metrics: Option<Metrics>,
    theme: TerminalColors,
    undrawn: bool,
    /// The window was asked for the frame that draws `undrawn`.
    frame_asked: bool,
    /// While a screen reader listens, how many times the screens it reads were redrawn.
    read_aloud: std::cell::Cell<Option<u64>>,
    preedit: Option<(String, String)>,
    pointing: Option<String>,
    finds: HashMap<String, Finding>,
    images: kitty::Images,
    filters: HashMap<String, Filtering>,
    parted: HashMap<String, Written>,
    unshown_comment: attn_ui::system::LongText,
    said: Option<String>,
    ids: ids::Ids,
    pub(crate) latency: latency::InputLatency,
    pub(crate) trace: Arc<Mutex<InputTrace>>,
    pub(crate) held: HeldInput,
    heard: Option<spoken::Heard>,
    in_background: bool,
}

struct Term {
    vt: Vt,
    grid: Grid,
    holding_hidden_screen: bool,
    stream: Stream,
    phase: Phase,
    via: Reach,
    agent: bool,
    place: links::Place,
    recoverable: bool,
    watermark: Option<u32>,
    layout: Layout,
    caret: Live<[f32; 4]>,
    sent_size: Option<(u16, u16)>,
    sent_at: f64,
    resize_due: Option<f64>,
    pointer: Pointer,
    view: selection::View,
    blocks: blocks::TermBlocks,
    command_changed: bool,
    placements: attn_term::kitty::Placements,
    scrolled_back: u32,
    synchronizing_since: Option<f64>,
    marking: Option<annotating::Marking>,
    reached: bool,
    typed: Vec<spoken::Typing>,
}

#[derive(Debug)]
struct Pointer {
    reported: Option<u8>,
    cell: Option<(u16, u16)>,
    at: Option<(f32, f32)>,
    wheel: WheelCells,
    wheel_sideways: WheelCells,
    gesture: WheelGesture,
    active_at: f64,
}

impl Default for Pointer {
    fn default() -> Pointer {
        Pointer {
            reported: None,
            cell: None,
            at: None,
            wheel: WheelCells::default(),
            wheel_sideways: WheelCells::default(),
            gesture: WheelGesture::default(),
            active_at: f64::NEG_INFINITY,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Up {
    home: bool,
    machine: bool,
}

impl Up {
    fn of(self, via: Reach) -> bool {
        match via {
            Reach::Home => self.home,
            Reach::Machine => self.machine,
        }
    }
}

fn rides(facts: &Facts, host: Option<&str>, recoverable: bool) -> Reach {
    if facts.machine.runs(host) && !recoverable {
        Reach::Machine
    } else {
        Reach::Home
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Drawn<'f> {
    pub(crate) runtime: &'f str,
    pub(crate) session: &'f str,
    pub(crate) kind: &'f str,
}

pub(crate) fn rides_runtime(facts: &Facts, runtime: &str) -> Reach {
    let session = crate::desktop::held_terminals(facts)
        .find(|drawn| drawn.runtime == runtime)
        .and_then(|drawn| {
            facts
                .sessions
                .iter()
                .find(|s| s.id.as_str() == drawn.session)
        });
    rides(
        facts,
        session
            .and_then(|s| s.host.as_deref())
            .filter(|h| !h.is_empty()),
        session.is_some_and(recoverable),
    )
}

fn recoverable(session: &attn_protocol::Session) -> bool {
    session.terminal_exit.is_none() && session.state == attn_protocol::SessionState::Recoverable
}

#[derive(Default)]
pub(crate) struct Links {
    pub(crate) home: Commands,
    pub(crate) machine: Commands,
    up: Up,
}

impl Links {
    pub(crate) fn to(&self, via: Reach) -> Route {
        Route {
            link: match via {
                Reach::Home => self.home.clone(),
                Reach::Machine => self.machine.clone(),
            },
            up: self.up.of(via),
        }
    }

    fn up(&self, via: Reach) -> bool {
        self.up.of(via)
    }
}

pub(crate) struct Route {
    link: Commands,
    up: bool,
}

impl Route {
    pub(crate) fn send(&self, command: &impl serde::Serialize) -> Result<(), NotConnected> {
        if !self.up {
            return Err(NotConnected);
        }
        self.link.send(command)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Tile {
    size: (u16, u16),
    pixels: (u32, u32),
}

impl Tile {
    fn fitting((w, h): (f32, f32), scale: f32, metrics: &Metrics) -> Tile {
        let size = metrics.fit(w, h, scale);
        Tile {
            size,
            pixels: metrics.pixels(size, scale),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Layout {
    slot: Option<((f32, f32), f32)>,
    tile: Option<Tile>,
}

#[derive(Default)]
struct Hidden {
    screen: Option<Grid>,
    layout: Layout,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Waiting,
    Attaching(Attaching),
    Retrying { at: f64, attaching: Attaching },
    Live,
    Paused,
    Away,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Attaching {
    policy: Policy,
    requested: Option<(u16, u16)>,
    started: f64,
    relaid: bool,
}

impl Term {
    fn new(agent: bool, theme: &TerminalColors) -> Term {
        Term {
            vt: themed(Vt::new(FIRST_SIZE.0, FIRST_SIZE.1), theme),
            grid: Grid::default(),
            holding_hidden_screen: false,
            stream: Stream::Attaching(Default::default()),
            phase: Phase::Waiting,
            via: Reach::Home,
            agent,
            place: links::Place::default(),
            recoverable: false,
            watermark: None,
            layout: Layout::default(),
            caret: Live::new([0.0; 4]),
            sent_size: None,
            sent_at: f64::NEG_INFINITY,
            resize_due: None,
            pointer: Pointer::default(),
            view: selection::View::default(),
            blocks: Default::default(),
            command_changed: false,
            placements: Default::default(),
            scrolled_back: 0,
            synchronizing_since: None,
            marking: None,
            reached: false,
            typed: Vec::new(),
        }
    }
}

pub(crate) fn window_focused(state: &mut crate::State, focused: bool, _: &mut Tx) {
    state.terminals.window_in_front(focused);
    if focused {
        state.terminals.window_activated();
    }
}

pub(crate) fn slot_key(runtime_id: &str) -> String {
    format!("terminal.{runtime_id}")
}

pub fn mark(runtime_id: &str) -> u32 {
    BuildHasherDefault::<DefaultHasher>::default().hash_one(runtime_id) as u32
}

impl Terminals {
    pub(crate) fn follow(
        &mut self,
        facts: &Facts,
        drawn: &[Drawn<'_>],
        keyboard: Option<String>,
        window_visible: bool,
        now: f64,
    ) {
        self.follow_connection(facts);
        self.undrawn = true;
        let machines = crate::machine::Machines::of(facts);
        let drawn: Vec<(TerminalID, Option<String>, bool, links::Place, Reach, bool)> = drawn
            .iter()
            .filter(|terminal| !terminal.runtime.is_empty())
            .map(|terminal| {
                let session = facts
                    .sessions
                    .iter()
                    .find(|s| s.id.as_str() == terminal.session);
                let recoverable = session.is_some_and(recoverable);
                let place = links::Place {
                    cwd: session
                        .map(|s| s.directory.as_unverified_str().to_owned())
                        .filter(|d| !d.is_empty()),
                    host: session
                        .and_then(|s| s.host.clone())
                        .filter(|h| !h.is_empty()),
                    away: machines.away(session.and_then(|s| s.host.as_deref())),
                };
                let agent = (terminal.kind == "agent").then(|| terminal.session.to_owned());
                let via = rides(facts, place.host.as_deref(), recoverable);
                let streams = match via {
                    Reach::Machine => true,
                    Reach::Home => {
                        !matches!(facts.connection, Connection::HomeUnreachable(_))
                            && crate::outpost::reach(place.host.as_deref(), facts).streams()
                    }
                };
                (
                    TerminalID::new(terminal.runtime),
                    agent,
                    recoverable,
                    place,
                    via,
                    streams,
                )
            })
            .collect();
        let gone: Vec<TerminalID> = self
            .panes
            .keys()
            .filter(|id| !drawn.iter().any(|(drawn, ..)| drawn == *id))
            .cloned()
            .collect();
        for id in gone {
            let mut term = self.panes.remove(&id).expect("listed above");
            self.finds.remove(id.as_str());
            self.filters.remove(id.as_str());
            self.images.forget(id.as_str());
            self.latency.forget(id.as_str());
            self.trace.lock().unwrap().forget(id.as_str());
            annotating::part(&mut self.parted, term.marking.take());
            let rides = &self.links.to(term.via);
            release(id.as_str(), &mut term, None, 0, rides);
            let mut screen = std::mem::take(&mut term.grid);
            screen.set_images(Vec::new(), 0);
            let has_text = screen
                .text_lines()
                .iter()
                .any(|line| !line.trim().is_empty());
            let hidden = Hidden {
                screen: has_text.then_some(screen),
                layout: term.layout,
            };
            self.hidden.insert(id.clone(), hidden);
            if self.inbox.release(id.as_str())
                && self.links.up(term.via)
                && matches!(
                    term.phase,
                    Phase::Attaching(_) | Phase::Retrying { .. } | Phase::Live
                )
            {
                let _ = &self.links.to(term.via).send(&DetachSessionMessage {
                    id,
                    ..DetachSessionMessage::new()
                });
            }
        }
        self.hidden.retain(|id, _| {
            crate::desktop::held_terminals(facts).any(|held| held.runtime == id.as_str())
        });
        self.held.follow(facts);
        let metrics = self.metrics();
        for (id, agent, recoverable, place, via, streams) in drawn {
            let hidden = &mut self.hidden;
            let theme = &self.theme;
            let term = self.panes.entry(id.clone()).or_insert_with_key(|id| {
                let mut term = Term::new(agent.is_some(), theme);
                if let Some(Hidden { screen, layout }) = hidden.remove(id) {
                    if let Some(screen) = screen {
                        term.grid = screen;
                        term.holding_hidden_screen = true;
                    }
                    term.layout = layout;
                    place_caret(&mut term, &metrics);
                }
                term
            });
            term.recoverable = recoverable;
            if term.via != via {
                let attached = matches!(
                    term.phase,
                    Phase::Attaching(_) | Phase::Retrying { .. } | Phase::Live
                );
                if attached && self.links.up(term.via) {
                    let _ = &self.links.to(term.via).send(&DetachSessionMessage {
                        id: id.clone(),
                        ..DetachSessionMessage::new()
                    });
                }
                if attached {
                    term.phase = Phase::Waiting;
                    term.stream = Stream::Attaching(Default::default());
                    term.sent_size = None;
                }
                term.watermark = None;
                term.via = via;
                self.focused.take_if(|f| f == &id);
            }
            term.reached |= streams;
            match (streams && window_visible, term.phase) {
                (true, Phase::Away | Phase::Paused) => term.phase = Phase::Waiting,
                (false, Phase::Attaching(_) | Phase::Retrying { .. } | Phase::Live) => {
                    if self.inbox.release(id.as_str()) && self.links.up(term.via) {
                        let _ = &self.links.to(term.via).send(&DetachSessionMessage {
                            id: id.clone(),
                            ..DetachSessionMessage::new()
                        });
                    }
                    if !streams {
                        Terminals::go_away(&self.held, id.as_str(), term);
                    } else {
                        term.phase = Phase::Paused;
                        term.sent_size = None;
                        term.resize_due = None;
                    }
                }
                (false, Phase::Waiting) => {
                    if !streams {
                        Terminals::go_away(&self.held, id.as_str(), term);
                    } else {
                        term.phase = Phase::Paused;
                    }
                }
                (false, Phase::Paused) if !streams => {
                    Terminals::go_away(&self.held, id.as_str(), term)
                }
                _ => {}
            }
            term.place = place;
            let session = agent.filter(|s| !s.is_empty());
            if term.marking.as_ref().map(|m| &m.session) != session.as_ref() {
                annotating::part(&mut self.parted, term.marking.take());
                term.marking = session.map(|session| {
                    let written = self.parted.remove(&session).unwrap_or_default();
                    annotating::Marking::new(session, written)
                });
            }
        }
        self.attach_waiting(now);
        self.focus(keyboard);
    }

    fn follow_connection(&mut self, facts: &Facts) {
        let up = Up {
            home: facts.connection == Connection::Connected,
            machine: facts.machine.connected,
        };
        if up.machine && facts.machine.daemon_instance != self.machine_instance {
            self.machine_instance
                .clone_from(&facts.machine.daemon_instance);
            for term in self.panes.values_mut().filter(|t| t.via == Reach::Machine) {
                term.watermark = None;
            }
        }
        let was = std::mem::replace(&mut self.links.up, up);
        for via in [Reach::Home, Reach::Machine] {
            if was.of(via) && !up.of(via) {
                for term in self.panes.values_mut().filter(|t| t.via == via) {
                    if term.phase != Phase::Paused {
                        term.phase = Phase::Waiting;
                    }
                    term.sent_size = None;
                }
            }
        }
        if up.machine && !was.machine {
            self.focused = None;
        }
        if up.machine != was.machine {
            self.snapshots.clear();
        }
        if up.home == was.home {
            return;
        }
        self.snapshots.clear();
        if !up.home {
            return;
        }
        self.refetch_messages();
        if facts.daemon_instance != self.daemon_instance {
            self.daemon_instance.clone_from(&facts.daemon_instance);
            for term in self.panes.values_mut() {
                term.watermark = None;
            }
        }
        if self.inbox.is_main() {
            send_theme(&self.theme, &self.links.to(Reach::Home));
        }
        self.focused = None;
    }

    pub(crate) fn focus(&mut self, keyboard: Option<String>) {
        if keyboard.as_deref() == self.focused.as_ref().map(TerminalID::as_str) {
            return;
        }
        let Some(id) = keyboard else {
            self.focused = None;
            return;
        };
        let Some(via) = self.panes.get(id.as_str()).map(|t| t.via) else {
            self.focused = None;
            return;
        };
        let id = TerminalID::new(id);
        self.focused = Some(id.clone());
        if !self.links.up(via) {
            return;
        }
        let daemon = &self.links.to(via);
        let _ = daemon.send(&TerminalFocusMessage {
            id: id.clone(),
            ..TerminalFocusMessage::new()
        });
        if let Some(term) = self.panes.get_mut(&id)
            && term.phase == Phase::Live
        {
            term.sent_size = None;
            let at = term.sent_at;
            send_resize(id.as_str(), term, at, Pixels::Sent, daemon);
        }
    }

    pub(crate) fn window_activated(&mut self) {
        let keyboard = self.focused.take().map(TerminalID::into_inner);
        self.focus(keyboard);
    }

    pub fn metrics(&mut self) -> Metrics {
        *self.metrics.get_or_insert_with(|| Metrics::of(FONT_SIZE))
    }

    pub(crate) fn laid_out(&mut self, id: &str, (w, h): (f32, f32), scale: f32, tx: &mut Tx) {
        let metrics = self.metrics();
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let Some(term) = self.panes.get_mut(id) else {
            self.hidden.entry(TerminalID::new(id)).or_default().layout = Layout {
                slot: Some(((w, h), scale)),
                tile: Some(Tile::fitting((w, h), scale, &metrics)),
            };
            return;
        };
        let scale_changed = term
            .layout
            .slot
            .is_some_and(|(_, previous)| previous != scale);
        term.layout.slot = Some(((w, h), scale));
        place_caret(term, &metrics);
        let next = Tile::fitting((w, h), scale, &metrics);
        if term.agent && mid_layout(next.size, term.vt.size(), (w, h), scale, &metrics) {
            return;
        }
        if scale_changed && term.layout.tile != Some(next) {
            term.sent_size = None;
        }
        term.layout.tile = Some(next);
        let now = tx.clock();
        match &mut term.phase {
            Phase::Waiting => self.attach_waiting(now),
            Phase::Live => {
                let due = term.sent_at + RESIZE_INTERVAL;
                if now >= due {
                    let daemon = &self.links.to(term.via);
                    send_resize(id, term, now, Pixels::Sent, daemon);
                } else {
                    term.resize_due = Some(due);
                    tx.wake_at(due);
                }
            }
            Phase::Attaching(attaching) | Phase::Retrying { attaching, .. } => {
                attaching.relaid = true;
            }
            Phase::Away | Phase::Paused | Phase::Stopped => {}
        }
    }

    pub(crate) fn set_scale(&mut self, scale: f32, ids: &[String]) {
        for hidden in self.hidden.values_mut() {
            if hidden
                .layout
                .slot
                .is_some_and(|(_, fitted)| fitted != scale)
            {
                hidden.layout = Layout::default();
            }
        }
        let metrics = self.metrics();
        for id in ids {
            let Some(term) = self.panes.get_mut(id.as_str()) else {
                continue;
            };
            let Some(((w, h), previous)) = term.layout.slot else {
                continue;
            };
            if previous == scale {
                continue;
            }
            term.layout.slot = Some(((w, h), scale));
            place_caret(term, &metrics);
            let next = Tile::fitting((w, h), scale, &metrics);
            if term.agent && mid_layout(next.size, term.vt.size(), (w, h), scale, &metrics) {
                continue;
            }
            if term.layout.tile == Some(next) {
                continue;
            }
            term.layout.tile = Some(next);
            match &mut term.phase {
                Phase::Live => {
                    term.sent_size = None;
                    let at = term.sent_at;
                    send_resize(id, term, at, Pixels::Sent, &self.links.to(term.via));
                }
                Phase::Attaching(attaching) | Phase::Retrying { attaching, .. } => {
                    attaching.relaid = true;
                }
                Phase::Waiting | Phase::Paused | Phase::Away | Phase::Stopped => {}
            }
        }
    }

    fn attach_waiting(&mut self, now: f64) {
        for (id, term) in &mut self.panes {
            if term.phase != Phase::Waiting
                || term.layout.tile.is_none()
                || !self.links.up(term.via)
            {
                continue;
            }
            let daemon = &self.links.to(term.via);
            let tile = term.layout.tile.expect("checked above");
            let policy = if term.recoverable {
                Policy::Revive
            } else {
                Policy::SameAppRemount
            };
            let requested = policy.resizes_first().then_some(tile.size);
            self.inbox.claim(id.as_str());
            if requested.is_some() {
                term.sent_size = None;
                let at = term.sent_at;
                send_resize(id.as_str(), term, at, Pixels::Sent, daemon);
            }
            term.stream = Stream::Attaching(Default::default());
            let attaching = Attaching {
                policy,
                requested,
                started: now,
                relaid: false,
            };
            send_attach(id.as_str(), term, attaching, daemon);
        }
    }

    fn go_away(held: &HeldInput, id: &str, term: &mut Term) {
        term.phase = Phase::Away;
        held.take(id);
        term.sent_size = None;
        term.resize_due = None;
    }

    pub(crate) fn away(&self, id: &str) -> Option<bool> {
        let term = self.panes.get(id)?;
        (term.phase == Phase::Away).then_some(term.reached)
    }

    pub(crate) fn take_said(&mut self) -> Option<String> {
        self.said.take()
    }

    fn follow_synchronized_update(term: &mut Term, now: f64, tx: &mut Tx) -> bool {
        match (term.vt.synchronizing(), term.synchronizing_since) {
            (true, None) => {
                term.synchronizing_since = Some(now);
                tx.wake_at(now + SYNCHRONIZED_UPDATE_LIMIT);
                false
            }
            (true, Some(since)) if now >= since + SYNCHRONIZED_UPDATE_LIMIT => {
                term.vt.end_synchronized_update();
                term.synchronizing_since = None;
                draw_even_when_resting(tx);
                true
            }
            (false, Some(_)) => {
                term.synchronizing_since = None;
                true
            }
            _ => false,
        }
    }

    pub(crate) fn drain(&mut self, typing: Option<&str>, tx: &mut Tx) -> bool {
        let events = self.inbox.take();
        let heard = !events.is_empty();
        let mut pictured = false;
        for (received, from, event) in events {
            if !self.hears(from, &event) {
                continue;
            }
            pictured |= matches!(event, TerminalEvent::Snapshot(_));
            self.apply(event, received, tx);
            self.undrawn = true;
        }
        if let (true, Some(metrics)) = (heard, self.metrics) {
            self.panes
                .values_mut()
                .for_each(|term| place_caret(term, &metrics));
        }
        if heard {
            self.inbox.taken.beat();
        }
        let recounted = heard && self.refind();
        let now = tx.clock();
        for term in self.panes.values_mut() {
            if heard || term.synchronizing_since.is_some() {
                self.undrawn |= Terminals::follow_synchronized_update(term, now, tx);
            }
        }
        for (id, term) in &mut self.panes {
            let daemon = &self.links.to(term.via);
            match term.phase {
                Phase::Live if term.resize_due.is_some_and(|due| now >= due) => {
                    send_resize(id.as_str(), term, now, Pixels::Sent, daemon);
                }
                Phase::Retrying { at, attaching } if now >= at => {
                    send_attach(id.as_str(), term, attaching, daemon);
                }
                _ => {}
            }
        }
        self.speak_quiet_output(typing, tx);
        let commands_changed = (self.panes.values_mut()).fold(false, |changed, term| {
            std::mem::take(&mut term.command_changed) | changed
        });
        recounted | pictured | commands_changed
    }

    fn hears(&self, from: Reach, event: &TerminalEvent) -> bool {
        if matches!(
            event,
            TerminalEvent::Respawned(_)
                | TerminalEvent::Exited(_)
                | TerminalEvent::MessagesChanged(_)
        ) {
            return from == Reach::Home;
        }
        terminal_of(event)
            .and_then(|id| self.panes.get(id))
            .is_none_or(|term| term.via == from)
    }

    fn apply(&mut self, event: TerminalEvent, received: Instant, tx: &mut Tx) {
        let via = terminal_of(&event)
            .and_then(|id| self.panes.get(id))
            .map_or(Reach::Home, |t| t.via);
        let daemon = &self.links.to(via);
        match event {
            TerminalEvent::Frame(Frame::PtyOutput {
                terminal,
                seq,
                data,
            }) => {
                let Some(term) = self
                    .panes
                    .get_mut(terminal.as_str())
                    .filter(|t| !matches!(t.phase, Phase::Away | Phase::Paused))
                else {
                    return;
                };
                if let Output::Write(bytes) = term.stream.receive(Chunk { seq, data }) {
                    term.watermark = Some(seq);
                    term.vt.write(&bytes);
                    self.trace
                        .lock()
                        .unwrap()
                        .output(&terminal, received, tx.clock());
                    copy_writes(term, tx);
                    Terminals::wrote(term);
                    answer(&terminal, term, daemon);
                }
            }
            TerminalEvent::Frame(Frame::KittyImage {
                terminal,
                image,
                generation,
                width,
                height,
                format,
                pixels,
            }) => self.image_arrived(
                &terminal,
                image,
                generation,
                (width, height),
                format,
                &pixels,
            ),
            TerminalEvent::Placements(described) => self.placements_described(
                described.id.as_str(),
                described.seq,
                &described.placements,
            ),
            TerminalEvent::ImageResult(result) => self.image_refused(&result),
            TerminalEvent::Snapshot(result) => self.snapshot_arrived(&result),
            TerminalEvent::Attached(result) => {
                let id = result.id.clone();
                let resumes = result.snapshot.is_some()
                    || self.panes.get(&id).is_some_and(|t| t.watermark.is_some());
                self.attached(*result, tx, daemon);
                self.restored(id.as_str(), resumes, tx);
                self.images.unanswered(id.as_str());
                self.ask_images(id.as_str());
            }
            TerminalEvent::Resized(resized) => {
                let metrics = self.metrics();
                if let Some(term) = self.panes.get_mut(&resized.id) {
                    let size = (clamp(resized.cols), clamp(resized.rows));
                    term.vt.resize(size.0, size.1, cell_pixels(&metrics));
                    if let Some(marking) = term.marking.as_mut() {
                        marking.reflowed();
                    }
                    Terminals::hover_moved(term);
                }
            }
            TerminalEvent::Desync(desync) => {
                self.restart(desync.id.as_str(), None, tx.clock(), daemon)
            }
            TerminalEvent::Respawned(respawned) => self.restart(
                respawned.id.as_str(),
                Some(Policy::RelaunchRestore),
                tx.clock(),
                daemon,
            ),
            TerminalEvent::MessagesChanged(changed) => {
                self.messages_changed(changed.session_id.as_str())
            }
            TerminalEvent::Exited(exited) => {
                if let Some(term) = self.panes.get_mut(&exited.id) {
                    term.phase = Phase::Stopped;
                    term.holding_hidden_screen = false;
                    let notice = exit_notice(exited.exit_code, exited.signal.as_deref());
                    term.vt.write(format!("\r\n{notice}\r\n").as_bytes());
                    Terminals::wrote(term);
                }
            }
        }
    }

    fn restart(&mut self, id: &str, policy: Option<Policy>, now: f64, daemon: &Route) {
        let Some(term) = self
            .panes
            .get_mut(id)
            .filter(|t| !matches!(t.phase, Phase::Away | Phase::Paused))
        else {
            return;
        };
        let streaming = matches!(term.phase, Phase::Attaching(_) | Phase::Live);
        let reviving = matches!(
            term.phase,
            Phase::Attaching(Attaching {
                policy: Policy::Revive,
                ..
            })
        );
        match policy {
            None if !streaming => return,
            Some(_) if reviving => return,
            _ => {}
        }
        let (cols, rows) = term.vt.size();
        term.vt = themed(Vt::new(cols, rows), &self.theme);
        Terminals::forget_screen(term);
        term.watermark = None;
        term.stream = Stream::Attaching(Default::default());
        if !self.links.up(term.via) {
            term.phase = Phase::Waiting;
            return;
        }
        term.phase = Phase::Attaching(Attaching {
            policy: policy.unwrap_or(Policy::SameAppRemount),
            requested: None,
            started: now,
            relaid: false,
        });
        self.inbox.claim(id);
        let _ = daemon.send(&AttachSessionMessage {
            id: TerminalID::new(id),
            attach_policy: policy.map(attach_policy),
            ..AttachSessionMessage::new()
        });
    }

    fn attached(&mut self, result: AttachResultMessage, tx: &mut Tx, daemon: &Route) {
        let metrics = self.metrics();
        let Some(term) = self.panes.get_mut(&result.id) else {
            return;
        };
        let Phase::Attaching(attaching) = term.phase else {
            return;
        };
        let id = result.id.clone();
        if !result.success {
            let error = result.error.unwrap_or_default();
            let now = tx.clock();
            if result.retryable.unwrap_or(false) && now - attaching.started < ATTACH_RETRY_FOR {
                let at = now + ATTACH_RETRY;
                term.phase = Phase::Retrying { at, attaching };
                tx.wake_at(at);
                return;
            }
            term.holding_hidden_screen = false;
            term.phase = Phase::Stopped;
            term.watermark = None;
            term.vt
                .write(format!("\r\n[Failed to attach PTY: {error}]\r\n").as_bytes());
            self.held.take(id.as_str());
            return;
        }
        term.holding_hidden_screen = false;
        if result.running == Some(false)
            && let Some(screen) = &result.screen
        {
            term.phase = Phase::Stopped;
            term.vt = themed(Vt::new(clamp(screen.cols), clamp(screen.rows)), &self.theme);
            Terminals::forget_screen(term);
            let text = screen
                .text
                .trim_end()
                .replace("\r\n", "\n")
                .replace('\n', "\r\n");
            term.vt.write(text.as_bytes());
            Terminals::wrote(term);
            term.vt.take_responses();
            self.held.take(id.as_str());
            return;
        }
        let snapshot_bytes = result
            .snapshot
            .as_ref()
            .and_then(|s| base64_decode(&s.snapshot_b64));
        let attached =
            Attached {
                cols: result.cols.map(clamp),
                rows: result.rows.map(clamp),
                last_seq: result.last_seq.and_then(|s| u32::try_from(s).ok()),
                snapshot: result.snapshot.as_ref().zip(snapshot_bytes.as_deref()).map(
                    |(s, bytes)| Snapshot {
                        cols: clamp(s.cols),
                        rows: clamp(s.rows),
                        bytes,
                        format: s.format.as_deref(),
                    },
                ),
            };
        let queued = match std::mem::replace(&mut term.stream, Stream::Live { last_seq: 0 }) {
            Stream::Attaching(queue) => queue,
            Stream::Live { .. } => Default::default(),
        };
        let restore = attach::restore(
            &attached,
            attaching.policy,
            term.watermark,
            queued,
            SNAPSHOT_FORMAT,
        );
        let cell = cell_pixels(&metrics);
        let restored = restore.snapshot.and_then(Vt::restore);
        let decoded = restored.is_some();
        if let Some(vt) = restored {
            term.vt = themed(vt, &self.theme);
            Terminals::forget_screen(term);
            let seeded = result.snapshot.as_ref().and_then(|s| s.blocks.as_deref());
            Terminals::seed_blocks(term, seeded.unwrap_or_default());
            let placed = result
                .snapshot
                .as_ref()
                .and_then(|s| s.placements.as_deref());
            Terminals::seed_placements(term, placed.unwrap_or_default());
        }
        if let Some((cols, rows)) = restore.size {
            term.vt.resize(cols, rows, cell);
            if let Some(marking) = term.marking.as_mut() {
                marking.reflowed();
            }
            Terminals::hover_moved(term);
        }
        if restore.snapshot.is_some() && !decoded {
            for chunk in &restore.fallback {
                term.vt.write(&chunk.data);
                Terminals::wrote(term);
            }
            term.vt.take_clipboard_writes();
        }
        for chunk in &restore.write {
            term.vt.write(&chunk.data);
            copy_writes(term, tx);
            Terminals::wrote(term);
        }
        term.watermark = Some(restore.baseline);
        term.stream = Stream::Live {
            last_seq: restore.baseline,
        };
        answer(id.as_str(), term, daemon);
        if result.running == Some(false) {
            term.phase = Phase::Stopped;
            self.held.take(id.as_str());
            return;
        }
        term.phase = Phase::Live;
        for (input, trace) in self.held.take(id.as_str()) {
            let data = match input {
                Held::Bytes(data) => data,
                Held::Paste(text) => term.vt.encode_paste(&text),
            };
            let left = input_trace::hop_time();
            let socket_open = send_input(id.as_str(), &data, "user", Some(&trace), daemon);
            let write = Write {
                left,
                socket_open,
                connected: self.links.up(term.via),
                probe: None,
            };
            self.trace
                .lock()
                .unwrap()
                .sent(&trace, id.as_str(), write, tx.clock());
        }
        let at = term.sent_at;
        if attaching.relaid && attaching.policy != Policy::RelaunchRestore {
            term.sent_size = None;
            send_resize(id.as_str(), term, at, Pixels::Sent, daemon);
        } else if let Some(requested) = attaching.requested
            && attach::resize_after(requested, &attached, attaching.policy)
        {
            term.sent_size = None;
            send_resize(id.as_str(), term, at, Pixels::Left, daemon);
        }
    }

    pub(crate) fn discard_held(&mut self, id: &str) -> bool {
        !self.held.take(id).is_empty()
    }

    pub(crate) fn input(&mut self, id: &str, data: &[u8], trace: &TraceId, now: f64) -> Typed {
        let Some(term) = self.panes.get_mut(id) else {
            self.trace
                .lock()
                .unwrap()
                .decide(trace, id, Decision::NoTarget, now);
            return Typed::Nowhere;
        };
        let via = term.via;
        let daemon = &self.links.to(via);
        let outcome = match term.phase {
            Phase::Live => Decision::Sent,
            Phase::Waiting | Phase::Attaching(_) | Phase::Retrying { .. } | Phase::Paused => {
                self.held.hold(id, data, trace);
                Decision::Held
            }
            Phase::Away => Decision::Refused,
            Phase::Stopped => Decision::Stopped,
        };
        self.trace.lock().unwrap().decide(trace, id, outcome, now);
        match outcome {
            Decision::Sent => {
                let left = input_trace::hop_time();
                let socket_open = send_input(id, data, "user", Some(trace), daemon);
                let write = Write {
                    left,
                    socket_open,
                    connected: self.links.up(via),
                    probe: None,
                };
                self.trace.lock().unwrap().sent(trace, id, write, now);
            }
            Decision::Refused => return Typed::Refused,
            _ => {}
        }
        Typed::Taken
    }

    pub(crate) fn connected(&self) -> bool {
        self.links.up(Reach::Home)
    }

    pub(crate) fn rides(&self, id: &str) -> Reach {
        self.panes.get(id).map_or(Reach::Home, |t| t.via)
    }

    pub(crate) fn live(&self, id: &str) -> bool {
        self.panes
            .get(id)
            .is_some_and(|term| matches!(term.phase, Phase::Live))
    }

    pub(crate) fn encode_key(&mut self, id: &str, key: &KeyInput) -> Option<Vec<u8>> {
        Some(self.panes.get_mut(id)?.vt.encode_key(key))
    }

    pub(crate) fn stopped(&self, id: &str) -> bool {
        (self.panes.get(id)).is_some_and(|term| term.phase == Phase::Stopped)
    }

    pub(crate) fn encode_paste(&mut self, id: &str, text: &str) -> Option<Vec<u8>> {
        Some(self.panes.get_mut(id)?.vt.encode_paste(text))
    }

    pub(crate) fn pointer_moved(
        &mut self,
        id: &str,
        at: (f32, f32),
        held: bool,
        (mods, accelerator): (u8, bool),
        now: f64,
    ) -> bool {
        let pointing = self.hover(id, Some(at), accelerator);
        let metrics = self.metrics();
        let Some(term) = self.panes.get_mut(id) else {
            return pointing;
        };
        if term.pointer.at.replace(at) == Some(at) {
            return pointing;
        }
        if term.agent
            && self.links.up(term.via)
            && now - term.pointer.active_at >= POINTER_ACTIVITY_INTERVAL
        {
            term.pointer.active_at = now;
            let _ = self
                .links
                .to(term.via)
                .send(&TerminalPointerActivityMessage {
                    id: TerminalID::new(id),
                    ..TerminalPointerActivityMessage::new()
                });
        }
        let modes = term.vt.mouse_modes();
        let Some(cell) = cell_at(term, &metrics, at).filter(|_| term.phase != Phase::Away) else {
            return pointing;
        };
        if !modes.tracking || !mouse::reports_move(modes, term.pointer.reported, held) {
            return pointing;
        }
        let report = mouse::report(Action::Move, term.pointer.reported, cell, modes.sgr, mods);
        send_input(
            id,
            report.as_bytes(),
            "pointer",
            None,
            &self.links.to(term.via),
        );
        term.pointer.cell = Some(cell);
        pointing
    }

    pub(crate) fn pointer_left(&mut self, id: &str) -> bool {
        self.hover(id, None, false)
    }

    pub(crate) fn pointer_pressed(
        &mut self,
        id: &str,
        button: u8,
        at: (f32, f32),
        mods: u8,
    ) -> bool {
        let metrics = self.metrics();
        let Some(term) = self.panes.get_mut(id) else {
            return false;
        };
        let alt = mods & mouse::modifiers(false, true, false) != 0;
        if alt && button != mouse::SECONDARY {
            return false;
        }
        let modes = term.vt.mouse_modes();
        let Some(cell) =
            cell_at(term, &metrics, at).filter(|_| modes.tracking && term.phase != Phase::Away)
        else {
            return false;
        };
        let report = mouse::report(Action::Press, Some(button), cell, modes.sgr, mods);
        send_input(
            id,
            report.as_bytes(),
            "pointer",
            None,
            &self.links.to(term.via),
        );
        term.pointer.reported = Some(button);
        term.pointer.cell = Some(cell);
        true
    }

    pub(crate) fn pointer_released(&mut self, id: &str, at: Option<(f32, f32)>, mods: u8) {
        let metrics = self.metrics();
        let Some(term) = self.panes.get_mut(id) else {
            return;
        };
        let cell = at.and_then(|at| cell_at(term, &metrics, at));
        release(id, term, cell, mods, &self.links.to(term.via));
    }

    pub(crate) fn wheel(&mut self, id: &str, event: &WheelEvent, now: f64) -> bool {
        let metrics = self.metrics();
        let Some(term) = self.panes.get_mut(id) else {
            return false;
        };
        let (column_w, row_h) = term
            .layout
            .slot
            .map_or((metrics.cell_w, metrics.cell_h), |(_, scale)| {
                metrics.cell_points(scale)
            });
        let modes = term.vt.mouse_modes();
        let turn = match term.pointer.gesture.turn(event, column_w, now) {
            turn if modes.tracking => turn,
            _ => Turn::Rows(event.dy),
        };
        let cell = cell_at(term, &metrics, (event.x, event.y)).unwrap_or((0, 0));
        let input = match turn {
            Turn::Rows(dy) => {
                let lines = term.pointer.wheel.take(-dy / row_h);
                if !modes.tracking && !modes.alternate_screen {
                    if lines != 0 && Terminals::scroll_view(term, lines) {
                        self.undrawn = true;
                    }
                    return true;
                }
                mouse::wheel(lines, cell, modes)
            }
            Turn::Columns(dx) => {
                let columns = term.pointer.wheel_sideways.take(-dx / column_w);
                mouse::wheel_sideways(columns, cell, modes.sgr)
            }
        };
        if !input.is_empty() && term.phase != Phase::Away {
            Terminals::anchor_selection(term);
            let source = if modes.tracking { "pointer" } else { "user" };
            send_input(id, input.as_bytes(), source, None, &self.links.to(term.via));
        }
        true
    }

    pub fn screen_text(&mut self, id: &str) -> Option<Vec<String>> {
        let term = self.panes.get_mut(id)?;
        let mut grid = Grid::default();
        term.vt.sync(&mut grid);
        Some(grid.text_lines())
    }

    pub(crate) fn compose(&mut self, id: &str, text: &str) {
        self.preedit = Some((id.to_owned(), text.to_owned()));
    }

    pub(crate) fn end_composition(&mut self) {
        self.preedit = None;
    }

    pub(crate) fn size(&mut self, id: &str) -> Option<(u16, u16)> {
        self.panes.get_mut(id).map(|term| term.vt.size())
    }

    pub(crate) fn preedit(&self, id: &str) -> Option<&str> {
        self.preedit
            .as_ref()
            .filter(|(composing, _)| composing == id)
            .map(|(_, text)| text.as_str())
    }

    pub(crate) fn caret(&self, id: &str) -> Option<&Live<[f32; 4]>> {
        Some(&self.panes.get(id)?.caret)
    }

    pub(crate) fn cell_font(&self, id: &str) -> Option<(f32, f32)> {
        let metrics = self.metrics?;
        let term = self.panes.get(id)?;
        let h = term.caret.get()[3];
        let cell_h = term
            .layout
            .slot
            .map_or(metrics.cell_h, |(_, scale)| metrics.cell_points(scale).1);
        Some((FONT_SIZE * h / cell_h, h))
    }

    pub(crate) fn row_height(&self) -> Option<f32> {
        self.metrics.map(|metrics| metrics.cell_h)
    }

    pub(crate) fn shows(&self, id: &str) -> bool {
        self.panes.contains_key(id)
    }

    pub(crate) fn has_output(&self, id: &str) -> bool {
        self.panes
            .get(id)
            .is_some_and(|term| matches!(term.phase, Phase::Live | Phase::Stopped | Phase::Paused))
    }

    pub(crate) fn text(&mut self, id: &str) -> Option<String> {
        if !self.has_output(id) {
            return None;
        }
        let vt = &mut self.panes.get_mut(id)?.vt;
        let cols = vt.size().0;
        let rows = vt.history() + u32::from(vt.size().1);
        let lines: Vec<String> = (0..rows)
            .map(|row| vt.row_text(row, 0..cols).trim_end().to_owned())
            .collect();
        Some(lines.join("\n"))
    }

    /// The element terminal `id` draws in, with its screen's text while a screen reader listens.
    pub(crate) fn slot(&self, id: &str, scale: f32) -> El {
        let read = self
            .panes
            .get(id)
            .filter(|_| self.read_aloud.get().is_some());
        read.map_or_else(rune::el, |term| {
            let metrics = self.metrics.unwrap_or_else(|| Metrics::of(FONT_SIZE));
            term.grid.read_aloud(metrics.cell_points(scale))
        })
        .role("terminal")
    }

    /// Whether the view needs another build, as a screen reader reads the `redrawn` screens.
    pub(crate) fn heard(&self, redrawn: bool) -> bool {
        let read = self.read_aloud.get().filter(|_| redrawn);
        if let Some(times) = read {
            self.read_aloud.set(Some(times + 1));
        }
        read.is_some()
    }

    /// Whether a screen reader listens, as the view being built was told.
    pub(crate) fn listened_to(&self, listening: bool) {
        let times = self.read_aloud.get().unwrap_or(0);
        self.read_aloud.set(listening.then_some(times));
    }

    /// What a view that draws the terminals' text depends on.
    pub(crate) fn reads(&self) -> Option<u64> {
        self.read_aloud.get()
    }

    pub fn drawn_text(&self, id: &str) -> Option<Vec<String>> {
        Some(self.panes.get(id)?.grid.text_lines())
    }

    pub(crate) fn set_theme(&mut self, theme: TerminalColors) {
        if theme == self.theme {
            return;
        }
        self.theme = theme;
        self.undrawn = true;
        for term in self.panes.values_mut() {
            term.vt.set_theme(&theme);
        }
        if self.links.up(Reach::Home) && self.inbox.is_main() {
            send_theme(&theme, &self.links.to(Reach::Home));
        }
    }

    pub(crate) fn grids(&mut self) -> impl Iterator<Item = (u32, &Grid)> {
        self.undrawn = false;
        self.frame_asked = false;
        self.refresh_hovers();
        let theme = self.theme;
        let metrics = self.metrics();
        let finds = &self.finds;
        let images = &mut self.images;
        let ids = &mut self.ids;
        self.panes.iter_mut().map(move |(id, term)| {
            Terminals::bring_up_to_date(images, finds, ids, &theme, metrics, id.as_str(), term);
            (mark(id.as_str()), &term.grid)
        })
    }

    fn bring_up_to_date(
        images: &mut kitty::Images,
        finds: &HashMap<String, find::Finding>,
        ids: &mut ids::Ids,
        theme: &TerminalColors,
        metrics: Metrics,
        id: &str,
        term: &mut Term,
    ) {
        if Terminals::grid_follows_screen(term) && term.vt.sync(&mut term.grid) {
            term.view.ids = None;
        }
        let top = term.vt.view_top();
        let cell = term
            .layout
            .slot
            .map_or((0, 0), |(_, scale)| metrics.pixels((1, 1), scale));
        let placed = Terminals::kitty_images(images, id, term, top, cell);
        term.grid.set_images(placed, top);
        let mut overlays = Terminals::overlays(term, theme, finds.get(id));
        overlays.extend(Terminals::id_overlays(id, term, ids, theme));
        term.grid.set_overlays(overlays);
        term.scrolled_back = term.vt.scrolled_back();
    }

    fn grid_follows_screen(term: &Term) -> bool {
        term.synchronizing_since.is_none() && !term.holding_hidden_screen
    }

    pub(crate) fn echoes_drawn(&self) {
        self.trace.lock().unwrap().drawn(|id| {
            self.panes
                .get(id)
                .is_some_and(Terminals::grid_follows_screen)
        });
    }

    fn current(&mut self, id: &str) -> Option<&Term> {
        let metrics = self.metrics();
        let term = self.panes.get_mut(id)?;
        let theme = &self.theme;
        Terminals::bring_up_to_date(
            &mut self.images,
            &self.finds,
            &mut self.ids,
            theme,
            metrics,
            id,
            term,
        );
        Some(term)
    }

    pub(crate) fn fitted_for_other_scale(&self, scale: f32) -> impl Iterator<Item = &str> {
        self.panes
            .iter()
            .filter(move |(_, term)| {
                term.layout
                    .slot
                    .is_some_and(|(_, previous)| previous != scale)
            })
            .map(|(id, _)| id.as_str())
    }

    pub(crate) fn undrawn(&self) -> bool {
        self.undrawn
    }

    /// Asks for the frame that draws a changed screen, once until it comes: a window at rest
    /// draws no frame for a wake that left the view as it was.
    pub(crate) fn ask_for_frame(&mut self, tx: &mut Tx) {
        if self.undrawn && !self.frame_asked {
            self.frame_asked = true;
            draw_even_when_resting(tx);
        }
    }

    /// Holds back the frame a key sent to terminal `id` would draw, so the key's echo comes in
    /// that frame and not in the one after it.
    pub(crate) fn wait_for_echo(&self, id: &str, tx: &mut Tx) {
        if self.live(id) && !self.undrawn {
            tx.hold_frame(ECHO_WAIT);
        }
    }

    pub fn screen_size(&mut self, id: &str) -> Option<(u16, u16)> {
        Some(self.panes.get_mut(id)?.vt.size())
    }
}

fn draw_even_when_resting(tx: &mut Tx) {
    tx.wake_after(std::time::Duration::ZERO);
}

fn copy_writes(term: &mut Term, tx: &mut Tx) {
    for text in term.vt.take_clipboard_writes() {
        tx.copy(text);
    }
}

fn answer(id: &str, term: &mut Term, daemon: &Route) {
    let replies = responses::without_daemon_owned(&term.vt.take_responses());
    if !replies.is_empty() {
        send_input(id, &replies, "response", None, daemon);
    }
}

fn place_caret(term: &mut Term, metrics: &Metrics) {
    if let Some((slot, scale)) = term.layout.slot {
        let rect = metrics.cell_rect(term.vt.size(), slot, scale, term.vt.cursor());
        term.caret.set(rect);
    }
}

fn cell_at(term: &mut Term, metrics: &Metrics, at: (f32, f32)) -> Option<(u16, u16)> {
    let (slot, scale) = term.layout.slot?;
    metrics.cell_at(term.vt.size(), slot, scale, at)
}

fn release(id: &str, term: &mut Term, cell: Option<(u16, u16)>, mods: u8, daemon: &Route) {
    let Some(button) = term.pointer.reported.take() else {
        return;
    };
    if term.phase == Phase::Away {
        return;
    }
    let Some(cell) = cell.or(term.pointer.cell.take()) else {
        return;
    };
    let sgr = term.vt.mouse_modes().sgr;
    let report = mouse::report(Action::Release, Some(button), cell, sgr, mods);
    send_input(id, report.as_bytes(), "pointer", None, daemon);
}

fn send_input(
    id: &str,
    data: &[u8],
    source: &'static str,
    trace: Option<&TraceId>,
    daemon: &Route,
) -> bool {
    daemon
        .send(&PtyInputMessage {
            id: TerminalID::new(id),
            data: String::from_utf8_lossy(data).into_owned(),
            source: Some(source.into()),
            trace_id: trace.cloned(),
            ..PtyInputMessage::new()
        })
        .is_ok()
}

pub(crate) fn append_capped(path: &std::path::Path, line: &str, at_ms: i64) -> std::io::Result<()> {
    use std::io::Write;
    const LOG_CAP_BYTES: u64 = 8 * 1024 * 1024;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let size = std::fs::metadata(path).map_or(0, |m| m.len());
    let full = size + line.len() as u64 > LOG_CAP_BYTES;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(!full)
        .write(true)
        .truncate(full)
        .open(path)?;
    if full {
        writeln!(
            file,
            "{}",
            serde_json::json!({ "at": at_ms, "kind": "rotate" })
        )?;
    }
    file.write_all(line.as_bytes())
}

fn attach_policy(policy: Policy) -> AttachPolicy {
    match policy {
        Policy::SameAppRemount => AttachPolicy::SameAppRemount,
        Policy::Revive => AttachPolicy::Revive,
        Policy::RelaunchRestore => AttachPolicy::RelaunchRestore,
    }
}

fn send_attach(id: &str, term: &mut Term, attaching: Attaching, daemon: &Route) {
    let revive = attaching.policy == Policy::Revive;
    let size = term.layout.tile.map(|t| t.size).filter(|_| revive);
    let _ = daemon.send(&AttachSessionMessage {
        id: TerminalID::new(id),
        attach_policy: Some(attach_policy(attaching.policy)),
        cols: size.map(|s| i64::from(s.0)),
        rows: size.map(|s| i64::from(s.1)),
        ..AttachSessionMessage::new()
    });
    term.phase = Phase::Attaching(attaching);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pixels {
    Sent,
    Left,
}

fn send_resize(id: &str, term: &mut Term, now: f64, pixels: Pixels, daemon: &Route) {
    term.resize_due = None;
    let Some(tile) = term.layout.tile else {
        return;
    };
    if term.sent_size == Some(tile.size) {
        return;
    }
    term.sent_size = Some(tile.size);
    term.sent_at = now;
    let px = |n: u32| (pixels == Pixels::Sent).then_some(i64::from(n));
    let _ = daemon.send(&PtyResizeMessage {
        id: TerminalID::new(id),
        cols: i64::from(tile.size.0),
        rows: i64::from(tile.size.1),
        xpixel: px(tile.pixels.0),
        ypixel: px(tile.pixels.1),
        ..PtyResizeMessage::new()
    });
}

fn mid_layout(
    size: (u16, u16),
    grid: (u16, u16),
    (w, h): (f32, f32),
    scale: f32,
    metrics: &Metrics,
) -> bool {
    let unusable = |(cols, rows): (u16, u16)| cols < AGENT_USABLE.0 || rows < AGENT_USABLE.1;
    if !unusable(size) {
        return false;
    }
    let (cell_w, cell_h) = metrics.cell_points(scale);
    let overflows = f32::from(grid.1) * cell_h > h + 1.0 || f32::from(grid.0) * cell_w > w + 1.0;
    let shrinks = size.0 < grid.0 || size.1 < grid.1;
    !overflows && !(unusable(grid) && !shrinks)
}

fn clamp(n: i64) -> u16 {
    n.clamp(1, i64::from(u16::MAX)) as u16
}

fn cell_pixels(metrics: &Metrics) -> (u32, u32) {
    (metrics.cell_w as u32, metrics.cell_h as u32)
}

fn exit_notice(code: i64, signal: Option<&str>) -> String {
    let signal = signal.map(str::trim).filter(|s| !s.is_empty());
    let signal = match signal {
        Some(s) => Some(if s.to_ascii_uppercase().starts_with("SIG") {
            s.to_ascii_uppercase()
        } else {
            format!("SIG{}", s.to_ascii_uppercase())
        }),
        None => match code {
            129 => Some("SIGHUP".into()),
            130 => Some("SIGINT".into()),
            143 => Some("SIGTERM".into()),
            _ => None,
        },
    };
    let graceful = signal
        .as_deref()
        .is_some_and(|s| matches!(s, "SIGHUP" | "SIGINT" | "SIGTERM"));
    if (code == 0 && signal.is_none()) || graceful {
        "[Session ended]".into()
    } else {
        format!("[Process exited with code {code}]")
    }
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(text).ok()
}

fn themed(mut vt: Vt, theme: &TerminalColors) -> Vt {
    vt.set_theme(theme);
    vt
}

fn send_theme(theme: &TerminalColors, daemon: &Route) {
    let _ = daemon.send(&SetTerminalThemeMessage {
        foreground: to_hex(theme.fg),
        background: to_hex(theme.bg),
        cursor: to_hex(theme.cursor),
        ansi_palette: theme.ansi.iter().map(|&c| to_hex(c)).collect(),
        ..SetTerminalThemeMessage::new()
    });
}
