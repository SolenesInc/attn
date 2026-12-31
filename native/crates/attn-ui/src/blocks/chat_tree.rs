use rune::{Edge, El, Icon, Shape, Spring, SpringPair, Transition, col, row};

use super::chat::{CHAT_MEASURE, DiffSign, chat_measure};
use crate::Tokens;
use crate::backdrop::Backdrop;
use crate::system::{IconSize, Radius, Space, Type, door, icon, layers, words};

/// The width under which the tree covers the chat, from D5 on s-t0xqm1.
pub const CHAT_TREE_BESIDE: f32 = 720.0;
/// How high a row of the tree stands, from the prototype on s-t0xqm1, as are the sizes below.
pub const CHAT_TREE_ROW: f32 = 34.0;

/// How wide the tree stands beside the chat.
pub const CHAT_TREE_WIDTH: f32 = 330.0;
const FIRST_LINE: f32 = 22.0;
const STEP: f32 = 20.0;
const DEEPEST: f32 = 110.0;
const LINE: f32 = 2.0;
const BEND: f32 = 10.0;
const DOT: f32 = 4.5;
const DOT_HERE: f32 = 7.0;
const DOT_EDGE: f32 = 1.8;
const DOT_RING: f32 = 3.0;
const PANEL_LINE: f32 = 34.0;
const UNDER_SAID: f32 = 28.0;
const SHEET_WIDTH: f32 = 520.0;
const SHEET_SLIDE: f32 = 30.0;

/// The tree opens, and its rows move, in the time that the prototype took.
const OPENS: Spring = Spring::new(0.22, 0.0);

/// The lines of a row of the tree, each `true` where it leads to the place shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChatTreeLines {
    /// Lines of the branches around the row's own that go on past it, by how deep they are.
    pub past: Vec<(usize, bool)>,
    /// The line from the place before.
    pub from: Option<bool>,
    /// The row begins a branch, so that line comes from the branch around it.
    pub branches_off: bool,
    /// The line to the places after.
    pub on: Option<bool>,
}

/// A place of a chat, as a row of its tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TreePlace {
    pub said: String,
    pub added: i64,
    pub removed: i64,
    pub depth: usize,
    pub lines: ChatTreeLines,
    /// It is on the way to the place shown.
    pub on_the_way: bool,
    pub shown: bool,
    /// The agent is here while the screen shows another place.
    pub latest: bool,
}

fn line_at(depth: usize, deepest: usize) -> f32 {
    FIRST_LINE + depth as f32 * step(deepest)
}

fn step(deepest: usize) -> f32 {
    STEP.min(DEEPEST / deepest.max(1) as f32)
}

fn drawn_lines(place: &TreePlace, deepest: usize, t: &Tokens) -> El {
    let ink = |shown| if shown { t.focus } else { t.border };
    let (x, middle) = (line_at(place.depth, deepest), CHAT_TREE_ROW / 2.0);
    let lines = &place.lines;
    let around = line_at(place.depth.saturating_sub(1), deepest);
    let bend = BEND.min((x - around) / 2.0);
    let curve = (0..=8).map(|i| {
        let at = i as f32 / 8.0;
        let rest = 1.0 - at;
        [around + bend * at * at, middle - bend * rest * rest]
    });
    let straight = |x: f32, from: f32, to: f32| vec![[x, from], [x, to]];
    let from = lines.from.map(|shown| match lines.branches_off {
        true => (
            std::iter::once([around, 0.0])
                .chain(curve)
                .chain([[x, middle]])
                .collect(),
            shown,
        ),
        false => (straight(x, 0.0, middle), shown),
    });
    let past = (lines.past.iter()).map(|(depth, shown)| {
        (
            straight(line_at(*depth, deepest), 0.0, CHAT_TREE_ROW),
            *shown,
        )
    });
    let on = (lines.on).map(|shown| (straight(x, middle, CHAT_TREE_ROW), shown));
    let mut drawn: Vec<(Vec<[f32; 2]>, bool)> = past.chain(on).chain(from).collect();
    drawn.sort_by_key(|(_, shown)| *shown);
    let shape = (drawn.into_iter()).fold(Shape::new(), |shape, (points, shown)| {
        shape.stroke(points, LINE, ink(shown))
    });
    rune::canvas(shape)
        .absolute(0.0, 0.0)
        .size(x + DOT_HERE, CHAT_TREE_ROW)
}

