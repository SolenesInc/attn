use std::collections::HashMap;
use std::sync::MutexGuard;
use std::time::Duration;

use attn_client::{Connection, TileKey};
use attn_protocol::{FileAddress, FileOpenMessage};
use rune::{Player, PlayerState, Tx};

use crate::State;

const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 1.5, 2.0];
const AS_RECORDED: f64 = 1.0;
/// A jump on the Mac landed in 0.02 to 0.07 s from the disk and in 0.5 to 1.0 s at 250 kB/s.
const JUMP_IS_SLOW: f64 = 0.2;
const JUMP_LOOK: f64 = 0.05;
const FRAME: f64 = 1.0 / 60.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Recording {
    pub(crate) host: Option<String>,
    pub(crate) path: String,
}

impl Recording {
    pub(super) fn of_params(params: &str) -> Option<Recording> {
        Some(Recording {
            host: crate::markdown::host_from_params(params),
            path: crate::markdown::path_from_params(params)?,
        })
    }

    pub(super) fn params(&self) -> String {
        match &self.host {
            Some(host) => serde_json::json!({ "host": host, "path": self.path }).to_string(),
            None => self.path.clone(),
        }
    }

    pub(super) fn tile(&self) -> String {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        self.hash(&mut hasher);
        format!("tile-video-{:016x}", hasher.finish())
    }

