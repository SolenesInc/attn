//! What the title bar gives up while its parts would overlap: attn's own parts and those of the
//! module screens in it, in one order. The view reads where the bar's parts were laid out, at the
//! text size in use, and is built again before the frame paints when they moved, so a bar that
//! changes shows what fits from its first frame. Each step is
//! taken only while something would overlap, and steps back once the bar is as wide as that
//! step's content last needed, for as long as what the bar holds is unchanged.

use std::collections::BTreeMap;

use attn_tile::Data;
use attn_tile::give_way::{Frees, GivesWay};
use rune::{Cx, El, Tx, el};

use crate::State;
use crate::module::Stands;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DesktopWidths {
    pub(super) full: f32,
    pub(super) gathered: f32,
}

/// How attn's own middle of the bar gives way.
#[derive(Default)]
pub(crate) struct Middle {
    pub(super) gives_way: GivesWay,
    pub(super) desktops: Option<DesktopWidths>,
}

/// What decides how much room the bar needs. A change starts its steps over.
#[derive(Clone, Debug, PartialEq)]
struct Held {
    desktop: Option<String>,
    desktops: Option<DesktopWidths>,
    shelf: HeldShelf,
    profile: String,
    scale: u32,
    sidebar: u32,
    drawings: Vec<Said>,
}

/// The shelf the bar holds: the module screen picked for it, or attn's own with its columns.
#[derive(Clone, Debug, PartialEq)]
enum HeldShelf {
    Picked(String),
    Own(Option<(String, [usize; 3])>),
}

/// What a drawing in the bar says of the room it needs. A screen beside the middle that never
/// says it is known by its width.
#[derive(Clone, Debug, PartialEq)]
enum Said {
    Steps(Vec<Data>, BTreeMap<u32, Vec<Frees>>),
    Width(u32),
}

/// The bar as the view last built it.
#[derive(Clone, Debug)]
struct Built {
    step: u32,
    held: Held,
    drawings: Vec<GivesWay>,
    /// The parts of which the furthest right ends the middle's content.
    ends: Vec<String>,
    /// How far from the window's edge the bar's last part ends.
    trailing: f32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Room {
    built: Option<Built>,
    /// The steps taken, each with how wide a bar its content needed.
    taken: Vec<(u32, f32)>,
    /// How often the steps taken changed.
    turns: u64,
    /// The steps taken changed, and the bar has not been measured since.
    unsettled: bool,
}

impl Room {
    fn step(&self) -> u32 {
        self.taken.last().map_or(0, |(step, _)| *step)
    }

