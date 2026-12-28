use std::collections::HashMap;
use std::sync::MutexGuard;
use std::time::Duration;

use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::PlayerFrame;
use attn_ui::system::{
    IconSize, SliderLine, SliderLook, Type, icon_button, keys_hint, slider, words,
};
use rune::{Drag, El, Icon, Key, KeyEvent, KeyPlatform, Phase, Player, SurfaceFit, Tx, col};

use super::parts;
use super::videos::{self, Place, Recording, Shown, Stage, Video, videos};
use crate::State;
use crate::desktop::layout::LeafKind;
use crate::focus::{FocusReturn, Overlay};
use crate::visibility::SurfaceVisibility;

pub(crate) const KIND: &str = "video";
const SETTING: &str = "video_player_enabled";
pub(crate) const PANEL: &str = "asks.panel.video";
const FULL: &str = "player.full-screen";

pub(super) const LEAP: f64 = 5.0;
/// Reading the strip's 11 words takes 2.8 s at 240 words a minute.
const STRIP_RESTS: f64 = 3.0;

fn key_of(place: &Place, part: &str) -> String {
    match place {
        Place::Tile(tile) => format!("player.{}.{part}", tile.tile),
        Place::Ask { .. } => format!("player.asks.{part}"),
        Place::Part { screen, key } => format!("player.{}.{key}.{part}", screen.tile),
    }
}

#[derive(Default)]
pub(crate) struct Faces {
    by_place: HashMap<Place, Face>,
    revision: u64,
}

#[derive(Clone, Default, PartialEq)]
struct Drawn {
    stage: Stage,
    held: bool,
    playing: bool,
    waiting: bool,
    full: bool,
    pointer: bool,
    size: Option<(u32, u32)>,
    time: String,
}

impl Drawn {
    fn away(&self) -> bool {
        self.stage == Stage::Ready && self.playing && !self.pointer && !self.full
    }
}

/// What the player last drew of a video, and what its drawing keeps.
#[derive(Default)]
struct Face {
    pointer: bool,
    full: bool,
    line: SliderLine,
    drawn: Drawn,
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

fn time_of(video: &Video) -> String {
    let Some(playback) = video.playback() else {
        return "0:00 / –:––".to_owned();
    };
    let speed = match playback.speed {
        1.0 => String::new(),
        speed => format!("{speed}× · "),
    };
    let at = if playback.stepped {
        let hundredths = (playback.at * 100.0).round();
        format!("{}.{:02}", clock(hundredths / 100.0), hundredths % 100.0)
    } else {
        clock(playback.at)
    };
    format!("{speed}{at} / {}", clock(playback.length))
}

impl Face {
    fn redraw(&mut self, video: &Video) -> bool {
        let playback = video.playback();
        let drawn = Drawn {
            stage: video.stage(),
            held: video.player().is_some(),
            playing: playback.as_ref().is_some_and(|now| now.playing),
            waiting: playback.as_ref().is_some_and(|now| now.waiting),
            full: self.full,
            pointer: self.pointer,
            size: video.size(),
            time: time_of(video),
        };
        match &playback {
            None => self.line.stand(0.0, SliderLook::Empty),
            Some(playback) if drawn.away() => self.line.stand(playback.share(), SliderLook::Quiet),
            Some(playback) => self.line.stand(playback.share(), SliderLook::Thumb),
        }
        let changed = drawn != self.drawn;
        self.drawn = drawn;
        changed
    }
}

pub(crate) struct Full {
    place: Place,
    moved: f64,
    strip: bool,
}

fn faces(state: &State) -> MutexGuard<'_, Faces> {
    state.shared.video_faces.lock().unwrap()
}

pub(crate) fn enabled(state: &State) -> bool {
    crate::setting::on(&state.facts.settings, SETTING) && on_a_mac()
}

fn on_a_mac() -> bool {
    attn_ui::platform() == KeyPlatform::Mac
}

pub(crate) fn revision(state: &State) -> u64 {
    faces(state).revision
}

pub(crate) fn loading(state: &State, tile: &TileKey) -> bool {
    enabled(state)
        && (videos(state).get(&Place::Tile(tile.clone())))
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
    let playback = videos(state).get(&place)?.playback()?;
    Some(playback.at)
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
    videos::open(state, place.clone(), at, tx);
    redraw(state, &place, |_| ());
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
    videos::control(state, place, act);
    redraw(state, place, |_| ())
}