    pub(super) fn address(&self) -> FileAddress {
        super::on_machine(self.host.clone(), self.path.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Place {
    Tile(TileKey),
    Ask {
        ask: String,
        recording: Recording,
    },
    /// The `ui.video` that a module's screen keyed `key`.
    Part {
        screen: TileKey,
        key: String,
    },
}

impl Place {
    fn moved(&self, from: &TileKey, to: &TileKey) -> Option<Place> {
        match self {
            Place::Tile(tile) if tile == from => Some(Place::Tile(to.clone())),
            Place::Part { screen, key } if screen == from => Some(Place::Part {
                screen: to.clone(),
                key: key.clone(),
            }),
            _ => None,
        }
    }
}

/// A video that the person opened in a module's screen, which its script has yet to draw.
struct Opening {
    recording: Recording,
    at: Option<f64>,
}

#[derive(Default)]
pub(crate) struct Videos {
    by_place: HashMap<Place, Video>,
    openings: HashMap<TileKey, Opening>,
}

enum Look {
    Unasked,
    Asked { request: String },
    Refused(String),
    Held(Player),
}

struct Jump {
    to: Option<f64>,
    since: Option<f64>,
    slow: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Stage {
    #[default]
    Loading,
    Failed(String),
    Ready,
}

/// How a video that is ready plays.
pub(super) struct Playback {
    pub(super) at: f64,
    pub(super) length: f64,
    pub(super) playing: bool,
    pub(super) waiting: bool,
    pub(super) stepped: bool,
    pub(super) speed: f64,
    pub(super) moves: u64,
}

impl Playback {
    pub(super) fn share(&self) -> f32 {
        if self.length > 0.0 {
            (self.at / self.length) as f32
        } else {
            0.0
        }
    }
}

pub(super) struct Video {
    look: Look,
    /// What the look is of, once it was asked for.
    recording: Option<Recording>,
    /// The profile the look's file was asked in. Its ticket ends as the app leaves that profile.
    profile: Option<String>,
    disconnected: bool,
    /// Since when the recording's own machine was connected as the look's file was asked for.
    reached: Option<String>,
    /// Whether its tile or panel has shown it since it was opened or its profile was left.
    placed: bool,
    wanted: bool,
    at: f64,
    speed: f64,
    /// How often it jumped or stepped.
    moves: u64,
    stepped: bool,
    jump: Option<Jump>,
    dragging: bool,
    /// The recording's own size, once it was known.
    size: Option<(u32, u32)>,
}

impl Default for Video {
    fn default() -> Self {
        Video {
            look: Look::Unasked,
            recording: None,
            profile: None,
            disconnected: false,
            reached: None,
            placed: false,
            wanted: false,
            at: 0.0,
            speed: AS_RECORDED,
            moves: 0,
            stepped: false,
            jump: None,
            dragging: false,
            size: None,
        }
    }
}

impl Video {
    pub(super) fn stage(&self) -> Stage {
        match &self.look {
            Look::Unasked | Look::Asked { .. } => Stage::Loading,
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
        player.set_rate(self.speed as f32);
        player.set_waker(waker);
        player.preload();
        if self.at > 0.0 {
            player.seek(self.at);
        }
        self.look = Look::Held(player);
    }

    pub(super) fn start(&mut self, at: Option<f64>) {
        self.wanted = true;
        if let Some(at) = at {
            self.leap_to(at);
        }
        if let Some(player) = self.ready() {
            player.play();
        }
    }

    /// Moves to `to`, or keeps it for once it has loaded.
    pub(super) fn leap_to(&mut self, to: f64) {
        let Some(player) = self.ready() else {
            self.at = to.max(0.0);
            if let Look::Held(player) = &self.look {
                player.seek(self.at);
            }
            return;
        };
        let to = to.clamp(0.0, player.duration().unwrap_or(0.0));
        player.seek(to);
        self.moves += 1;
        self.stepped = false;
        self.jump = Some(Jump {
            to: Some(to),
            since: None,
            slow: false,
        });
    }

    pub(super) fn leap(&mut self, by: f64) {
        if let Some(player) = self.ready() {
            self.leap_to(self.position(player) + by);
        }
    }

    pub(super) fn toggle(&mut self) {
        if let Some(player) = self.ready() {
            self.set_playing(!player.is_playing());
        }
    }

    /// Plays or pauses, or keeps which for once it has loaded.
    pub(super) fn set_playing(&mut self, plays: bool) {
        self.wanted = plays;
        match self.ready() {
            Some(player) if plays => {
                player.play();
                self.stepped = false;
            }
            Some(player) => player.pause(),
            None => {}
        }
    }

    pub(super) fn step(&mut self, frames: i32) {
        let Some(player) = self.ready() else {
            return;
        };
        player.step(frames);
        self.moves += 1;
        self.wanted = false;
        self.stepped = true;
        self.jump = Some(Jump {
            to: None,
            since: None,
            slow: false,
        });
    }

    pub(super) fn change_speed(&mut self, by: isize) {
        let now = SPEEDS.partition_point(|speed| *speed < self.speed);
        let next = now.saturating_add_signed(by).min(SPEEDS.len() - 1);
        self.set_speed(SPEEDS[next]);
    }

    pub(super) fn set_speed(&mut self, speed: f64) {
        self.speed = speed;
        if let Look::Held(player) = &self.look {
            player.set_rate(speed as f32);
        }
    }

    pub(super) fn drag_to(&mut self, share: f64, lets_go: bool) {
        let Some(player) = self.ready().cloned() else {
            return;
        };
        let to = share.clamp(0.0, 1.0) * player.duration().unwrap_or(0.0);
        self.dragging = !lets_go;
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

    pub(super) fn again(&mut self) {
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
                player.is_buffering() || (player.is_seeking() && !self.dragging)
            }
            Look::Held(_) | Look::Refused(_) => true,
            Look::Unasked | Look::Asked { .. } => false,
        }
    }

    /// Plays or rests as asked, and says when to look again. `points` is how wide its position line
    /// is, for a video that the person sees.
    fn follow(&mut self, points: Option<f32>, now: f64) -> Option<f64> {
        let Look::Held(player) = &self.look else {
            return None;
        };
        let player = player.clone();
        if player.state() == PlayerState::Ended {
            self.wanted = false;
        }
        let Some(points) = points else {
            if player.is_playing() {
                player.pause();
            }
            if let Some(jump) = &mut self.jump {
                jump.since = None;
            }
            return None;
        };
        if self.wanted && !player.is_playing() {
            player.play();
        }
        let landing = self.follow_jump(&player, now);
        let moving = player.state() == PlayerState::Playing && !player.is_buffering();
        let moves = moving.then(|| self.until_next_look(&player, points));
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

    fn until_next_look(&self, player: &Player, points: f32) -> f64 {
        let position = self.position(player);
        let second = 1.0 - position.fract();
        let point = player.duration().unwrap_or(0.0) / f64::from(points.max(1.0));
        (second.min(point) / self.speed).max(FRAME)
    }

    fn remember(&mut self) {
        let Some(player) = self.ready() else {
            return;
        };
        let (at, size) = (self.position(player), player.natural_size());
        self.at = at;
        self.size = size;
    }

    pub(super) fn playback(&self) -> Option<Playback> {
        let player = self.ready()?;
        Some(Playback {
            at: self.position(player),
            length: player.duration().unwrap_or(0.0),
            playing: player.is_playing(),
            waiting: self.jump.as_ref().is_some_and(|jump| jump.slow) || player.is_buffering(),
            stepped: self.stepped,
            speed: self.speed,
            moves: self.moves,
        })
    }

    pub(super) fn player(&self) -> Option<&Player> {
        match &self.look {
            Look::Held(player) => Some(player),
            _ => None,
        }
    }

    pub(super) fn size(&self) -> Option<(u32, u32)> {
        self.size
    }

    pub(super) fn speed(&self) -> f64 {
        self.speed
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub(super) fn is_of_profile(&self, profile: &str) -> bool {
        self.profile.as_deref().is_none_or(|own| own == profile)
    }
}

impl Videos {
    pub(super) fn get(&self, place: &Place) -> Option<&Video> {
        self.by_place.get(place)
    }

    fn waiting_for(&mut self, request: &str) -> Option<&mut Video> {
        (self.by_place.values_mut())
            .find(|video| matches!(&video.look, Look::Asked { request: own } if own == request))
    }

    fn take_opening(&mut self, place: &Place, recording: &Recording) -> Option<Opening> {
        let Place::Part { screen, .. } = place else {
            return None;
        };
        let is_of_it = self.openings.get(screen)?.recording == *recording;
        is_of_it.then(|| self.openings.remove(screen)).flatten()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.by_place.is_empty()
    }

    pub(super) fn of_window<'a>(
        &'a self,
        state: &'a State,
    ) -> impl Iterator<Item = (&'a Place, &'a Video)> {
        (self.by_place.iter()).filter(|(place, _)| is_of_this_window(state, place))
    }

    fn forget_closed(&mut self, holds: impl Fn(&Place) -> bool) {
        self.by_place.retain(|place, video| {
            let shows = holds(place);
            let closed = video.placed && !shows;
            video.placed |= shows;
            !closed
        });
    }

    /// Lets go of the parts that a window's screens no longer draw.
    fn forget_undrawn(&mut self, is_undrawn: impl Fn(&Place) -> bool) {
        self.by_place.retain(|place, _| !is_undrawn(place));
    }
}

pub(super) fn videos(state: &State) -> MutexGuard<'_, Videos> {
    state.shared.videos.lock().unwrap()
}

pub(super) fn open(state: &State, place: Place, at: Option<f64>, tx: &mut Tx) {
    (videos(state).by_place.entry(place.clone())).or_default();
    control(state, &place, |video| video.start(at));
    tx.wake_after(Duration::ZERO);
}

/// Has the first `ui.video` of `recording` that `screen` draws start at `at` and play.
pub(super) fn open_in_screen(
    state: &State,
    screen: TileKey,
    recording: Recording,
    at: Option<f64>,
    tx: &mut Tx,
) {
    let opening = Opening { recording, at };
    videos(state).openings.insert(screen, opening);
    tx.wake_after(Duration::ZERO);
}

pub(super) fn control(state: &State, place: &Place, act: impl FnOnce(&mut Video)) {
    if let Some(video) = videos(state).by_place.get_mut(place) {
        act(video);
        video.remember();
    }
}

pub(super) fn is_of_this_window(state: &State, place: &Place) -> bool {
    match (place, &state.window.tile) {
        (Place::Tile(tile) | Place::Part { screen: tile, .. }, Some(window)) => {
            window.desktop == tile.desktop && window.leaf == tile.tile
        }
        (Place::Tile(tile) | Place::Part { screen: tile, .. }, None) => {
            !crate::desktop::is_popped(state, &tile.desktop, &tile.tile)
        }
        (Place::Ask { .. }, window) => window.is_none(),
    }
}

/// A video that a window draws, and how wide its position line is.
pub(super) struct Shown {
    pub(super) place: Place,
    pub(super) recording: Recording,
    pub(super) seen: bool,
    pub(super) points: f32,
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
        if let Some(opening) = videos.openings.remove(from) {
            videos.openings.insert(to.clone(), opening);
        }
        let carried: Vec<(Place, Place)> = (videos.by_place.keys())
            .filter_map(|place| Some((place.clone(), place.moved(from, to)?)))
            .collect();
        for (was, is) in carried {
            if let Some(video) = videos.by_place.remove(&was) {
                videos.by_place.insert(is, video);
            }
        }
    }
}

/// Has each part of `shown` a video of the file it shows now, before what was asked of it is done.
pub(super) fn take_up(state: &State, shown: &[Shown]) {
    let mut videos = videos(state);
    for Shown {
        place, recording, ..
    } in shown
    {
        let video = videos.by_place.entry(place.clone()).or_default();
        if (video.recording.as_ref()).is_some_and(|played| played != recording) {
            *video = Video::default();
        }
    }
}

/// Loads what `shown` names, lets go of what `holds` no longer knows, and says when to look again.
pub(super) fn follow(
    state: &mut State,
    shown: &[Shown],
    holds: impl Fn(&State, &Place) -> bool,
    now: f64,
    tx: &mut Tx,
) -> Option<f64> {
    let mut asked = Vec::new();
    let mut next: Option<f64> = None;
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
        videos.forget_undrawn(|place| {
            is_of_this_window(state, place) && super::parts::is_undrawn(state, place)
        });
        if state.window.tile.is_none() {
            videos.forget_closed(|place| holds(state, place));
        }
        if connected {
            for Shown {
                place, recording, ..
            } in shown
            {
                let opening = videos.take_opening(place, recording);
                let video = videos.by_place.entry(place.clone()).or_default();
                if let Some(opening) = opening {
                    video.start(opening.at);
                }
                let reached = connected_since(state, recording);
                if video.reached != reached && video.stuck() {
                    video.again();
                }
                if matches!(video.look, Look::Unasked) {
                    let request = state.next_request_id();
                    asked.push((request.clone(), recording.address()));
                    video.look = Look::Asked { request };
                    video.reached = reached;
                    video.recording = Some(recording.clone());
                    video.profile = Some(profile.clone());
                }
            }
        }
        for (place, video) in &mut videos.by_place {
            if !is_of_this_window(state, place) {
                continue;
            }
            let points = (shown.iter())
                .find(|shown| shown.seen && shown.place == *place)
                .map(|shown| shown.points);
            let wait = video.follow(points, now);
            next = [next, wait].into_iter().flatten().reduce(f64::min);
            video.remember();
        }
    }
    for (request, address) in asked {
        ask(state, request, address, tx);
    }
    next
}

fn ask(state: &mut State, request: String, address: FileAddress, tx: &mut Tx) {
    let message = FileOpenMessage {
        address,
        request_id: request.clone(),
        ..FileOpenMessage::new()
    };
    state.ask_as(
        request.clone(),
        &message,
        move |state, answer, _| {
            let url = super::found(answer).and_then(|file| {
                let daemon = (state.daemon.daemon()).ok_or("not connected to the daemon")?;
                Ok(format!("http://{daemon}/file/{}", file.ticket))
            });
            let waker = state.shared.waker();
            let mut videos = videos(state);
            let Some(video) = videos.waiting_for(&request) else {
                return;
            };
            match url {
                Ok(url) => video.hold(Player::url(url), waker),
                Err(why) => video.look = Look::Refused(why),
            }
        },
        tx,
    );
}