    fn turned(&mut self) {
        self.turns += 1;
        self.unsettled = true;
    }
}

/// The highest step the title bar took, or 0.
pub(crate) fn step(state: &State) -> u32 {
    state.window.queue_bar_room.borrow().step()
}

pub(crate) const BAR: &str = "titlebar";
pub(crate) const MIDDLE: &str = "titlebar.middle";
pub(crate) const RIGHT: &str = "titlebar.right";

/// Settles what the title bar gives up against the layout of the bar the view last built.
pub(crate) fn settle(state: &State, cx: &Cx<State>) {
    let room = &mut *state.window.queue_bar_room.borrow_mut();
    room.unsettled = false;
    let Some(built) = &room.built else {
        return;
    };
    let at = |key: &str| laid_out(cx, key);
    let (Some([bar_x, bar_w]), Some([middle_x, middle_w])) = (at(BAR), at(MIDDLE)) else {
        return;
    };
    let end = |[x, w]: [f32; 2]| x + w;
    let content = (built.ends.iter())
        .filter_map(|key| at(key).map(end))
        .reduce(f32::max);
    let within = content.map_or(0.0, |content| content - (middle_x + middle_w));
    let past = at(RIGHT).map_or(0.0, |right| end(right) - (bar_x + bar_w - built.trailing));
    let mut left = within.max(0.0) + past.max(0.0);
    let before = room.taken.last().map_or(0, |(step, _)| *step);
    if left > OVERLAPS {
        while left > OVERLAPS {
            let last = room.taken.last().map_or(0, |(step, _)| *step);
            let listed = built.drawings.iter().flat_map(|part| part.steps.keys());
            let Some(next) = listed.copied().filter(|step| *step > last).min() else {
                break;
            };
            room.taken.push((next, bar_w + left));
            let freed = built.drawings.iter().map(|part| part.freed(next, &at));
            match freed.sum::<Option<f32>>() {
                Some(freed) => left -= freed,
                None => break,
            }
        }
    } else {
        while (room.taken.last()).is_some_and(|(_, needed)| bar_w >= *needed) {
            room.taken.pop();
        }
    }
    if room.step() != before {
        room.turned();
    }
}

/// Rects are rounded to the device's pixels, so parts that touch can read as this much over.
const OVERLAPS: f32 = 0.5;

fn laid_out(cx: &Cx<State>, key: &str) -> Option<[f32; 2]> {
    cx.layout_with(key, |[x, _, w, _]| [x, w])
}

/// Keeps the bar the view just built, to be measured once it is laid out, and says whether the
/// view must build it again: what it holds changed, so its steps start over. What changes along
/// with a step is that step's doing.
pub(crate) fn built(state: &State, cx: &Cx<State>, middle: Middle, trailing: f32) -> bool {
    let facts = &state.facts;
    let mut ends = middle.gives_way.ends.clone();
    let own = [middle.gives_way, crate::profile_switcher::gives_way()];
    let mut drawings = own.to_vec();
    let mut said: Vec<Said> = own.into_iter().map(Said::of).collect();
    for screen in crate::module::title_bar_drawings(state) {
        let width = || laid_out(cx, &screen.key).map_or(0, |[_, w]| w.round() as u32);
        let beside = screen.stands == Stands::Beside;
        said.push(match !beside || screen.gives_way.says_its_room() {
            true => Said::of(screen.gives_way.clone()),
            false => Said::Width(width()),
        });
        if screen.stands == Stands::Middle {
            ends.extend(screen.gives_way.ends.iter().cloned());
        }
        drawings.push(screen.gives_way);
    }
    let held = Held {
        desktop: facts.current_desktop().map(|d| d.id.clone()),
        desktops: middle.desktops,
        shelf: match crate::module::shelf_screen(facts) {
            Some(screen) => HeldShelf::Picked(screen.named()),
            None => HeldShelf::Own(crate::desktop::shelf_columns(state)),
        },
        profile: facts.profiles.selected.clone(),
        scale: (crate::settings::text_scale(&facts.settings) * 100.0).round() as u32,
        sidebar: super::width::of(state).round() as u32,
        drawings: said,
    };
    let room = &mut *state.window.queue_bar_room.borrow_mut();
    let step = room.step();
    let starts_over =
        step > 0 && (room.built.as_ref()).is_some_and(|was| was.step == step && was.held != held);
    if starts_over {
        room.taken.clear();
        room.turned();
    }
    let built = Built {
        step,
        held,
        drawings,
        ends,
        trailing,
    };
    built.heard(cx);
    room.built = Some(built);
    starts_over
}

impl Said {
    fn of(drawing: GivesWay) -> Said {
        Said::Steps(drawing.holds, drawing.steps)
    }
}

impl Built {
    /// Reads where each part is, so that the view is built again when the layout moves one.
    fn heard(&self, cx: &Cx<State>) {
        let parts = self.drawings.iter().flat_map(GivesWay::parts);
        for key in parts.chain([BAR, MIDDLE, RIGHT]) {
            laid_out(cx, key);
        }
    }
}

/// Has a bar whose steps changed measured. A commit builds the view again only so many times, so
/// while a change waits to be measured, the layout of this part asks for one more commit. It is
/// its own element for each change, so that each is laid out anew.
pub(crate) fn settling(state: &State) -> El {
    let turns = state.window.queue_bar_room.borrow().turns;
    el().key(format!("titlebar.settling.{turns}"))
        .absolute(0.0, 0.0)
        .on_layout_tx(|state: &mut State, _, tx: &mut Tx| {
            if !state.window.queue_bar_room.borrow().unsettled {
                tx.live_only();
            }
        })
}