fn dot(place: &TreePlace, deepest: usize, t: &Tokens) -> El {
    let (x, middle) = (line_at(place.depth, deepest), CHAT_TREE_ROW / 2.0);
    let (radius, fill, edge, ink) = match (place.shown, place.on_the_way) {
        (true, _) => (DOT_HERE, t.focus, DOT_RING, t.bg_selected),
        (false, true) => (DOT, t.focus, DOT_EDGE, t.focus),
        (false, false) => (DOT, t.bg_panel, DOT_EDGE, t.text_muted),
    };
    let dot = rune::el()
        .absolute(x - radius, middle - radius)
        .size(radius * 2.0, radius * 2.0)
        .fill(fill)
        .border(edge, ink);
    door::corner(dot, Radius::Round)
}

/// The lines that a message, a file or a folder added and removed.
pub fn chat_line_counts(added: i64, removed: i64, t: &Tokens) -> Option<El> {
    let count = |said: String, ink| words(said, Type::Mono, ink).single_line();
    (added > 0 || removed > 0).then(|| {
        door::gap(row().items_center(), Space::S6)
            .children((added > 0).then(|| count(format!("+{added}"), t.success)))
            .children((removed > 0).then(|| count(format!("−{removed}"), t.error)))
    })
}

/// A row of a chat's tree, where the deepest row lies `deepest` branches in.
pub fn chat_tree_row(key: impl Into<String>, place: &TreePlace, deepest: usize, t: &Tokens) -> El {
    let ink = match place.shown || place.on_the_way {
        true => t.text_primary,
        false => t.text_tertiary,
    };
    let kind = if place.shown {
        Type::Control
    } else {
        Type::Body
    };
    let ground = if place.shown {
        t.bg_selected
    } else {
        t.bg_panel
    };
    let said = words(place.said.clone(), kind, ink)
        .single_line()
        .truncate()
        .grow(1.0)
        .min_w(0.0);
    let latest = (place.latest).then(|| words("latest", Type::Small, t.accent).single_line());
    let label = door::gap(row().items_center().min_w(0.0).grow(1.0), Space::S8)
        .h(CHAT_TREE_ROW - 2.0)
        .fill(ground)
        .child(said)
        .children(chat_line_counts(place.added, place.removed, t))
        .children(latest);
    let label = door::corner(door::inset(label, Space::S8, Space::S0), Radius::Card);
    let named = match place.latest {
        true => format!("{}, latest", place.said),
        false => place.said.clone(),
    };
    door::sides(
        row().w_full().h(CHAT_TREE_ROW).items_center(),
        Space::S0,
        Space::S8,
    )
    .key(key.into())
    .role("treeitem")
    .label(named)
    .a11y_selected(place.shown)
    .child(drawn_lines(place, deepest, t))
    .child(rune::el().w(line_at(place.depth, deepest) + DOT_HERE + LINE))
    .child(layers::pressable(label, ground, t))
    .child(dot(place, deepest, t))
}

/// A chat's tree beside its messages, or over the whole chat where it `covers` it.
pub fn chat_tree(key: impl Into<String>, rows: El, covers: bool, t: &Tokens) -> El {
    let foot = (!covers).then(|| {
        let keys = |said: &str| words(said.to_owned(), Type::Small, t.text_tertiary).single_line();
        let line = door::gap(row().w_full().items_center(), Space::S12)
            .child(keys("↑ ↓ look"))
            .child(keys("↵ write there"))
            .child(keys("Esc back"));
        door::rule_above(door::inset(line, Space::S16, Space::S12), t.border_subtle)
    });
    let rows = door::rows(rows.w_full().grow(1.0).min_h(0.0), Space::S8, Space::S8);
    let tree = col()
        .key(key.into())
        .fill(t.bg_panel)
        .child(rows)
        .children(foot);
    let springs = SpringPair {
        enter: OPENS,
        exit: OPENS,
    };
    match covers {
        true => tree
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .transition(Transition::offset(0.0, 10.0).springs(springs)),
        false => tree
            .w(CHAT_TREE_WIDTH)
            .h_full()
            .border_sides([0.0, 1.0, 0.0, 0.0], t.border)
            .transition(
                Transition::move_edge(Edge::Leading)
                    .fade_last(0.01)
                    .springs(springs),
            ),
    }
}

