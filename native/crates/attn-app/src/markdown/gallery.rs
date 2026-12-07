//! The gallery: every picture of one ask over the window, one at a time or two together, with
//! one zoom, one pan and one clock for both, and its clips played, paused, slowed and stepped a
//! frame at a time. A clip's frames reach the screen through its `Pixels` and its frame number
//! through a `LiveText`, so playing never builds the view again, and nothing wakes while
//! nothing plays.

use std::sync::Arc;
use std::time::Duration;

use attn_ui::Tokens;
use attn_ui::blocks::Stack;
use attn_ui::system::{Radius, Type, rounded, words};
use rune::{
    Drag, El, Image, Key, KeyEvent, Live, LiveText, MagnifyEvent, Phase, Pixels, Tx, WheelEvent, el,
};
use rune_kit::image_zoom::math::{self, FIT_VIEW, STEP, ZoomBounds, ZoomView};

use super::images::{self, Reader, Source};
use super::reel::Reel;
use crate::State;

pub(crate) const KEY: &str = "gallery";
const SPEEDS: [f64; 4] = [1.0, 0.5, 0.25, 0.1];
const TOP: f32 = 56.0;
const BOTTOM: f32 = 60.0;
const SIDE: f32 = 16.0;
const GAP: f32 = 12.0;
const PAD: f32 = 12.0;
/// Points a shift + arrow pans by.
const NUDGE: f32 = 80.0;
/// The pixels across a still is decoded for: its whole size, which the gallery zooms into.
const WHOLE: f32 = 8192.0;

enum Look {
    Reading,
    Failed,
    Still(Image),
    Clip(Box<Clip>),
}

struct Clip {
    reel: Reel,
    pixels: Pixels,
    spare: Vec<u8>,
    frame: usize,
    said: LiveText,
}

impl Clip {
    fn said(&self) -> String {
        format!("frame {} of {}", self.frame + 1, self.reel.frames())
    }

    /// Shows the frame at `clock`; true when it changed.
    fn follow(&mut self, clock: f64) -> bool {
        let frame = self.reel.frame_at(clock);
        if frame == self.frame {
            return false;
        }
        let [w, h] = self.reel.size();
        let mut next = std::mem::take(&mut self.spare);
        next.clear();
        next.extend_from_slice(self.reel.show(frame));
        self.spare = self.pixels.replace(w, h, next);
        self.frame = frame;
        self.said.set(self.said());
        true
    }
}

struct Picture {
    source: Source,
    alt: String,
    look: Look,
}

impl Picture {
    fn failed(&self) -> bool {
        match &self.look {
            Look::Failed => true,
            Look::Still(image) => image.error().is_some(),
            Look::Reading | Look::Clip(_) => false,
        }
    }

    fn natural(&self) -> Option<[f32; 2]> {
        let [w, h] = match &self.look {
            Look::Still(image) => image.size()?,
            Look::Clip(clip) => clip.reel.size(),
            Look::Reading | Look::Failed => return None,
        };
        Some([w as f32, h as f32])
    }

    fn clip(&self) -> Option<&Clip> {
        match &self.look {
            Look::Clip(clip) => Some(clip),
            _ => None,
        }
    }

    fn named(&self) -> &str {
        if self.alt.is_empty() {
            "Picture"
        } else {
            &self.alt
        }
    }
}

pub(crate) struct Gallery {
    pictures: Vec<Picture>,
    at: usize,
    partner: usize,
    two: bool,
    flipped: bool,
    view: ZoomView,
    pan: Live<[f32; 2]>,
    grab: Option<[f32; 2]>,
    playing: bool,
    speed: usize,
    /// Seconds into the play, the same for every clip shown.
    clock: f64,
    /// The poll the clock last moved at, while playing.
    last: Option<f64>,
    /// How many pictures were ready when the view was last built.
    ready: usize,
}

/// Where the panes go in a window of `window` points: their left edges, top and size.
fn panes(window: [f32; 2], count: usize) -> (Vec<f32>, f32, [f32; 2]) {
    let n = count as f32;
    let width = ((window[0] - 2.0 * SIDE - GAP * (n - 1.0)) / n).max(1.0);
    let height = (window[1] - TOP - BOTTOM).max(1.0);
    let lefts = (0..count)
        .map(|i| SIDE + i as f32 * (width + GAP))
        .collect();
    (lefts, TOP, [width, height])
}

