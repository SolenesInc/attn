use rune::{El, ScrollSpec, col, row};
use rune_kit::ScrollBar;

use super::Block;
use crate::Tokens;
use crate::system::{Size, Space, door};

/// The narrowest a monitor puts its list beside its picture, and the list's room there: a
/// process's name, CPU and memory, with 200 points left for its arguments.
const BESIDE: f32 = 760.0;
const LIST: f32 = 372.0;
/// What the controls over a picture and the line under a monitor take, with two lines of inks.
const AROUND: f32 = 132.0;
/// The share of a tall tile its picture takes, the least and the most of it, and the least a list
/// under it is worth scrolling in.
const SHARE: f32 = 0.52;
const PICTURE: [f32; 2] = [290.0, 620.0];
const LEAST_LIST: f32 = 160.0;

/// How a monitor lies in the room it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonitorLay {
    /// The list beside the picture.
    Beside,
    /// The list under the picture, scrolling in the room left.
    Under,
    /// Everything in one scroll, where the list has no room of its own.
    Whole,
}

/// A tile that watches something: its controls, a picture of it, the list the picture is about,
/// which scrolls, and a line at its foot.
pub struct Monitor {
    pub key: String,
    pub scroll: String,
    pub controls: Vec<Block>,
    pub picture: El,
    /// What stands over the list's columns and never scrolls away.
    pub over: Option<El>,
    /// The names of the list's columns, as a row of it.
    pub columns: El,
    pub list: Block,
    pub foot: El,
}

impl Monitor {
    pub fn lay([width, high]: [f32; 2]) -> MonitorLay {
        if width >= BESIDE {
            MonitorLay::Beside
        } else if high >= AROUND + PICTURE[0] + LEAST_LIST {
            MonitorLay::Under
        } else {
            MonitorLay::Whole
        }
    }

    /// The room for the picture in a tile of `size`.
    pub fn picture_room(size: [f32; 2]) -> [f32; 2] {
        let sides = 2.0 * Space::S12.pt();
        let room = (size[1] - AROUND).max(0.0);
        match Self::lay(size) {
            MonitorLay::Beside => [size[0] - LIST - sides, room.max(PICTURE[0])],
            MonitorLay::Under => [
                size[0] - sides,
                (room * SHARE).clamp(PICTURE[0], PICTURE[1]),
            ],
            MonitorLay::Whole => [size[0] - sides, PICTURE[0]],
        }
    }

    pub fn build(self, lay: MonitorLay, t: &Tokens) -> El {
        let side = |e: El| door::inset(e.w_full(), Space::S12, Space::S0);
        let controls = side(door::gap(col(), Space::S8))
            .children(self.controls.into_iter().map(|block| block.el));
        let picture = side(col()).child(self.picture);
        let rows = side(col()).child(self.list.el);
        let list = |shown: El, scrolls: bool| {
            let shown = shown.w_full();
            if !scrolls {
                return shown;
            }
            col()
                .key(self.scroll.clone())
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(shown)
                .scroll_bar_styled(crate::scroll_bar(t))
        };
        let rule = || rune::el().w_full().h(1.0).fill(t.border_subtle);
        let columns = door::hang(col().child(self.columns), Size::Compact.inset());
        let head = side(col()).children(self.over).child(columns);
        let body = match lay {
            MonitorLay::Beside => row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(picture.grow(1.0).min_w(0.0))
                .child(rune::el().w(1.0).h_full().fill(t.border_subtle))
                .child(
                    col()
                        .w(LIST)
                        .h_full()
                        .min_h(0.0)
                        .child(head)
                        .child(rule())
                        .child(list(rows, true)),
                ),
            MonitorLay::Under => col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(picture)
                .child(rule())
                .child(head)
                .child(rule())
                .child(list(rows, true)),
            MonitorLay::Whole => list(
                col().child(picture).child(rule()).child(head).child(rows),
                true,
            ),
        };
        door::gap(col(), Space::S8)
            .key(self.key)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(door::room_before(controls, Space::S8.pt()))
            .child(body)
            .child(col().w_full().child(rule()).child(door::inset(
                self.foot.w_full(),
                Space::S12,
                Space::S6,
            )))
    }
}
