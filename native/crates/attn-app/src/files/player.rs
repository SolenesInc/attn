use std::collections::HashMap;
use std::sync::MutexGuard;
use std::time::Duration;

use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::{Inline, PlayerFrame, Refusal, Stack};
use attn_ui::system::{
    Button, IconSize, Look as ButtonLook, Size, Type, icon_button, keys_hint, words,
};
use rune::{
    Drag, El, Icon, Key, KeyEvent, KeyPlatform, Live, Phase, Player, SurfaceFit, Tx, col, el, row,
};

use super::videos::{self, Place, Playback, Recording, Shown, Stage, Video, videos};
use crate::State;
use crate::desktop::layout::LeafKind;
use crate::focus::{FocusReturn, Overlay};
use crate::visibility::SurfaceVisibility;

pub(crate) const KIND: &str = "video";
const SETTING: &str = "video_player_enabled";
pub(crate) const PANEL: &str = "asks.panel.video";
const FULL: &str = "player.full-screen";

const LEAP: f64 = 5.0;
/// Reading the strip's 11 words takes 2.8 s at 240 words a minute.
const STRIP_RESTS: f64 = 3.0;
const USUAL_SIZE: (u32, u32) = (16, 9);

const LINE: f32 = 14.0;
const THUMB: f32 = 12.0;

fn key_of(place: &Place, part: &str) -> String {
    match place {
        Place::Tile(tile) => format!("player.{}.{part}", tile.tile),
        Place::Ask { .. } => format!("player.asks.{part}"),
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

/// What the player last drew of a video, and what its drawing keeps.
#[derive(Default)]
struct Face {
    pointer: bool,
    full: bool,
    bar: Bar,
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
            size: video.size().unwrap_or(USUAL_SIZE),
            time: time_of(video),
        };
        if let Some(playback) = &playback {
            self.draw_bar(playback, drawn.away());
        }
        let changed = drawn != self.drawn;
        self.drawn = drawn;
        changed
    }

    fn draw_bar(&self, playback: &Playback, away: bool) {
        let share = if playback.length > 0.0 {
            (playback.at / playback.length).clamp(0.0, 1.0) as f32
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
        let points = (faces.by_place.get(&place)).map_or(0.0, |face| face.bar.width);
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
    let shown = if enabled(state) {
        shown(state, vis)
    } else {
        Vec::new()
    };
    if shown.is_empty() && videos(state).is_empty() {
        return false;
    }
    let next = videos::follow(state, &shown, holds, now, tx);
    let changed = redraw_all(state);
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

fn follow_full(state: &mut State, now: f64, tx: &mut Tx) -> Strip {
    let Some(full) = &state.pictures.full_video else {
        return Strip::default();
    };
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
        let faces = faces(state);
        let (loading, resting) = (Video::default(), Face::default());
        let video = videos.get(&place).unwrap_or(&loading);
        let face = faces.by_place.get(&place).unwrap_or(&resting);
        Drawing {
            player: video.player().cloned(),
            drawn: face.drawn.clone(),
            bar: face.bar.clone(),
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
                redraw(state, &place, |face| face.bar.width = width);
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
            let share = (drag.x - THUMB / 2.0) / (drag.w - THUMB).max(1.0);
            let lets_go = drag.phase == Phase::Up;
            let changed = control(state, &place, |video| video.drag_to(share.into(), lets_go));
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
        .key(key_of(place, "elsewhere"));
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