/// How far a picture of `natural` pixels shrinks to fit a pane of `pane` points.
fn fit(natural: [f32; 2], pane: [f32; 2]) -> f32 {
    ((pane[0] - 2.0 * PAD).max(1.0) / natural[0].max(1.0))
        .min((pane[1] - 2.0 * PAD).max(1.0) / natural[1].max(1.0))
        .min(1.0)
}

impl Gallery {
    fn shown(&self) -> Vec<usize> {
        match (self.two, self.flipped) {
            (true, _) => vec![self.at, self.partner],
            (false, false) => vec![self.at],
            (false, true) => vec![self.partner],
        }
    }

    fn pane(&self, window: [f32; 2]) -> [f32; 2] {
        panes(window, self.shown().len()).2
    }

    /// The zoom's bounds: the first shown picture fitted in its pane.
    fn bounds(&self, window: [f32; 2]) -> Option<ZoomBounds> {
        let pane = self.pane(window);
        let fitted: Vec<([f32; 2], f32)> = (self.shown().into_iter())
            .filter_map(|i| self.pictures[i].natural())
            .map(|natural| (natural, fit(natural, pane)))
            .collect();
        let k = fitted.iter().map(|(_, k)| *k).reduce(f32::min)?;
        Some(ZoomBounds {
            width: fitted.iter().map(|(n, k)| n[0] * k).fold(0.0, f32::max),
            height: fitted.iter().map(|(n, k)| n[1] * k).fold(0.0, f32::max),
            viewport_width: pane[0],
            viewport_height: pane[1],
            max_scale: math::max_scale(k),
        })
    }

    fn level(&self, window: [f32; 2]) -> Option<f32> {
        let natural = self.pictures[self.shown()[0]].natural()?;
        Some(fit(natural, self.pane(window)) * self.view.scale)
    }

    /// Moves the view to `to`, held inside the bounds; true when the zoom changed, which the
    /// view must be built again for (a pan alone moves the pictures' live offset).
    fn look(&mut self, to: ZoomView, window: [f32; 2]) -> bool {
        let to = match self.bounds(window) {
            Some(bounds) => math::clamp_view(to, &bounds),
            None => FIT_VIEW,
        };
        let zoomed = to.scale != self.view.scale;
        self.view = to;
        self.pan.set([to.x, to.y]);
        zoomed
    }

    fn zoom_at(&mut self, scale: f32, anchor: [f32; 2], window: [f32; 2]) -> bool {
        let Some(bounds) = self.bounds(window) else {
            return false;
        };
        self.look(math::zoom_at(self.view, scale, anchor, &bounds), window)
    }

    fn pan_by(&mut self, by: [f32; 2], window: [f32; 2]) -> bool {
        let to = ZoomView {
            x: self.view.x + by[0],
            y: self.view.y + by[1],
            ..self.view
        };
        self.look(to, window)
    }

    /// The clip whose frames a step counts: the first shown.
    fn leading_clip(&self) -> Option<&Clip> {
        self.shown()
            .into_iter()
            .find_map(|i| self.pictures[i].clip())
    }

    /// Shows each shown clip's frame at the clock; true when one changed.
    fn follow_clock(&mut self) -> bool {
        let clock = self.clock;
        let mut changed = false;
        for index in self.shown() {
            if let Look::Clip(clip) = &mut self.pictures[index].look {
                changed |= clip.follow(clock);
            }
        }
        changed
    }

    fn step(&mut self, by: isize) {
        self.playing = false;
        self.last = None;
        let Some(clip) = self.leading_clip() else {
            return;
        };
        let frames = clip.reel.frames() as isize;
        let to = (clip.frame as isize + by).rem_euclid(frames) as usize;
        self.clock = clip.reel.starts(to);
        self.follow_clock();
    }

    fn turn(&mut self, by: isize, window: [f32; 2]) {
        let count = self.pictures.len() as isize;
        self.at = (self.at as isize + by).rem_euclid(count) as usize;
        if self.partner == self.at {
            self.partner = (self.at + 1) % self.pictures.len();
        }
        self.flipped = false;
        self.settle(window);
    }

    fn turn_partner(&mut self, by: isize, window: [f32; 2]) {
        let count = self.pictures.len() as isize;
        if count < 2 {
            return;
        }
        loop {
            self.partner = (self.partner as isize + by).rem_euclid(count) as usize;
            if self.partner != self.at {
                break;
            }
        }
        self.settle(window);
    }

