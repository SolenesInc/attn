use std::collections::HashMap;
use std::sync::MutexGuard;
use std::time::Duration;

use attn_client::{Connection, TileKey};
use attn_protocol::FileOpenMessage;
use attn_ui::Tokens;
use attn_ui::blocks::{Inline, PlayerFrame, Refusal, Stack};
use attn_ui::system::{
    Button, IconSize, Look as ButtonLook, Size, Type, icon_button, keys_hint, words,
};
use rune::{
    Drag, El, Icon, Key, KeyEvent, KeyPlatform, Live, Phase, Player, PlayerState, SurfaceFit, Tx,
    col, el, row,
};

use crate::State;
use crate::desktop::layout::LeafKind;
use crate::focus::{FocusReturn, Overlay};
use crate::visibility::SurfaceVisibility;

pub(crate) const KIND: &str = "video";
const SETTING: &str = "video_player_enabled";
pub(crate) const PANEL: &str = "asks.panel.video";
const FULL: &str = "player.full-screen";

const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 1.5, 2.0];
const AS_RECORDED: usize = 2;
const LEAP: f64 = 5.0;
/// A jump on the Mac landed in 0.02 to 0.07 s from the disk and in 0.5 to 1.0 s at 250 kB/s.
const JUMP_IS_SLOW: f64 = 0.2;
const JUMP_LOOK: f64 = 0.05;
/// Reading the strip's 11 words takes 2.8 s at 240 words a minute.
const STRIP_RESTS: f64 = 3.0;
const FRAME: f64 = 1.0 / 60.0;
const USUAL_SIZE: (u32, u32) = (16, 9);

const LINE: f32 = 14.0;
const THUMB: f32 = 12.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Recording {
    pub(crate) host: Option<String>,
    pub(crate) path: String,
}

impl Recording {
    fn of_params(params: &str) -> Option<Recording> {
        Some(Recording {
            host: crate::markdown::host_from_params(params),
            path: crate::markdown::path_from_params(params)?,
        })
    }

    fn params(&self) -> String {
        match &self.host {
            Some(host) => serde_json::json!({ "host": host, "path": self.path }).to_string(),
            None => self.path.clone(),
        }
    }

    fn tile(&self) -> String {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        self.hash(&mut hasher);
        format!("tile-video-{:016x}", hasher.finish())
    }