fn redraw(state: &State, place: &Place, act: impl FnOnce(&mut Face)) -> bool {
    let videos = videos(state);
    let Some(video) = videos.get(place) else {
        return false;
    };
    let mut faces = faces(state);
    let face = faces.by_place.entry(place.clone()).or_default();
    act(face);
    let changed = face.redraw(video);
    faces.revision += u64::from(changed);
    changed
}

fn shown(state: &State, vis: &SurfaceVisibility) -> Vec<Shown> {
    let mut shown = Vec::new();
    let faces = faces(state);
    let mut show = |place: Place, recording, seen| {
        let points = (faces.by_place.get(&place)).map_or(0.0, |face| face.line.width());
        shown.push(Shown {
            place,
            recording,
            seen,
            points,
        });
    };
    if let Some((desktop, leaves)) = vis.bodies(&state.facts) {
        for leaf in desktop.leaves() {
            if let Some(recording) = recording_of(leaf)
                && leaves.contains(&leaf.id)
            {
                let place = Place::Tile(TileKey {
                    desktop: desktop.id.clone(),
                    tile: leaf.id.clone(),
                });
                show(place, recording, !vis.unseen_leaves.contains(&leaf.id));
            }
        }
    }
    if vis.window_visible
        && let Some((ask, recording)) = crate::asks::panel::shown_video(state)
    {
        let place = Place::Ask {
            ask,
            recording: recording.clone(),
        };
        show(place, recording, true);
    }
    shown
}

fn holds(state: &State, place: &Place) -> bool {
    let facts = &state.facts;
    match place {
        Place::Tile(tile) => (facts.desktops.iter())
            .filter(|d| d.profile_id == facts.profiles.selected && d.id == tile.desktop)
            .flat_map(|d| d.leaves())
            .any(|leaf| leaf.id == tile.tile && recording_of(leaf).is_some()),
        Place::Ask { ask, recording } => crate::asks::panel::holds_video(state, ask, recording),
        Place::Part { screen, .. } => crate::module::places(state).contains(screen),
    }
}

pub(crate) fn moved(state: &State) {
    videos::moved(state);
    let mut faces = faces(state);
    for (from, to) in state.facts.moved_tiles.iter() {
        if let Some(face) = faces.by_place.remove(&Place::Tile(from.clone())) {
            faces.by_place.insert(Place::Tile(to.clone()), face);
        }
    }
}

pub(crate) fn follow(state: &mut State, now: f64, vis: &SurfaceVisibility, tx: &mut Tx) -> bool {
    parts::say_why_not(state);
    let shown = if enabled(state) {
        let mut shown = shown(state, vis);
        shown.extend(parts::shown(state, vis));
        shown
    } else {
        Vec::new()
    };
    videos::take_up(state, &shown);
    parts::carry_out(state, tx);
    if shown.is_empty() && videos(state).is_empty() {
        return false;
    }
    let next = videos::follow(state, &shown, holds, now, tx);
    let changed = redraw_all(state) | parts::give(state, &shown);
    let strip = follow_full(state, now, tx);
    if let Some(next) = [next, strip.wait].into_iter().flatten().reduce(f64::min) {
        tx.wake_after(Duration::from_secs_f64(next));
    }
    changed | strip.changed
}

fn redraw_all(state: &State) -> bool {
    let full = state.pictures.full_video.as_ref().map(|full| &full.place);
    let videos = videos(state);
    let mut faces = faces(state);
    faces
        .by_place
        .retain(|place, _| videos.get(place).is_some());
    let mut changed = false;
    for (place, video) in videos.of_window(state) {
        if matches!(place, Place::Part { .. }) {
            continue;
        }
        let face = faces.by_place.entry(place.clone()).or_default();
        face.full = full == Some(place);
        changed |= face.redraw(video);
    }
    faces.revision += u64::from(changed);
    changed
}

#[derive(Default)]
struct Strip {
    changed: bool,
    wait: Option<f64>,
}

pub(crate) fn fills_from_an_ask(state: &State) -> bool {
    (state.pictures.full_video.as_ref()).is_some_and(|full| is_beside_an_ask(&full.place))
}

fn is_beside_an_ask(place: &Place) -> bool {
    match place {
        Place::Ask { .. } => true,
        Place::Tile(tile) | Place::Part { screen: tile, .. } => {
            tile.desktop == attn_client::ASKS_DESKTOP
        }
    }
}