    fn settle(&mut self, window: [f32; 2]) {
        self.last = None;
        self.look(self.view, window);
        self.follow_clock();
    }

    /// The gallery's keys; `Some(true)` asks to close it.
    fn key(&mut self, event: &KeyEvent, window: [f32; 2]) -> Option<bool> {
        let mods = event.mods;
        let typing = !mods.cmd && !mods.ctrl && !mods.logo;
        let bare = typing && !mods.alt;
        let several = self.pictures.len() > 1;
        match &event.key {
            Key::Escape if self.view.scale > 1.0 => {
                self.look(FIT_VIEW, window);
            }
            Key::Escape => return Some(true),
            Key::Command(c) if !mods.alt => match c {
                '=' | '+' => {
                    self.zoom_at(self.view.scale * STEP, [0.0, 0.0], window);
                }
                '-' | '_' => {
                    self.zoom_at(self.view.scale / STEP, [0.0, 0.0], window);
                }
                '0' => {
                    self.look(FIT_VIEW, window);
                }
                _ => return None,
            },
            Key::Text(typed) if typing => match typed.as_str() {
                " " => {
                    self.playing = !self.playing;
                    self.last = None;
                }
                "," => self.step(-1),
                "." => self.step(1),
                "[" => self.speed = (self.speed + 1).min(SPEEDS.len() - 1),
                "]" => self.speed = self.speed.saturating_sub(1),
                "+" | "=" => {
                    self.zoom_at(self.view.scale * STEP, [0.0, 0.0], window);
                }
                "-" | "_" => {
                    self.zoom_at(self.view.scale / STEP, [0.0, 0.0], window);
                }
                "0" => {
                    self.look(FIT_VIEW, window);
                }
                "1" => {
                    if let Some(k) = self.level(window).map(|level| level / self.view.scale) {
                        self.zoom_at(1.0 / k.max(f32::EPSILON), [0.0, 0.0], window);
                    }
                }
                "v" if several => {
                    self.two = !self.two;
                    self.flipped = false;
                    self.settle(window);
                }
                "f" if several => {
                    if self.two {
                        std::mem::swap(&mut self.at, &mut self.partner);
                    } else {
                        self.flipped = !self.flipped;
                    }
                    self.settle(window);
                }
                _ => return None,
            },
            _ if !bare => return None,
            Key::Left if mods.shift => {
                self.pan_by([NUDGE, 0.0], window);
            }
            Key::Right if mods.shift => {
                self.pan_by([-NUDGE, 0.0], window);
            }
            Key::Up if mods.shift => {
                self.pan_by([0.0, NUDGE], window);
            }
            Key::Down if mods.shift => {
                self.pan_by([0.0, -NUDGE], window);
            }
            Key::Left => self.turn(-1, window),
            Key::Right => self.turn(1, window),
            Key::Up => self.turn_partner(-1, window),
            Key::Down => self.turn_partner(1, window),
            _ => return None,
        }
        Some(false)
    }

    fn wheel(&mut self, event: WheelEvent, pane: [f32; 2], window: [f32; 2], tx: &mut Tx) -> bool {
        if event.mods.ctrl || event.mods.cmd {
            let anchor = [event.x - pane[0] / 2.0, event.y - pane[1] / 2.0];
            self.zoom_at(
                self.view.scale * math::wheel_zoom_factor(-event.dy),
                anchor,
                window,
            );
        } else if !self.pan_by([event.dx, event.dy], window) {
            tx.live_only();
        }
        true
    }

    fn magnify(&mut self, event: MagnifyEvent, pane: [f32; 2], window: [f32; 2]) -> bool {
        let delta_y = if event.wheel {
            -event.delta * 200.0
        } else {
            -100.0 * (1.0 + event.delta).max(0.01).ln()
        };
        let anchor = [event.x - pane[0] / 2.0, event.y - pane[1] / 2.0];
        self.zoom_at(
            self.view.scale * math::wheel_zoom_factor(delta_y),
            anchor,
            window,
        );
        true
    }

    fn drag(&mut self, drag: &Drag, window: [f32; 2], tx: &mut Tx) {
        let at = [drag.x, drag.y];
        match drag.phase {
            Phase::Down => {
                tx.focus(KEY, false);
                self.grab = Some(at);
            }
            Phase::Move => {
                if let Some(grab) = self.grab {
                    self.grab = Some(at);
                    if !self.pan_by([at[0] - grab[0], at[1] - grab[1]], window) {
                        tx.live_only();
                    }
                }
            }
            Phase::Up => self.grab = None,
        }
    }
}

