use rune::{Color, El, Shape, canvas, col, el, row};

use crate::system::{Radius, Space, Type, door, focus, width_of, words};
use crate::{Frame, Tokens};

/// A usage limit as a column: its fill is the share `left` of it, and the line across it the share of `time` left until
/// it resets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimitColumn {
    pub left: f32,
    pub time: f64,
    pub ink: Color,
}

/// What the card says of one limit beside its column.
pub struct LimitBlock {
    pub name: String,
    pub column: LimitColumn,
    pub left: String,
    pub until_reset: String,
    pub resets: String,
    pub pace: Option<String>,
}

const HIGH: f32 = 14.0;
const WIDE: f32 = 6.0;
const LINE_HIGH: f32 = 1.5;
const LINE_WIDE: f32 = 9.0;
const LINE_EDGE: f32 = 0.5;
const ON_CARD: f32 = 4.0;
/// The least width of a block. It holds "Lasts until the reset at this pace", 180 wide in `Small`, so that the blocks
/// keep their place as their words change.
const BLOCK_WIDE: f32 = 184.0;
const BETWEEN: Space = Space::S24;

/// The line stands on half points, each a pixel of a Retina screen.
const LINE_STEPS: f64 = 2.0;

/// The lowest step of the line, on the foot of its column.
fn lowest(zoom: f32) -> f64 {
    f64::from((HIGH - LINE_HIGH) * zoom) * LINE_STEPS
}

/// How many steps the line stands under the top of its column.
fn line_at(time: f64, zoom: f32) -> f64 {
    let top = (1.0 - time) * f64::from(HIGH * zoom) - f64::from(LINE_HIGH * zoom) / 2.0;
    (top * LINE_STEPS).round().clamp(0.0, lowest(zoom))
}

/// The share of time left at which the line of a column in the chat moves next, once `time` is left, and 0 for a line
/// that stays until the reset.
pub fn limit_line_moves_at(time: f64) -> f64 {
    let at = line_at(time, 1.0);
    if at >= lowest(1.0) {
        return 0.0;
    }
    let next = at + 0.5;
    let top = next / LINE_STEPS + f64::from(LINE_HIGH) / 2.0;
    1.0 - top / f64::from(HIGH)
}

impl LimitColumn {
    fn draw(self, zoom: f32, ground: Color, t: &Tokens) -> El {
        let (high, wide, radius) = (HIGH * zoom, WIDE * zoom, zoom);
        let left = (self.left.clamp(0.0, 1.0) * high).max(zoom);
        let x = (LINE_WIDE - WIDE) / 2.0 * zoom;
        let line = LINE_HIGH * zoom;
        let top = (line_at(self.time, zoom) / LINE_STEPS) as f32;
        let edge = LINE_EDGE * zoom;
        let shape = Shape::new()
            .rounded_rect([x, 0.0, wide, high], radius, t.border)
            .rounded_rect([x, high - left, wide, left], radius, self.ink)
            .rect(
                [0.0, top - edge, LINE_WIDE * zoom, line + 2.0 * edge],
                ground,
            )
            .rect([0.0, top, LINE_WIDE * zoom, line], t.text_primary);
        canvas(shape).size(LINE_WIDE * zoom, high).a11y_hidden()
    }
}

/// A column for each usage limit of a chat, beside its context meter. `label` says them in words.
pub fn chat_limits(
    key: impl Into<String>,
    label: String,
    limits: impl IntoIterator<Item = LimitColumn>,
    open: bool,
    t: &Tokens,
) -> El {
    let columns = limits
        .into_iter()
        .map(|limit| limit.draw(1.0, t.bg_input, t));
    let marks = door::limit_columns(row())
        .key(key.into())
        .role("button")
        .label(label)
        .expanded(open)
        .focusable(true)
        .items_center()
        .children(columns);
    focus::ring(
        door::corner(door::inset(marks, Space::S4, Space::S4), Radius::Control),
        t,
    )
}

fn mark_line(mark: El, said: String, ink: Color) -> El {
    door::gap(row().items_center(), Space::S6)
        .child(row().w(WIDE).center().a11y_hidden().child(mark))
        .child(words(said, Type::Small, ink).single_line())
}

/// One limit on the card: its column drawn large, and what its fill and its line say in words.
fn chat_limit_block(limit: LimitBlock, wide: f32, t: &Tokens) -> El {
    let fill = Shape::new().rounded_rect([0.0, 0.0, 5.0, 9.0], 1.0, limit.column.ink);
    let fill = canvas(fill).size(5.0, 9.0);
    let line = el().w(WIDE).h(2.0).fill(t.text_primary);
    let said = door::gap(col(), Space::S4)
        .child(mark_line(fill, limit.left, t.text_primary))
        .child(mark_line(line, limit.until_reset, t.text_secondary));
    let drawn = door::gap(row().items_center(), Space::S12)
        .child(limit.column.draw(ON_CARD, Frame::panel(t).fill(), t))
        .child(said);
    let quiet = |said: String| words(said, Type::Small, t.text_tertiary).single_line();
    door::gap(col().w(wide), Space::S8)
        .child(words(limit.name, Type::Control, t.text_primary).single_line())
        .child(drawn)
        .child(quiet(limit.resets))
        .children(limit.pace.map(quiet))
}

/// The card's blocks side by side where `room` holds them all, or under each other, and how wide they stand.
pub fn chat_limit_blocks(limits: Vec<LimitBlock>, room: f32, t: &Tokens) -> (El, f32) {
    let count = limits.len() as f32;
    let paces = limits.iter().filter_map(|limit| limit.pace.clone());
    let block = paces.fold(BLOCK_WIDE, |wide, pace| {
        wide.max(width_of(pace, Type::Small).ceil())
    });
    let beside = count * block + (count - 1.0) * BETWEEN.pt();
    let (lane, wide) = match beside <= room {
        true => (row().items_start(), beside),
        false => (col(), block),
    };
    let blocks = (limits.into_iter()).map(|limit| chat_limit_block(limit, block, t));
    (door::gap(lane, BETWEEN).children(blocks), wide)
}