fn follow_full(state: &mut State, now: f64, tx: &mut Tx) -> Strip {
    let Some(full) = &state.pictures.full_video else {
        return Strip::default();
    };
    if !crate::visibility::may_go_on_filling(state, is_beside_an_ask(&full.place)) {
        state.pictures.full_video = None;
        state.window.leave_overlay(Overlay::VideoPlayer);
        return Strip {
            changed: true,
            wait: None,
        };
    }
    let playing = {
        let videos = videos(state);
        (videos.get(&full.place))
            .filter(|video| {
                videos::is_of_this_window(state, &full.place)
                    && video.is_of_profile(&state.facts.profiles.selected)
            })
            .map(|video| video.playback().is_some_and(|now| now.playing) && !video.is_dragging())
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
        tx.focus_when_shown_and_reveal(PANEL, false);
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
    slider: SliderLine,
    time: String,
    t: &'t Tokens,
}

impl<'t> Drawing<'t> {
    fn of(state: &State, place: Place, t: &'t Tokens) -> Drawing<'t> {
        let videos = videos(state);
        let faces = faces(state);
        let (loading, resting) = (Video::default(), Face::default());
        let video = videos.get(&place).unwrap_or(&loading);
        let face = faces.by_place.get(&place).unwrap_or(&resting);
        Drawing {
            player: video.player().cloned(),
            drawn: face.drawn.clone(),
            slider: face.line.clone(),
            time: time_of(video),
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
        key_of(&self.place, &part)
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
        PlayerFrame::spinner(self.key("spinner"), self.t)
    }

    fn scrubber(&self) -> El {
        let place = self.place.clone();
        let slider = slider(
            self.key("scrubber"),
            "Position",
            &self.slider,
            false,
            self.t,
        )
        .on_layout_tx(move |state: &mut State, [_, _, width, _], tx: &mut Tx| {
            redraw(state, &place, |face| face.line.lay_out(width));
            tx.live_only();
        });
        if self.opening() {
            return slider;
        }
        let (place, line) = (self.place.clone(), self.slider.clone());
        slider.on_drag(move |state: &mut State, drag: &mut Drag, tx: &mut Tx| {
            let share = line.share_at(drag).into();
            let lets_go = drag.phase == Phase::Up;
            let changed = control(state, &place, |video| video.drag_to(share, lets_go));
            if drag.phase == Phase::Move && !changed {
                tx.live_only();
            }
        })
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
        let picture = PlayerFrame::picture(self.key("picture"), self.drawn.size);
        let shown = |picture: El| match &self.player {
            Some(player) => picture.video(player, SurfaceFit::Fit),
            None => picture,
        };
        match &self.drawn.stage {
            Stage::Failed(why) => {
                let place = self.place.clone();
                let try_again = move |state: &mut State, tx: &mut Tx| {
                    control(state, &place, Video::again);
                    tx.wake_after(Duration::ZERO);
                };
                let again = PlayerFrame::button(self.key("retry"), "Try again", try_again, t);
                picture.child(PlayerFrame::failed(self.key("failed"), why, again, t))
            }
            Stage::Ready => shown(picture).role("image").label("Video"),
            Stage::Loading => shown(picture).child(PlayerFrame::loading(self.key("spinner"), t)),
        }
    }
}

fn body(state: &State, place: Place, t: &Tokens) -> El {
    let whole = col()
        .key(key_of(&place, "body"))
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
            if !redraw(state, &place, |face| face.pointer = inside) {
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
    match (Recording::of_params(params), why_not(state)) {
        (Some(recording), Some(said)) => elsewhere(&place, recording, said, t),
        _ => body(state, place, t),
    }
}

/// Why attn plays no videos here, while it plays none.
pub(super) fn why_not(state: &State) -> Option<&'static str> {
    match (enabled(state), on_a_mac()) {
        (true, _) => None,
        (false, true) => Some("The video player is off in Settings"),
        (false, false) => Some("attn plays video on the Mac"),
    }
}

fn elsewhere(place: &Place, recording: Recording, said: &'static str, t: &Tokens) -> El {
    let open = move |state: &mut State, tx: &mut Tx| {
        super::open(state, super::Link::in_system_app(recording.address()), tx)
    };
    let open = PlayerFrame::button(key_of(place, "elsewhere"), "Open in your player", open, t);
    (col().w_full().h_full().center()).child(PlayerFrame::elsewhere(said, Some(open), t))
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