/// Opens the pictures of ask `ask` over the window on the one at `path`; false when the ask
/// does not show that picture.
pub(super) fn open(state: &mut State, ask: &str, path: &str, tx: &mut Tx) -> bool {
    let Some(shown) = state.facts.asks.iter().find(|a| a.id == ask) else {
        return false;
    };
    let pictures = images::pictures_of_ask(shown);
    let Some(at) = pictures.iter().position(|(file, _)| file == path) else {
        return false;
    };
    let pictures: Vec<Picture> = pictures
        .into_iter()
        .map(|(path, alt)| Picture {
            source: Source {
                reader: Reader::Ask(ask.to_owned()),
                path,
            },
            alt,
            look: Look::Reading,
        })
        .collect();
    let sources: Vec<Source> = pictures.iter().map(|p| p.source.clone()).collect();
    let partner = (at + 1) % pictures.len();
    state.pictures.gallery = Some(Gallery {
        pictures,
        at,
        partner,
        two: false,
        flipped: false,
        view: FIT_VIEW,
        pan: Live::new([0.0, 0.0]),
        grab: None,
        playing: false,
        speed: 0,
        clock: 0.0,
        last: None,
        ready: 0,
    });
    for source in sources {
        images::fetch(state, source, arrived, tx);
    }
    tx.focus(KEY, false);
    true
}

fn arrived(state: &mut State, source: Source, bytes: Option<Vec<u8>>) {
    let pictures = &mut state.pictures;
    let (Some(cache), Some(gallery)) = (pictures.cache.as_ref(), pictures.gallery.as_mut()) else {
        return;
    };
    let Some(picture) = gallery.pictures.iter_mut().find(|p| p.source == source) else {
        return;
    };
    picture.look = match bytes.map(Arc::<[u8]>::from) {
        None => Look::Failed,
        Some(bytes) => match Reel::open(bytes.clone()) {
            Some(mut reel) => {
                let [w, h] = reel.size();
                let pixels = Pixels::from_rgba(w, h, reel.show(0).to_vec());
                let clip = Clip {
                    reel,
                    pixels,
                    spare: Vec::new(),
                    frame: 0,
                    said: LiveText::new(""),
                };
                clip.said.set(clip.said());
                Look::Clip(Box::new(clip))
            }
            None => Look::Still(cache.load_across_still(bytes, WHOLE, 1.0)),
        },
    };
    let window = state.pictures.window;
    if let Some(gallery) = state.pictures.gallery.as_mut() {
        gallery.settle(window);
    }
}

/// Plays the shown clips. True when the view must be built again: a picture became ready.
pub(super) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let window = state.pictures.window;
    let Some(gallery) = state.pictures.gallery.as_mut() else {
        return false;
    };
    let ready = gallery
        .pictures
        .iter()
        .filter(|p| p.natural().is_some() || p.failed())
        .count();
    let built = ready != gallery.ready;
    if built {
        gallery.ready = ready;
        gallery.look(gallery.view, window);
    }
    if !gallery.playing || gallery.leading_clip().is_none() || !tx.window_visible() {
        gallery.last = None;
        return built;
    }
    let speed = SPEEDS[gallery.speed];
    gallery.clock += gallery.last.map_or(0.0, |last| (now - last).max(0.0)) * speed;
    gallery.last = Some(now);
    gallery.follow_clock();
    let next = (gallery.shown().into_iter())
        .filter_map(|i| gallery.pictures[i].clip())
        .map(|clip| clip.reel.until_next(gallery.clock))
        .fold(f64::INFINITY, f64::min);
    if next.is_finite() {
        tx.wake_after(Duration::from_secs_f64(next / speed));
    }
    built
}

fn lens(state: &mut State) -> Option<(&mut Gallery, [f32; 2])> {
    let window = state.pictures.window;
    Some((state.pictures.gallery.as_mut()?, window))
}

fn close(state: &mut State) {
    state.pictures.gallery = None;
}

