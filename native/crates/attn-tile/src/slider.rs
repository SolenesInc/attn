use std::cell::RefCell;
use std::rc::{Rc, Weak};

use attn_ui::system::{SliderLine, SliderLook, slider};
use rune::{Drag, Phase, Tx};
use rune_luau::{Data, HostNode, Press};

use crate::doors::SharedDoors;
use crate::nodes::{Dragged, attn_part};

const STEP: f32 = 0.05;

/// What a `ui.slider` keeps between two drawings of its screen: the script's value, where the line
/// stands, and whether the person drags it, so a render meanwhile leaves the line under the pointer.
#[derive(Default)]
pub(crate) struct Slid {
    value: f32,
    line: SliderLine,
    dragged: bool,
}

impl Slid {
    fn draw(&mut self, value: f32) {
        self.value = value;
        if !self.dragged {
            self.line.stand(value, SliderLook::Thumb);
        }
    }

    fn stand(&mut self, share: f32) -> f32 {
        self.line.stand(share, SliderLook::Thumb);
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
        let share = self.stand(SliderLine::share_at(drag));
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

fn choose<S: 'static>(press: Option<&Press>, state: &mut S, value: Option<f32>, tx: &mut Tx) {
    match (press, value) {
        (Some(press), Some(value)) => {
            press.run(state, tx, vec![("value", Data::Number(value.into()))])
        }
        _ => tx.live_only(),
    }
}

/// A script's `ui.slider({ key, label, value, onChange })`: a line with a thumb that the person
/// drags, or moves with the keys. The line follows the drag by itself, and `onChange` runs once, as
/// the person lets go.
pub(crate) fn node<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("slider", &[], move |args| {
        let key = args.string("key").ok_or("ui.slider needs a key")?;
        let key = doors.borrow().part(key);
        let label = (args.string("label"))
            .ok_or("ui.slider needs label = what it sets, such as \"Volume\"")?
            .to_owned();
        let value = (args.number("value").filter(|value| value.is_finite()))
            .ok_or("ui.slider needs value = a number from 0 to 1")?;
        let is_disabled = args.flag("disabled");
        let slid = doors.borrow_mut().sliders.at(&key);
        slid.borrow_mut().draw(value as f32);
        let t = doors.borrow().tokens(args.dark());
        let drawn = slider(key, label, &slid.borrow().line, is_disabled, &t);
        let laid_out = slid.clone();
        let drawn = drawn.on_layout_tx(move |_: &mut S, [_, _, width, _], tx: &mut Tx| {
            laid_out.borrow_mut().line.lay_out(width);
            tx.live_only();
        });
        if is_disabled {
            return Ok(drawn);
        }
        let press = args.press_later("onChange");
        let (dragged, on_drag) = (slid.clone(), press.clone());
        let (stepped, on_step) = (slid.clone(), press.clone());
        Ok(drawn
            .data(Dragged)
            .on_drag(move |s: &mut S, drag: &mut Drag, tx: &mut Tx| {
                let chosen = dragged.borrow_mut().follow(drag);
                choose(on_drag.as_ref(), s, chosen, tx);
            })
            .on_step(move |s: &mut S, steps: i32, tx: &mut Tx| {
                let chosen = stepped.borrow_mut().step(steps);
                choose(on_step.as_ref(), s, Some(chosen), tx);
            })
            .on_step_limit(move |s: &mut S, to_end: bool, tx: &mut Tx| {
                let chosen = slid.borrow_mut().stand(if to_end { 1.0 } else { 0.0 });
                choose(press.as_ref(), s, Some(chosen), tx);
            }))
    })
    .props(|n| matches!(n, "label" | "value" | "disabled" | "onChange"))
}
