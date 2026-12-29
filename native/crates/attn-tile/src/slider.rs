use std::cell::RefCell;
use std::rc::{Rc, Weak};

use attn_ui::system::{SliderLine, SliderLook, slider};
use rune::{Drag, Phase, Tx};
use rune_luau::{Data, HostNode, NodeArgs, Press};

use crate::doors::SharedDoors;
use crate::nodes::{Dragged, attn_part};
use crate::video::VideoAct;

const STEP: f32 = 0.05;

/// What a `ui.slider` keeps between two drawings of its screen: the script's value, where the line
/// stands, and whether the person drags it, so a render meanwhile leaves the line under the pointer.
#[derive(Default)]
pub(crate) struct Slid {
    value: f32,
    line: SliderLine,
    look: SliderLook,
    dragged: bool,
}

impl Slid {
    fn draw(&mut self, value: f32) {
        self.value = value;
        self.stand_at(Some(value));
    }

    pub(crate) fn width(&self) -> f32 {
        self.line.width()
    }

    /// Stands where a video is, at none while it has no place yet.
    pub(crate) fn stand_at(&mut self, share: Option<f32>) {
        if self.dragged {
            return;
        }
        match share {
            Some(share) => self.line.stand(share, self.look),
            None => self.line.stand(0.0, SliderLook::Empty),
        }
    }

    fn stand(&mut self, share: f32) -> f32 {
        self.line.stand(share, self.look);
        self.line.share()
    }

    /// Moves the line with `drag`, and says what the person chose once they let go. A drag that ends
    /// any other way puts the line back.
    fn follow(&mut self, drag: &Drag) -> Option<f32> {
        self.dragged = drag.phase != Phase::Up;
        if drag.cancelled() {
            self.stand(self.value);
            return None;
        }
        let share = self.stand(self.line.share_at(drag));
        (!self.dragged).then_some(share)
    }

    fn step(&mut self, steps: i32) -> f32 {
        self.stand(self.line.share() + steps as f32 * STEP)
    }
}

/// The sliders a screen draws, by key, each kept by its element.
#[derive(Default)]
pub(crate) struct Sliders(std::collections::BTreeMap<String, Weak<RefCell<Slid>>>);

impl Sliders {
    fn at(&mut self, key: &str) -> Rc<RefCell<Slid>> {
        if let Some(slid) = self.0.get(key).and_then(Weak::upgrade) {
            return slid;
        }
        self.0.retain(|_, slid| slid.strong_count() > 0);
        let slid = Rc::default();
        self.0.insert(key.to_owned(), Rc::downgrade(&slid));
        slid
    }

    /// Whether the person drags one now.
    pub(crate) fn is_dragged(&self) -> bool {
        (self.0.values().filter_map(Weak::upgrade)).any(|slid| slid.borrow().dragged)
    }
}

fn look_of(args: &NodeArgs) -> Result<SliderLook, String> {
    match args.string("look") {
        None => Ok(SliderLook::Thumb),
        Some("quiet") => Ok(SliderLook::Quiet),
        Some(other) => Err(format!(
            "look must be \"quiet\" or omitted, not \"{other}\""
        )),
    }
}

/// What the person does to a slider.
enum Move<'a> {
    Drag(&'a Drag),
    Steps(i32),
    ToEnd(bool),
}

type Hears<S> = Rc<dyn Fn(&mut S, Move, &mut Tx)>;

/// Tells the script the value that the person chose.
fn tells<S: 'static>(slid: Rc<RefCell<Slid>>, on_change: Option<Press>) -> Hears<S> {
    Rc::new(move |s, moved, tx| {
        let chosen = {
            let mut slid = slid.borrow_mut();
            match moved {
                Move::Drag(drag) => slid.follow(drag),
                Move::Steps(steps) => Some(slid.step(steps)),
                Move::ToEnd(to_end) => Some(slid.stand(if to_end { 1.0 } else { 0.0 })),
            }
        };
        match (&on_change, chosen) {
            (Some(on_change), Some(value)) => {
                on_change.hear(s, tx, vec![("value", Data::Number(value.into()))])
            }
            _ => tx.live_only(),
        }
    })
}

/// Moves the `ui.video` keyed `video`.
fn moves<S: 'static>(slid: Rc<RefCell<Slid>>, doors: SharedDoors, video: String) -> Hears<S> {
    Rc::new(move |_, moved, tx| {
        tx.live_only();
        let videos = &mut doors.borrow_mut().videos;
        let is_ready = videos.is_ready(&video);
        let mut slid = slid.borrow_mut();
        if let Move::Drag(drag) = &moved {
            slid.dragged = is_ready && drag.phase != Phase::Up;
        }
        if !is_ready {
            return;
        }
        let act = match moved {
            Move::Drag(drag) => {
                let share = slid.line.share_at(drag);
                VideoAct::Drag {
                    share: slid.stand(share),
                    lets_go: !slid.dragged,
                }
            }
            Move::Steps(steps) => VideoAct::Leap(steps),
            Move::ToEnd(to_end) => VideoAct::Seek(if to_end { f64::MAX } else { 0.0 }),
        };
        videos.ask(&video, act);
        tx.request_poll();
    })
}

/// A script's `ui.slider({ key, label, value, onChange })`: a line with a thumb that the person
/// drags, or moves with the keys. The line follows the drag by itself, and `onChange` runs once, as
/// the person lets go. With `video` in place of `value` and `onChange`, it is the position in that
/// `ui.video`.
pub(crate) fn node<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("slider", &[], move |args| {
        let key = args.string("key").ok_or("needs a key")?;
        let key = doors.borrow().part(key);
        let label = (args.string("label"))
            .ok_or("needs label = what it sets, such as \"Volume\"")?
            .to_owned();
        let look = look_of(args)?;
        let is_disabled = args.flag("disabled");
        let slid = doors.borrow_mut().sliders.at(&key);
        slid.borrow_mut().look = look;
        let hears: Hears<S> = match args.string("video").map(str::to_owned) {
            Some(video) => {
                if let Some(own) =
                    (["value", "onChange"].iter()).find(|own| args.get(own).is_some())
                {
                    return Err(format!("takes video or {own}, not both"));
                }
                doors.borrow_mut().videos.slides(&video, &slid);
                moves(slid.clone(), doors.clone(), video)
            }
            None => {
                let value = (args.number("value").filter(|value| value.is_finite()))
                    .ok_or("needs value = a number from 0 to 1")?;
                slid.borrow_mut().draw(value as f32);
                tells(slid.clone(), args.press_later("onChange"))
            }
        };
        let t = doors.borrow().tokens(args.dark());
        let drawn = slider(key, label, &slid.borrow().line, is_disabled, &t);
        let drawn = drawn.on_layout_tx(move |_: &mut S, [_, _, width, _], tx: &mut Tx| {
            slid.borrow_mut().line.lay_out(width);
            tx.live_only();
        });
        if is_disabled {
            return Ok(drawn);
        }
        let (drags, steps) = (hears.clone(), hears.clone());
        Ok(drawn
            .data(Dragged)
            .on_drag(move |s: &mut S, drag: &mut Drag, tx: &mut Tx| drags(s, Move::Drag(drag), tx))
            .on_step(move |s: &mut S, by: i32, tx: &mut Tx| steps(s, Move::Steps(by), tx))
            .on_step_limit(move |s: &mut S, to_end: bool, tx: &mut Tx| {
                hears(s, Move::ToEnd(to_end), tx)
            }))
    })
    .props(|n| {
        matches!(
            n,
            "label" | "value" | "video" | "look" | "disabled" | "onChange"
        )
    })
}