/// The gallery over the window, when it is open.
pub(super) fn view(state: &State, window_controls: f32, t: &Tokens) -> Option<El> {
    let gallery = state.pictures.gallery.as_ref()?;
    let window = state.pictures.window;
    let shown = gallery.shown();
    let (lefts, top, pane) = panes(window, shown.len());
    let total = gallery.pictures.len();
    let mut children = Vec::new();
    for (slot, index) in shown.iter().enumerate() {
        let picture = &gallery.pictures[*index];
        let left = lefts[slot];
        let label_left = if window_controls > 0.0 {
            left.max(window_controls + GAP)
        } else {
            left
        };
        let label_width = pane[0] - (label_left - left);
        let drawn = match (&picture.look, picture.natural()) {
            (Look::Still(image), Some(natural)) => Some((image.pixels().clone(), natural)),
            (Look::Clip(clip), Some(natural)) => Some((clip.pixels.clone(), natural)),
            _ => None,
        };
        let inside = match drawn {
            Some((pixels, natural)) => {
                let k = fit(natural, pane) * gallery.view.scale;
                let [w, h] = [natural[0] * k, natural[1] * k];
                el().key(format!("gallery.picture.{slot}"))
                    .role("image")
                    .label(picture.named())
                    .absolute((pane[0] - w) / 2.0, (pane[1] - h) / 2.0)
                    .size(w, h)
                    .live_offset(&gallery.pan)
                    .pixels(&pixels)
            }
            None => {
                let said = if picture.failed() {
                    "Could not read this picture"
                } else {
                    "Reading…"
                };
                words(said, Type::Small, t.text_secondary).absolute(PAD, PAD)
            }
        };
        let body = el()
            .key(format!("gallery.pane.{slot}"))
            .absolute(left, top)
            .size(pane[0], pane[1])
            .fill(t.bg_app)
            .clip_soft(0.0)
            .on_wheel(move |state: &mut State, event: WheelEvent, tx: &mut Tx| {
                lens(state).is_some_and(|(g, window)| g.wheel(event, pane, window, tx))
            })
            .on_magnify(move |state: &mut State, event: MagnifyEvent, _: &mut Tx| {
                lens(state).is_some_and(|(g, window)| g.magnify(event, pane, window))
            })
            .on_drag(|state: &mut State, drag: &mut Drag, tx: &mut Tx| {
                if let Some((g, window)) = lens(state) {
                    g.drag(drag, window, tx);
                }
            })
            .child(inside);
        children.push(rounded(body, Radius::Card));
        children.push(
            words(
                format!("{} of {total} · {}", index + 1, picture.named()),
                Type::Name,
                t.text_primary,
            )
            .key(format!("gallery.caption.{slot}"))
            .absolute(label_left, 10.0)
            .w(label_width),
        );
        if let Some(clip) = picture.clip() {
            children.push(
                words(clip.said(), Type::Small, t.text_secondary)
                    .key(format!("gallery.frame.{slot}"))
                    .absolute(label_left, 32.0)
                    .w(label_width)
                    .live_text(&clip.said),
            );
        }
    }
    let zoom = gallery
        .level(window)
        .map_or_else(String::new, |level| format!(" · {:.0}%", level * 100.0));
    let motion = match gallery.leading_clip() {
        None => String::new(),
        Some(_) if gallery.playing => format!(" · playing at {}x", SPEEDS[gallery.speed]),
        Some(_) => format!(" · paused at {}x", SPEEDS[gallery.speed]),
    };
    let mode = match (gallery.two, gallery.flipped) {
        (true, _) => "Two together",
        (false, false) => "One picture",
        (false, true) => "Flipped",
    };
    let foot = Stack::tight()
        .absolute(SIDE, window[1] - BOTTOM + 8.0)
        .w((window[0] - 2.0 * SIDE).max(1.0))
        .child(words(format!("{mode}{zoom}{motion}"), Type::Name, t.text_primary).key("gallery.status"))
        .child(
            words(
                "← → picture · ↑ ↓ other picture · v two together · f flip · space play or pause · , . frame · [ ] slower, faster · + − 0 1 or ctrl+scroll zoom · drag or shift+arrows pan · esc fit, then close",
                Type::Small,
                t.text_secondary,
            )
            .key("gallery.hints"),
        );
    Some(
        el().key(KEY)
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(t.bg_app)
            .focusable(true)
            .no_focus_ring()
            .modal_tx(false, |state: &mut State, _: &mut Tx| close(state))
            .on_key(|state: &mut State, event: &KeyEvent, _: &mut Tx| {
                let Some((gallery, window)) = lens(state) else {
                    return false;
                };
                match gallery.key(event, window) {
                    Some(true) => {
                        close(state);
                        true
                    }
                    Some(false) => true,
                    None => false,
                }
            })
            .children(children)
            .child(foot),
    )
}
