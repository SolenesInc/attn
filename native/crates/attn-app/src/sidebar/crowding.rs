//! What the title bar's middle, such as the queue bar's desktop chips, gives up while its parts
//! would overlap. The view reads where the middle's content and its box were laid out, at the
//! text size in use, and is built again before the frame paints when they moved, so a bar that
//! changes shows what fits from its first frame. Each step is
//! taken only while something would overlap, and steps back once the bar is as wide as that
//! step's content last needed, for as long as what the bar holds is unchanged.

use rune::{Cx, Tx};

use crate::State;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum GivenUp {
    #[default]
    Nothing,
    Crumbs,
    Strip,
    Desktops,
    ProfileName,
    Chips,
    Shelf,
    PillWord,
}

const STEPS: [GivenUp; 7] = [
    GivenUp::Crumbs,
    GivenUp::Strip,
    GivenUp::Desktops,
    GivenUp::ProfileName,
    GivenUp::Chips,
    GivenUp::Shelf,
    GivenUp::PillWord,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DesktopWidths {
    pub(super) full: f32,
    pub(super) gathered: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Contents {
    desktop: Option<String>,
    desktop_widths: Option<DesktopWidths>,
    runs: bool,
    critical: bool,
    shelf: Option<(String, [usize; 3])>,
    profile: String,
    scale: u32,
    sidebar: u32,
}

impl Contents {
    pub(super) fn new(state: &State, desktop_widths: Option<DesktopWidths>) -> Self {
        let facts = &state.facts;
        let runs = desktop_widths.is_some()
            && !crate::automations::runs::on_desktops(facts, state.window.now_ms).is_empty();
        Self {
            desktop: facts.current_desktop().map(|d| d.id.clone()),
            desktop_widths,
            runs,
            critical: facts.notifications.unread_critical > 0,
            shelf: crate::desktop::shelf_columns(state),
            profile: facts.profiles.selected.clone(),
            scale: (crate::settings::text_scale(&facts.settings) * 100.0).round() as u32,
            sidebar: super::width::of(state).round() as u32,
        }
    }

    fn frees_room(&self, step: GivenUp) -> bool {
        let queue_bar = self.desktop_widths.is_some();
        match step {
            GivenUp::Nothing | GivenUp::ProfileName | GivenUp::Shelf => true,
            GivenUp::Strip => queue_bar && self.critical,
            GivenUp::Desktops => {
                self.runs
                    || self
                        .desktop_widths
                        .is_some_and(|widths| widths.full > widths.gathered)
            }
            GivenUp::Crumbs | GivenUp::Chips | GivenUp::PillWord => queue_bar,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Crowding {
    taken: Vec<(GivenUp, f32)>,
    contents: Contents,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Room {
    /// What the bar held and had given up as the view last built it.
    built: Option<(Contents, GivenUp)>,
    /// The key of the element that last drew each part.
    keys: [Option<String>; PARTS],
    widths: [f32; PARTS],
    crowding: Option<Crowding>,
    /// A step was taken, and the bar has not been measured since.
    unsettled: bool,
}

pub(super) fn given_up(state: &State, held: &Contents) -> GivenUp {
    let room = state.window.queue_bar_room.borrow();
    match &room.crowding {
        Some(crowding) if crowding.contents == *held => crowding
            .taken
            .last()
            .map_or(GivenUp::Nothing, |(step, _)| *step),
        _ => GivenUp::Nothing,
    }
}

/// Settles what the title bar gives up against the layout of the bar the view last built.
pub(crate) fn settle(state: &State, cx: &Cx<State>) {
    let room = &mut *state.window.queue_bar_room.borrow_mut();
    let width = |key: &str| cx.layout_with(key, |[_, _, w, _]| w);
    for (key, held) in room.keys.iter().zip(&mut room.widths) {
        if let Some(w) = key.as_deref().and_then(width) {
            *held = w;
        }
    }
    let Some((contents, drawn)) = room.built.clone() else {
        return;
    };
    let bar_w = width(BAR);
    let middle_right = cx.layout_with(MIDDLE, |[x, _, w, _]| x + w);
    let content_right = cx.layout_with(&end_key(drawn), |[x, ..]| x);
    if let (Some(bar_w), Some(middle), Some(content)) = (bar_w, middle_right, content_right) {
        measure(room, bar_w, content - middle, contents, drawn);
    }
}

pub(crate) const BAR: &str = "titlebar";
pub(crate) const MIDDLE: &str = "titlebar.middle";

fn end_key(drawn: GivenUp) -> String {
    format!("titlebar.middle.end.{drawn:?}")
}

/// The middle's `content` across the whole middle, its parts in a row whose end is measured
/// with what the bar held and had given up as `state`'s view built it. The end is its own
/// element for each set of steps drawn, so a drawing reports where it ends even where the last
/// one ended. A commit builds the view again only so many times, so while a step taken waits to
/// be measured, the end's layout asks for one more commit.
pub(super) fn filled(state: &State, content: rune::El, held: Contents, drawn: GivenUp) -> rune::El {
    state.window.queue_bar_room.borrow_mut().built = Some((held, drawn));
    content
        .grow(1.0)
        .shrink()
        .child(rune::el().key(end_key(drawn)).w(0.0).on_layout_tx(
            |state: &mut State, _, tx: &mut Tx| {
                if !state.window.queue_bar_room.borrow().unsettled {
                    tx.live_only();
                }
            },
        ))
}

fn measure(room: &mut Room, bar_w: f32, overflow: f32, contents: Contents, drawn: GivenUp) {
    room.unsettled = false;
    let crowding = room.crowding.get_or_insert_with(|| Crowding {
        taken: Vec::new(),
        contents: contents.clone(),
    });
    if crowding.contents != contents {
        *crowding = Crowding {
            taken: Vec::new(),
            contents: contents.clone(),
        };
    }
    let mut last = crowding.taken.last().map_or(GivenUp::Nothing, |(s, _)| *s);
    if drawn != last {
        room.unsettled = true;
        return;
    }
    if overflow > 0.5 {
        let mut left = overflow;
        while left > 0.5 {
            let Some(next) = STEPS
                .into_iter()
                .find(|step| *step > last && contents.frees_room(*step))
            else {
                break;
            };
            crowding.taken.push((next, bar_w + left));
            room.unsettled = true;
            last = next;
            match freed_by(&room.widths, next, &contents) {
                Some(freed) => left -= freed,
                None => break,
            }
        }
    } else {
        while crowding
            .taken
            .last()
            .is_some_and(|(_, needed)| bar_w >= *needed)
        {
            crowding.taken.pop();
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Part {
    Trail,
    Caret,
    Strip,
    Profile,
    Chips,
    Runs,
    Shelf,
}

const PARTS: usize = 7;

/// The room `step` frees from a bar holding `contents`, when it is known before the step is
/// taken: the part it removes and the gap before it, for the crumbs all of the pill's trail
/// but its caret, and for gathering the desktops the runs chip and what the chips stand
/// past their gathered width. Saying only the waiting number leaves something in the
/// pill's place, and a profile pill last laid out short says nothing of its whole name, so
/// what they free is measured after.
fn freed_by(widths: &[f32; PARTS], step: GivenUp, contents: &Contents) -> Option<f32> {
    let gap = attn_ui::blocks::Inline::joined_gap();
    let wide = |part: Part| widths[part as usize];
    match step {
        GivenUp::Crumbs => Some((wide(Part::Trail) - wide(Part::Caret)).max(0.0)),
        GivenUp::Desktops => {
            let runs = if contents.runs {
                wide(Part::Runs) + gap
            } else {
                0.0
            };
            let chips = contents
                .desktop_widths
                .map_or(0.0, |widths| (wide(Part::Chips) - widths.gathered).max(0.0));
            Some(runs + chips)
        }
        GivenUp::Strip => Some(wide(Part::Strip) + gap),
        GivenUp::ProfileName if wide(Part::Profile) <= PROFILE_SHORT_W => None,
        GivenUp::ProfileName => Some(wide(Part::Profile) - PROFILE_SHORT_W),
        GivenUp::Chips => Some(wide(Part::Chips) + gap),
        GivenUp::Shelf => Some(wide(Part::Shelf) + gap),
        GivenUp::Nothing | GivenUp::PillWord => None,
    }
}

/// `content`, measured as the bar's `part`.
pub(crate) fn part(state: &State, content: rune::El, part: Part) -> rune::El {
    let content = match content.key_ref() {
        Some(_) => content,
        None => content.key(format!("titlebar.part.{}", part as usize)),
    };
    state.window.queue_bar_room.borrow_mut().keys[part as usize] =
        content.key_ref().map(ToString::to_string);
    content
}

/// The profile pill's widest while the title bar is crowded: its caret and the room around it,
/// with the name's first few letters.
pub(crate) const PROFILE_SHORT_W: f32 = 64.0;