/// What a send does from the place shown, at the top of the composer: what begins there, with
/// `back` to leave, over at most two `lines`.
pub fn chat_place_panel(
    key: impl Into<String>,
    said: String,
    back: El,
    lines: Vec<El>,
    t: &Tokens,
) -> El {
    let head = door::gap(row().w_full().h(PANEL_LINE).items_center(), Space::S8)
        .child(
            words(said, Type::Name, t.text_primary)
                .single_line()
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(back);
    let edge = Radius::Panel.pt();
    let panel = col()
        .key(key.into())
        .w_full()
        .fill(t.bg_panel)
        .border_sides([1.0, 1.0, 0.0, 1.0], t.focus)
        .child(head)
        .children(lines);
    door::round_corners(
        door::inset(panel, Space::S12, Space::S4),
        [edge, edge, 0.0, 0.0],
    )
}

/// A line of the panel: what `mark` stands for, `said`, and what can be done about it.
pub fn chat_place_line(
    key: impl Into<String>,
    mark: &'static Icon,
    said: El,
    acts: Vec<El>,
    t: &Tokens,
) -> El {
    door::gap(
        row().w_full().h(PANEL_LINE).items_center().min_w(0.0),
        Space::S8,
    )
    .key(key.into())
    .child(icon(mark, IconSize::Regular, t.text_tertiary))
    .child(said.grow(1.0).min_w(0.0))
    .child(door::gap(row().items_center(), Space::S4).children(acts))
}

/// Words of a line of the panel, with what they are about in `strong` before them.
pub fn chat_place_words(strong: Option<String>, said: String, t: &Tokens) -> El {
    door::gap(row().items_center().min_w(0.0), Space::S4)
        .children(strong.map(|strong| words(strong, Type::Body, t.text_primary).single_line()))
        .child(
            words(said, Type::Body, t.text_secondary)
                .single_line()
                .truncate()
                .min_w(0.0)
                .shrink(),
        )
}

/// What stands under a person's message: its edit and its versions.
pub fn chat_under_said(parts: Vec<El>) -> El {
    door::gap(row().h(UNDER_SAID).items_center(), Space::S4).children(parts)
}

/// Which of its versions a message is.
pub fn chat_version(before: El, said: String, next: El, t: &Tokens) -> El {
    row()
        .items_center()
        .child(before)
        .child(words(said, Type::Small, t.text_secondary).single_line())
        .child(next)
}

/// The line above a message that went on from another place, with `parts` that open what went.
pub fn chat_went_on(
    key: impl Into<String>,
    mark: &'static Icon,
    said: String,
    parts: Vec<El>,
    t: &Tokens,
) -> El {
    door::gap(
        row().w_full().flex_wrap().min_h(UNDER_SAID).items_center(),
        Space::S6,
    )
    .key(key.into())
    .child(icon(mark, IconSize::Small, t.text_tertiary))
    .child(words(said, Type::Small, t.text_tertiary).single_line())
    .children(parts)
}

/// Words in place of the messages of a branch that could not be read, with what to do.
pub fn chat_unread(said: String, retry: El, t: &Tokens) -> El {
    let told = door::gap(col().w_full().items_center(), Space::S12)
        .child(words(said, Type::Body, t.text_tertiary).wrap())
        .child(retry);
    chat_measure(told.max_w(CHAT_MEASURE).grow(1.0).center())
}

/// `sheet` at the right edge of the window, over a scrim.
pub fn chat_side_sheet(key: &str, sheet: El, t: &Tokens) -> [El; 2] {
    let slides = Transition::offset(SHEET_SLIDE, 0.0).springs(SpringPair {
        enter: OPENS,
        exit: OPENS,
    });
    let side = col()
        .key(format!("{key}.side"))
        .w(SHEET_WIDTH)
        .max_w_frac(1.0)
        .h_full()
        .fill(t.bg_tile)
        .border_sides([0.0, 0.0, 0.0, 1.0], t.border)
        .transition(slides)
        .child(sheet);
    [
        Backdrop::modal(t).draw(format!("{key}.scrim")),
        row()
            .key(format!("{key}.layer"))
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .justify_end()
            .child(side),
    ]
}

/// What stays over a sheet's list: what the sheet is about, then its other `parts`.
pub fn chat_sheet_top(about: String, parts: impl IntoIterator<Item = El>, t: &Tokens) -> El {
    let top = door::gap(col().w_full(), Space::S12)
        .child(words(about, Type::Body, t.text_tertiary).wrap())
        .children(parts);
    door::inset(top, Space::S0, Space::S6)
}

/// A list of a sheet, which scrolls on its own.
pub fn chat_sheet_list(rows: El) -> El {
    door::inset(rows.w_full().grow(1.0).min_h(0.0), Space::S8, Space::S8)
}

/// A line of a file's change, in a list of files.
pub fn chat_changed_line(sign: DiffSign, line: String, t: &Tokens) -> El {
    let (bg, ink) = sign.inks(t);
    let line = door::code_line(line, None, ink, t).wrap();
    door::inset(row().w_full().fill(bg).child(line), Space::S24, Space::S2)
}

/// The words of a summary, to edit or only to read.
pub fn chat_summary_words(edit: &rune::TextEdit, t: &Tokens) -> El {
    door::document::note_input(edit, t)
        .w_full()
        .color(t.text_primary)
        .caret(t.text_primary, crate::kit(t).selection())
}