    fn address(&self) -> attn_protocol::FileAddress {
        super::on_machine(self.host.clone(), self.path.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Place {
    Tile(TileKey),
    Ask { ask: String, recording: Recording },
}

impl Place {
    fn key(&self, part: &str) -> String {
        match self {
            Place::Tile(tile) => format!("player.{}.{part}", tile.tile),
            Place::Ask { .. } => format!("player.asks.{part}"),
        }
    }
}

#[derive(Default)]
pub(crate) struct Videos {
    by_place: HashMap<Place, Video>,
    revision: u64,
}

enum Look {
    Unasked,
    Asked,
    Refused(String),
    Held(Player),
}

struct Jump {
    to: Option<f64>,
    since: Option<f64>,
    slow: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Loading,
    Failed(String),
    Ready,
}

#[derive(Clone, Default, PartialEq)]
struct Drawn {
    stage: Stage,
    held: bool,
    playing: bool,
    waiting: bool,
    full: bool,
    pointer: bool,
    size: (u32, u32),
    time: String,
}

impl Drawn {
    fn away(&self) -> bool {
        self.stage == Stage::Ready && self.playing && !self.pointer && !self.full
    }
}

#[derive(Clone)]
struct Bar {
    width: f32,
    played: Live<[f32; 4]>,
    rest: Live<[f32; 4]>,
    thumb: Live<[f32; 4]>,
}

impl Default for Bar {
    fn default() -> Self {
        Bar {
            width: 0.0,
            played: Live::new([0.0; 4]),
            rest: Live::new([0.0; 4]),
            thumb: Live::new([0.0; 4]),
        }
    }
}

struct Video {
    look: Look,
    /// The profile the look's file was asked in. Its ticket ends as the app leaves that profile.
    profile: Option<String>,
    disconnected: bool,
    /// Since when the recording's own machine was connected as the look's file was asked for.
    reached: Option<String>,
    /// Whether its tile or panel has shown it since it was opened or its profile was left.
    placed: bool,
    wanted: bool,
    at: f64,
    speed: usize,
    stepped: bool,
    jump: Option<Jump>,
    dragging: bool,
    pointer: bool,
    full: bool,
    bar: Bar,
    drawn: Drawn,
}

impl Default for Video {
    fn default() -> Self {
        Video {
            look: Look::Unasked,
            profile: None,
            disconnected: false,
            reached: None,
            placed: false,
            wanted: false,
            at: 0.0,
            speed: AS_RECORDED,
            stepped: false,
            jump: None,
            dragging: false,
            pointer: false,
            full: false,
            bar: Bar::default(),
            drawn: Drawn::default(),
        }
    }
}

fn clock(seconds: f64) -> String {
    let whole = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (whole / 3600, whole / 60 % 60, whole % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

impl Video {
    fn stage(&self) -> Stage {
        match &self.look {
            Look::Unasked | Look::Asked => Stage::Loading,
            Look::Refused(why) => Stage::Failed(why.clone()),
            Look::Held(player) => match player.state() {
                PlayerState::Failed(why) => Stage::Failed(why),
                PlayerState::Loading => Stage::Loading,
                _ if player.duration().is_none() => Stage::Loading,
                _ => Stage::Ready,
            },
        }
    }

    fn ready(&self) -> Option<&Player> {
        match &self.look {
            Look::Held(player) if self.stage() == Stage::Ready => Some(player),
            _ => None,
        }
    }

    fn position(&self, player: &Player) -> f64 {
        let landing = self.jump.as_ref().and_then(|jump| jump.to);
        landing.unwrap_or_else(|| match player.presented_time() {
            Some(shown) if self.stepped => shown,
            _ => player.time(),
        })
    }

    fn hold(&mut self, player: Player, waker: rune::Waker) {
        player.set_muted(false);
        player.set_rate(SPEEDS[self.speed] as f32);
        player.set_waker(waker);
        if self.at > 0.0 {
            player.seek(self.at);
        }
        self.look = Look::Held(player);
    }

    fn start(&mut self, at: Option<f64>) {
        self.wanted = true;
        if let Some(at) = at {
            self.at = at;
            self.leap_to(at);
        }
        if let Some(player) = self.ready() {
            player.play();
        }
    }

    fn leap_to(&mut self, to: f64) {
        let Some(player) = self.ready() else {
            return;
        };
        let to = to.clamp(0.0, player.duration().unwrap_or(0.0));
        player.seek(to);
        self.stepped = false;
        self.jump = Some(Jump {
            to: Some(to),
            since: None,
            slow: false,
        });
    }

    fn leap(&mut self, by: f64) {
        if let Some(player) = self.ready() {
            self.leap_to(self.position(player) + by);
        }
    }

    fn toggle(&mut self) {
        let Some(player) = self.ready() else {
            return;
        };
        let plays = !player.is_playing();
        if plays {
            player.play();
            self.stepped = false;
        } else {
            player.pause();
        }
        self.wanted = plays;
    }

    fn step(&mut self, frames: i32) {
        let Some(player) = self.ready() else {
            return;
        };
        player.step(frames);
        self.wanted = false;
        self.stepped = true;
        self.jump = Some(Jump {
            to: None,
            since: None,
            slow: false,
        });
    }

    fn change_speed(&mut self, by: isize) {
        self.speed = self.speed.saturating_add_signed(by).min(SPEEDS.len() - 1);
        if let Look::Held(player) = &self.look {
            player.set_rate(SPEEDS[self.speed] as f32);
        }
    }

    fn drag(&mut self, drag: &Drag) {
        let Some(player) = self.ready().cloned() else {
            return;
        };
        let along = (drag.x - THUMB / 2.0) / (drag.w - THUMB).max(1.0);
        let to = f64::from(along.clamp(0.0, 1.0)) * player.duration().unwrap_or(0.0);
        self.dragging = drag.phase != Phase::Up;
        if self.dragging {
            if !player.is_seeking() {
                player.seek_fast(to);
            }
            self.stepped = false;
            self.jump = Some(Jump {
                to: Some(to),
                since: None,
                slow: false,
            });
        } else {
            self.leap_to(to);
        }
    }

    fn again(&mut self) {
        self.look = Look::Unasked;
        self.jump = None;
        self.dragging = false;
    }

    fn renew(&mut self, profile: &str) {
        let left = self.profile.as_deref().is_some_and(|own| own != profile);
        self.placed &= !left;
        if left || self.disconnected {
            self.disconnected = false;
            self.again();
        }
    }

    fn stuck(&self) -> bool {
        match &self.look {
            Look::Held(player) if self.ready().is_some() => {
                player.is_waiting() || (player.is_seeking() && !self.dragging)
            }
            Look::Held(_) | Look::Refused(_) => true,
            Look::Unasked | Look::Asked => false,
        }
    }

    fn follow(&mut self, seen: bool, now: f64) -> Option<f64> {
        let Look::Held(player) = &self.look else {
            return None;
        };
        let player = player.clone();
        if player.state() == PlayerState::Ended {
            self.wanted = false;
        }
        if !seen {
            if player.is_playing() {
                player.pause();
            }
            if let Some(jump) = &mut self.jump {
                jump.since = None;
            }
            return None;
        }
        if self.wanted && !player.is_playing() {
            player.play();
        }
        let landing = self.follow_jump(&player, now);
        let moving = player.state() == PlayerState::Playing && !player.is_waiting();
        let moves = moving.then(|| self.until_next_look(&player));
        [landing, moves].into_iter().flatten().reduce(f64::min)
    }

    fn follow_jump(&mut self, player: &Player, now: f64) -> Option<f64> {
        if self.dragging {
            return None;
        }
        let jump = self.jump.as_mut()?;
        if !player.is_seeking() {
            self.jump = None;
            return None;
        }
        let since = *jump.since.get_or_insert(now);
        jump.slow = now - since >= JUMP_IS_SLOW;
        Some(JUMP_LOOK)
    }

    fn until_next_look(&self, player: &Player) -> f64 {
        let position = self.position(player);
        let second = 1.0 - position.fract();
        let point = player.duration().unwrap_or(0.0) / f64::from(self.bar.width.max(1.0));
        (second.min(point) / SPEEDS[self.speed]).max(FRAME)
    }

    fn redraw(&mut self) -> bool {
        let mut drawn = Drawn {
            stage: self.stage(),
            held: matches!(self.look, Look::Held(_)),
            full: self.full,
            pointer: self.pointer,
            size: self.drawn.size,
            ..Drawn::default()
        };
        drawn.time = self.time();
        if let Some(player) = self.ready() {
            let at = self.position(player);
            let total = player.duration().unwrap_or(0.0);
            drawn.playing = player.is_playing();
            let landing = self.jump.as_ref().is_some_and(|jump| jump.slow);
            drawn.waiting = landing || player.is_waiting();
            drawn.size = player.natural_size().unwrap_or(USUAL_SIZE);
            self.at = at;
            self.draw_bar(at, total, drawn.away());
        }
        let changed = drawn != self.drawn;
        self.drawn = drawn;
        changed
    }

    fn time(&self) -> String {
        let Some(player) = self.ready() else {
            return "0:00 / –:––".to_owned();
        };
        let (at, total) = (self.position(player), player.duration().unwrap_or(0.0));
        let speed = match SPEEDS[self.speed] {
            1.0 => String::new(),
            speed => format!("{speed}× · "),
        };
        let at = if self.stepped {
            let hundredths = (at * 100.0).round();
            format!("{}.{:02}", clock(hundredths / 100.0), hundredths % 100.0)
        } else {
            clock(at)
        };
        format!("{speed}{at} / {}", clock(total))
    }

    fn draw_bar(&self, at: f64, total: f64, away: bool) {
        let share = if total > 0.0 {
            (at / total).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let (thumb, thick) = if away { (0.0, 2.0) } else { (THUMB, 4.0) };
        let across = (self.bar.width - thumb).max(0.0);
        let (played, top) = (across * share, (LINE - thick) / 2.0);
        self.bar.played.set([0.0, top, played, thick]);
        self.bar
            .rest
            .set([played + thumb, top, across - played, thick]);
        self.bar
            .thumb
            .set([played, (LINE - THUMB) / 2.0, thumb, THUMB]);
    }
}

pub(crate) struct Full {
    place: Place,
    moved: f64,
    strip: bool,
}

fn videos(state: &State) -> MutexGuard<'_, Videos> {
    state.shared.videos.lock().unwrap()
}

pub(crate) fn enabled(state: &State) -> bool {
    crate::setting::on(&state.facts.settings, SETTING) && on_a_mac()
}

fn on_a_mac() -> bool {
    attn_ui::platform() == KeyPlatform::Mac
}

pub(crate) fn revision(state: &State) -> u64 {
    videos(state).revision
}

pub(crate) fn loading(state: &State, tile: &TileKey) -> bool {
    enabled(state)
        && (videos(state).by_place.get(&Place::Tile(tile.clone())))
            .is_none_or(|video| video.stage() == Stage::Loading)
}

pub(super) fn open_in_ask(
    state: &mut State,
    ask: &str,
    recording: Recording,
    at: Option<f64>,
    tx: &mut Tx,
) {
    let reference = crate::asks::panel::Reference::Video(recording.clone());
    crate::asks::panel::open_in(state, ask, reference, tx);
    let place = Place::Ask {
        ask: ask.to_owned(),
        recording,
    };
    start(state, place, at, tx);
    if crate::asks::panel::shown_ask(state).as_deref() == Some(ask) {
        take_panel_keys(tx);
    }
}

pub(crate) fn position_in_ask(state: &State, ask: &str, recording: &Recording) -> Option<f64> {
    let place = Place::Ask {
        ask: ask.to_owned(),
        recording: recording.clone(),
    };
    let videos = videos(state);
    let video = videos.by_place.get(&place)?;
    Some(video.position(video.ready()?))
}

pub(super) fn open(
    state: &mut State,
    recording: Recording,
    at: Option<f64>,
    beside: Option<TileKey>,
    tx: &mut Tx,
) {
    if state.window.tile.is_some() {
        let open =
            move |state: &mut State, tx: &mut Tx| open_in_tile(state, recording, at, beside, tx);
        crate::desktop::to_main(state, Box::new(open));
        crate::frame::raise_main();
        return;
    }
    open_in_tile(state, recording, at, beside, tx);
}

fn open_in_tile(
    state: &mut State,
    recording: Recording,
    at: Option<f64>,
    beside: Option<TileKey>,
    tx: &mut Tx,
) {
    let (desktop, anchor) = match beside {
        Some(beside) => (Some(beside.desktop), Some(beside.tile)),
        None => (state.facts.current_desktop().map(|d| d.id.clone()), None),
    };
    let Some(desktop) = desktop else {
        let said = "No desktop shows, to put the video's tile on".to_owned();
        return state.window.notify(said, tx);
    };
    let shown = (state.facts.desktops.iter())
        .find(|d| d.id == desktop)
        .and_then(|d| {
            (d.leaves().into_iter())
                .find(|leaf| recording_of(leaf).as_ref() == Some(&recording))
                .map(|leaf| leaf.id.clone())
        });
    let place = Place::Tile(TileKey {
        desktop: desktop.clone(),
        tile: shown.clone().unwrap_or_else(|| recording.tile()),
    });
    let docked = crate::desktop::Docked {
        desktop,
        anchor,
        tile: recording.tile(),
        kind: KIND,
        params: recording.params(),
        refused: "Could not open the video",
    };
    start(state, place, at, tx);
    crate::shell::uncover_tiles(state, tx);
    crate::desktop::show_or_dock(state, shown, docked, tx);
}

fn start(state: &mut State, place: Place, at: Option<f64>, tx: &mut Tx) {
    (videos(state).by_place.entry(place.clone())).or_default();
    control(state, &place, |video| video.start(at));
    tx.wake_after(Duration::ZERO);
}

fn recording_of(leaf: &crate::desktop::layout::Leaf) -> Option<Recording> {
    match &leaf.kind {
        LeafKind::Tile {
            kind,
            params: Some(params),
            ..
        } if kind == KIND => Recording::of_params(params),
        _ => None,
    }
}

fn control(state: &State, place: &Place, act: impl FnOnce(&mut Video)) -> bool {
    let mut videos = videos(state);
    let Some(video) = videos.by_place.get_mut(place) else {
        return false;
    };
    act(video);
    let changed = video.redraw();
    videos.revision += u64::from(changed);
    changed
}

fn is_of_this_window(state: &State, place: &Place) -> bool {
    match (place, &state.window.tile) {
        (Place::Tile(tile), Some(window)) => {
            window.desktop == tile.desktop && window.leaf == tile.tile
        }
        (Place::Tile(tile), None) => !crate::desktop::is_popped(state, &tile.desktop, &tile.tile),
        (Place::Ask { .. }, window) => window.is_none(),
    }
}

struct Shown {
    place: Place,
    recording: Recording,
    seen: bool,
}

fn shown(state: &State, vis: &SurfaceVisibility) -> Vec<Shown> {
    let mut shown = Vec::new();
    if let Some((desktop, leaves)) = vis.bodies(&state.facts) {
        for leaf in desktop.leaves() {
            if let Some(recording) = recording_of(leaf)
                && leaves.contains(&leaf.id)
            {
                shown.push(Shown {
                    place: Place::Tile(TileKey {
                        desktop: desktop.id.clone(),
                        tile: leaf.id.clone(),
                    }),
                    recording,
                    seen: !vis.unseen_leaves.contains(&leaf.id),
                });
            }
        }
    }
    if vis.window_visible
        && let Some((ask, recording)) = crate::asks::panel::shown_video(state)
    {
        shown.push(Shown {
            place: Place::Ask {
                ask,
                recording: recording.clone(),
            },
            recording,
            seen: true,
        });
    }
    shown
}

fn forget_closed(state: &State, videos: &mut Videos) {
    let facts = &state.facts;
    videos.by_place.retain(|place, video| {
        let shows = match place {
            Place::Tile(tile) => (facts.desktops.iter())
                .filter(|d| d.profile_id == facts.profiles.selected && d.id == tile.desktop)
                .flat_map(|d| d.leaves())
                .any(|leaf| leaf.id == tile.tile && recording_of(leaf).is_some()),
            Place::Ask { ask, recording } => crate::asks::panel::holds_video(state, ask, recording),
        };
        let closed = video.placed && !shows;
        video.placed |= shows;
        !closed
    });
}

fn connected_since(state: &State, recording: &Recording) -> Option<String> {
    let host = recording.host.as_ref()?;
    let outpost = (state.facts.outposts.iter()).find(|outpost| outpost.id == *host)?;
    (outpost.state == "connected").then(|| outpost.state_since.clone())
}

pub(crate) fn disconnected(state: &State) {
    for (place, video) in &mut videos(state).by_place {
        if is_of_this_window(state, place) {
            video.disconnected = true;
        }
    }
}

pub(crate) fn moved(state: &State) {
    let mut videos = videos(state);
    for (from, to) in state.facts.moved_tiles.iter() {
        if let Some(video) = videos.by_place.remove(&Place::Tile(from.clone())) {
            videos.by_place.insert(Place::Tile(to.clone()), video);
        }
    }
}

pub(crate) fn follow(state: &mut State, now: f64, vis: &SurfaceVisibility, tx: &mut Tx) -> bool {
    let shown = if enabled(state) {
        shown(state, vis)
    } else {
        Vec::new()
    };
    if shown.is_empty() && videos(state).by_place.is_empty() {
        return false;
    }
    let full = state.pictures.full_video.as_ref().map(|f| f.place.clone());
    let mut asked = Vec::new();
    let mut next: Option<f64> = None;
    let mut changed = false;
    {
        let mut videos = videos(state);
        let profile = &state.facts.profiles.selected;
        let connected = state.facts.connection == Connection::Connected;
        if connected {
            for (place, video) in &mut videos.by_place {
                if is_of_this_window(state, place) {
                    video.renew(profile);
                }
            }
        }
        if state.window.tile.is_none() {
            forget_closed(state, &mut videos);
        }
        if connected {
            for Shown {
                place, recording, ..
            } in &shown
            {
                let video = videos.by_place.entry(place.clone()).or_default();
                let reached = connected_since(state, recording);
                if video.reached != reached && video.stuck() {
                    video.again();
                }
                if matches!(video.look, Look::Unasked) {
                    video.look = Look::Asked;
                    video.reached = reached;
                    video.profile = Some(profile.clone());
                    asked.push((place.clone(), recording.clone()));
                }
            }
        }
        for (place, video) in &mut videos.by_place {
            if !is_of_this_window(state, place) {
                continue;
            }
            let seen = shown
                .iter()
                .any(|shown| shown.seen && shown.place == *place);
            video.full = full.as_ref() == Some(place);
            let wait = video.follow(seen, now);
            next = [next, wait].into_iter().flatten().reduce(f64::min);
            changed |= video.redraw();
        }
        videos.revision += u64::from(changed);
    }
    for (place, recording) in asked {
        ask(state, place, &recording, tx);
    }
    let strip = follow_full(state, now, tx);
    if let Some(next) = [next, strip.wait].into_iter().flatten().reduce(f64::min) {
        tx.wake_after(Duration::from_secs_f64(next));
    }
    changed | strip.changed
}

fn ask(state: &mut State, place: Place, recording: &Recording, tx: &mut Tx) {
    let address = recording.address();
    state.ask(
        |request_id| FileOpenMessage {
            address,
            request_id,
            ..FileOpenMessage::new()
        },
        move |state, answer, _| {
            let url = super::found(answer).and_then(|file| {
                let daemon = (state.daemon.daemon()).ok_or("not connected to the daemon")?;
                Ok(format!("http://{daemon}/file/{}", file.ticket))
            });
            let waker = state.shared.waker();
            control(state, &place, |video| match url {
                Ok(url) => video.hold(Player::url(url), waker),
                Err(why) => video.look = Look::Refused(why),
            });
        },
        tx,
    );
}

#[derive(Default)]
struct Strip {
    changed: bool,
    wait: Option<f64>,
}

fn follow_full(state: &mut State, now: f64, tx: &mut Tx) -> Strip {
    let Some(full) = &state.pictures.full_video else {
        return Strip::default();
    };
    let playing = {
        let videos = videos(state);
        (videos.by_place.get(&full.place))
            .filter(|video| {
                let selected = &state.facts.profiles.selected;
                is_of_this_window(state, &full.place)
                    && video.profile.as_ref().is_none_or(|own| own == selected)
            })
            .map(|video| video.drawn.playing && !video.dragging)
    };
    let Some(playing) = playing else {
        close_full(state, tx);
        return Strip {
            changed: true,
            wait: None,
        };
    };
    let Some(full) = &mut state.pictures.full_video else {
        return Strip::default();
    };
    let rested = now - full.moved;
    let strip = !playing || rested < STRIP_RESTS;
    let changed = strip != full.strip;
    full.strip = strip;
    Strip {
        changed,
        wait: (strip && playing).then_some(STRIP_RESTS - rested),
    }
}

fn toggle_full(state: &mut State, place: &Place, tx: &mut Tx) {
    if state.pictures.full_video.is_some() {
        return close_full(state, tx);
    }
    state.pictures.full_video = Some(Full {
        place: place.clone(),
        moved: tx.clock(),
        strip: true,
    });
    let back = FocusReturn::from_tx(tx);
    state
        .window
        .open_overlay_focus(Overlay::VideoPlayer, FULL, false, back, tx);
}

fn close_full(state: &mut State, tx: &mut Tx) {
    state.pictures.full_video = None;
    state.window.pop_overlay(Overlay::VideoPlayer, tx);
}

fn stir_strip(state: &mut State, now: f64) -> bool {
    let Some(full) = &mut state.pictures.full_video else {
        return false;
    };
    full.moved = now;
    !std::mem::replace(&mut full.strip, true)
}

fn take_panel_keys(tx: &mut Tx) {
    if !tx.focus_within(PANEL) {
        tx.focus_when_shown(PANEL, false);
    }
}

pub(crate) fn give_panel_keys(state: &State, tx: &mut Tx) -> bool {
    let shows = crate::asks::panel::shown_video(state).is_some();
    if shows {
        take_panel_keys(tx);
    }
    shows
}

fn key(state: &mut State, place: &Place, event: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = event.mods;
    if mods.cmd || mods.ctrl || mods.alt || mods.logo {
        return false;
    }
    let act: fn(&mut Video) = match &event.key {
        Key::Left if !mods.shift => |video| video.leap(-LEAP),
        Key::Right if !mods.shift => |video| video.leap(LEAP),
        Key::Text(typed) => match typed.as_str() {
            " " => Video::toggle,
            "," => |video| video.step(-1),
            "." => |video| video.step(1),
            "[" => |video| video.change_speed(-1),
            "]" => |video| video.change_speed(1),
            "f" => {
                toggle_full(state, place, tx);
                return true;
            }
            _ => return false,
        },
        _ => return false,
    };
    control(state, place, act);
    stir_strip(state, tx.clock());
    true
}

pub(crate) fn tile_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.text_focused() || !state.window.tiles_in_front() || !enabled(state) {
        return false;
    }
    let held = state.window.acting(&state.facts).and_then(|(desktop, id)| {
        let shows = (desktop.leaves().into_iter())
            .any(|leaf| leaf.id == id && recording_of(leaf).is_some());
        shows.then(|| {
            Place::Tile(TileKey {
                desktop: desktop.id.clone(),
                tile: id,
            })
        })
    });
    held.is_some_and(|place| key(state, &place, event, tx))
}

struct Drawing<'t> {
    place: Place,
    player: Option<Player>,
    drawn: Drawn,
    bar: Bar,
    time: String,
    t: &'t Tokens,
}

impl<'t> Drawing<'t> {
    fn of(state: &State, place: Place, t: &'t Tokens) -> Drawing<'t> {
        let videos = videos(state);
        let loading = Video::default();
        let video = videos.by_place.get(&place).unwrap_or(&loading);
        Drawing {
            player: match &video.look {
                Look::Held(player) => Some(player.clone()),
                _ => None,
            },
            drawn: video.drawn.clone(),
            bar: video.bar.clone(),
            time: video.time(),
            place,
            t,
        }
    }

    fn key(&self, part: &str) -> String {
        let part = if self.drawn.full {
            format!("full.{part}")
        } else {
            part.to_owned()
        };
        self.place.key(&part)
    }

    fn opening(&self) -> bool {
        self.drawn.stage != Stage::Ready
    }

    fn quiet(&self, part: El) -> El {
        if self.drawn.away() {
            part.opacity(0.0)
        } else {
            part
        }
    }

    fn button(
        &self,
        part: &str,
        label: &str,
        glyph: &'static Icon,
        press: impl Fn(&mut State, &Place, &mut Tx) + 'static,
    ) -> El {
        let place = self.place.clone();
        icon_button(self.key(part), label, glyph, IconSize::Large)
            .disabled(self.opening())
            .ink(self.t.text_primary)
            .on_press(move |state: &mut State, tx: &mut Tx| press(state, &place, tx))
            .build(self.t)
            .into()
    }

    fn play(&self) -> El {
        let (glyph, label) = if self.drawn.playing {
            (&attn_ui::icon::PAUSE, "Pause")
        } else {
            (&attn_ui::icon::PLAY, "Play")
        };
        self.button("play", label, glyph, |state, place, _| {
            control(state, place, Video::toggle);
        })
    }

    fn screen(&self) -> El {
        let (glyph, label) = if self.drawn.full {
            (&attn_ui::icon::LEAVE_FULL_SCREEN, "Leave full screen")
        } else {
            (&attn_ui::icon::FULL_SCREEN, "Full screen")
        };
        self.button("screen", label, glyph, toggle_full)
    }

    fn spinner(&self) -> El {
        rune_kit::Spinner::new()
            .size(14.0)
            .build(attn_ui::kit(self.t))
            .key(self.key("spinner"))
    }

    fn scrubber(&self) -> El {
        let t = self.t;
        let place = self.place.clone();
        let line = row()
            .key(self.key("scrubber"))
            .role("slider")
            .label("Position")
            .grow(1.0)
            .min_w(0.0)
            .h(LINE)
            .on_layout_tx(move |state: &mut State, [_, _, width, _], tx: &mut Tx| {
                control(state, &place, |video| video.bar.width = width);
                tx.live_only();
            });
        if self.opening() {
            return line
                .items_center()
                .child(el().h(4.0).grow(1.0).min_w(0.0).fill(t.border));
        }
        let part = |rect: &Live<[f32; 4]>| el().absolute(0.0, 0.0).size(0.0, 0.0).live_rect(rect);
        let place = self.place.clone();
        line.on_drag(move |state: &mut State, drag: &mut Drag, tx: &mut Tx| {
            let changed = control(state, &place, |video| video.drag(drag));
            if drag.phase == Phase::Move && !changed {
                tx.live_only();
            }
        })
        .child(
            part(&self.bar.played)
                .key(self.key("played"))
                .fill(t.accent),
        )
        .child(part(&self.bar.rest).fill(t.border))
        .child(
            PlayerFrame::thumb(t)
                .absolute(0.0, 0.0)
                .size(0.0, 0.0)
                .live_rect(&self.bar.thumb),
        )
    }

    fn time(&self) -> El {
        words(self.time.clone(), Type::Mono, self.t.text_secondary)
            .key(self.key("time"))
            .single_line()
    }

    fn line(&self) -> El {
        let waiting = self.drawn.waiting.then(|| self.spinner());
        PlayerFrame::line(
            [self.quiet(self.play()), self.scrubber()]
                .into_iter()
                .chain(waiting)
                .chain([self.time(), self.quiet(self.screen())]),
        )
    }

    fn hints(&self) -> El {
        let t = self.t;
        let space = if self.drawn.playing { "pause" } else { "play" };
        let screen = if self.drawn.full {
            "leave full screen"
        } else {
            "full screen"
        };
        self.quiet(PlayerFrame::hints(
            self.key("hints"),
            [
                keys_hint(["space"], space, t),
                keys_hint(["←", "→"], "5 s", t),
                keys_hint([",", "."], "frame", t),
                keys_hint(["[", "]"], "speed", t),
                keys_hint(["f"], screen, t),
            ],
        ))
    }

    fn picture(&self) -> El {
        let t = self.t;
        let (width, height) = match self.drawn.size {
            (0, _) | (_, 0) => USUAL_SIZE,
            size => size,
        };
        let picture = el()
            .key(self.key("picture"))
            .aspect_fit(width as f32 / height as f32);
        match (&self.drawn.stage, &self.player) {
            (Stage::Failed(why), _) => {
                let place = self.place.clone();
                let again = Button::new("Try again")
                    .size(Size::Compact)
                    .look(ButtonLook::Quiet)
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        control(state, &place, Video::again);
                        tx.wake_after(Duration::ZERO);
                    })
                    .build(t)
                    .key(self.key("retry"));
                let said = format!("Could not play this video: {why}");
                let refusal = Refusal::new(self.key("failed"), said).retry(El::from(again));
                let refusal = Stack::tight().max_w(360.0).child(refusal.build(t));
                picture.child(PlayerFrame::said(refusal, t))
            }
            (Stage::Ready, Some(player)) => picture
                .role("image")
                .label("Video")
                .video(player, SurfaceFit::Fit),
            (_, player) => {
                let loading = Inline::joined().child(self.spinner()).child(words(
                    "Loading the video…",
                    Type::Body,
                    t.text_secondary,
                ));
                let picture = match player {
                    Some(player) => picture.video(player, SurfaceFit::Fit),
                    None => picture,
                };
                picture.child(PlayerFrame::said(loading, t))
            }
        }
    }
}

fn body(state: &State, place: Place, t: &Tokens) -> El {
    let whole = col()
        .key(place.key("body"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .justify_center();
    if (state.pictures.full_video.as_ref()).is_some_and(|full| full.place == place) {
        return whole;
    }
    let drawing = Drawing::of(state, place.clone(), t);
    let foot = PlayerFrame::under(drawing.key("foot"), drawing.line(), drawing.hints(), t);
    let foot = if matches!(drawing.drawn.stage, Stage::Failed(_)) {
        foot.opacity(0.0)
    } else {
        foot
    };
    whole
        .on_hover_change(move |state: &mut State, inside, tx: &mut Tx| {
            if !control(state, &place, |video| video.pointer = inside) {
                tx.live_only();
            }
        })
        .child(drawing.picture())
        .child(foot)
}

pub(crate) fn tile_body(state: &State, desktop: &str, leaf: &str, params: &str, t: &Tokens) -> El {
    let place = Place::Tile(TileKey {
        desktop: desktop.to_owned(),
        tile: leaf.to_owned(),
    });
    match Recording::of_params(params) {
        Some(recording) if !enabled(state) => elsewhere(&place, recording, t),
        _ => body(state, place, t),
    }
}

fn elsewhere(place: &Place, recording: Recording, t: &Tokens) -> El {
    let said = if on_a_mac() {
        "The video player is off in Settings"
    } else {
        "attn plays video on the Mac"
    };
    let open = Button::new("Open in your player")
        .size(Size::Compact)
        .look(ButtonLook::Quiet)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::open(state, super::Link::to(recording.address()), tx)
        })
        .build(t)
        .key(place.key("elsewhere"));
    col().w_full().h_full().center().child(
        Stack::loose()
            .items_center()
            .child(words(said, Type::Body, t.text_secondary))
            .child(El::from(open)),
    )
}

pub(crate) fn panel_body(state: &State, ask: &str, recording: &Recording, t: &Tokens) -> El {
    let place = Place::Ask {
        ask: ask.to_owned(),
        recording: recording.clone(),
    };
    let shown = body(state, place.clone(), t);
    col()
        .key(PANEL)
        .role("group")
        .label("Video")
        .focusable(true)
        .no_focus_ring()
        .on_key(move |state: &mut State, event: &KeyEvent, tx: &mut Tx| {
            if crate::asks::panel_key(state, event, tx) || key(state, &place, event, tx) {
                return true;
            }
            if event.key == Key::Escape {
                crate::asks::focus_active(state, tx);
                return true;
            }
            matches!(event.key, Key::Text(_)) && !event.mods.cmd && !event.mods.ctrl
        })
        .on_press_within(|_: &mut State, tx: &mut Tx| take_panel_keys(tx))
        .child(shown)
}

pub(crate) fn full_screen(state: &State, t: &Tokens) -> Option<El> {
    let full = state.pictures.full_video.as_ref()?;
    let place = full.place.clone();
    let drawing = Drawing {
        drawn: Drawn {
            full: true,
            ..Drawing::of(state, place.clone(), t).drawn
        },
        ..Drawing::of(state, place.clone(), t)
    };
    let strip = (full.strip)
        .then(|| PlayerFrame::over(drawing.key("strip"), drawing.line(), drawing.hints(), t));
    Some(
        col()
            .key(FULL)
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(t.bg_app)
            .center()
            .focusable(true)
            .no_focus_ring()
            .modal_tx(false, |state: &mut State, tx: &mut Tx| {
                close_full(state, tx)
            })
            .on_pointer_move_local(|state: &mut State, _, tx: &mut Tx| {
                if !stir_strip(state, tx.clock()) {
                    tx.live_only();
                }
            })
            .on_key(move |state: &mut State, event: &KeyEvent, tx: &mut Tx| {
                if event.key == Key::Escape {
                    close_full(state, tx);
                    return true;
                }
                key(state, &place, event, tx)
            })
            .child(drawing.picture())
            .children(strip),
    )
}
