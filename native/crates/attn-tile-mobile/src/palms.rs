//! Tells the hand that rests on the screen from the fingers and the pen that draw there.

use std::collections::BTreeMap;

use crate::Contact;

/// Wider than a fingertip, in points across. An iPad reports about 20 for a fingertip.
const PALM: f32 = 42.0;
/// How long after a pen lifts a hand that lands is still the hand that writes.
const WRITING: f64 = 0.35;

#[derive(Default)]
pub struct Palms {
    pens: Vec<u64>,
    pen_lifted: Option<f64>,
    fingers: BTreeMap<u64, Finger>,
}

#[derive(Clone, Copy)]
struct Finger {
    is_let_be: bool,
    surface: bool,
    x: f32,
    y: f32,
}

impl Palms {
    /// What the screen hears of `contact`, which landed on a `surface` that hears each finger by
    /// itself: nothing of a palm, and before a pen that lands, that the fingers there left.
    pub fn sort(&mut self, contact: Contact, surface: bool) -> Vec<Contact> {
        let id = contact.id;
        if contact.pen {
            let mut heard = Vec::new();
            match contact.phase {
                0 => {
                    self.pens.push(id);
                    for (id, finger) in &mut self.fingers {
                        if finger.surface && !std::mem::replace(&mut finger.is_let_be, true) {
                            heard.push(Contact {
                                id: *id,
                                phase: 3,
                                pen: false,
                                x: finger.x,
                                y: finger.y,
                                ..contact
                            });
                        }
                    }
                }
                1 => {}
                _ => {
                    self.pens.retain(|pen| *pen != id);
                    self.pen_lifted = Some(contact.time);
                }
            }
            heard.push(contact);
            return heard;
        }
        if contact.phase == 0 {
            let writes = !self.pens.is_empty()
                || self
                    .pen_lifted
                    .is_some_and(|lifted| contact.time - lifted < WRITING);
            let is_palm = self.pen_lifted.is_some() && contact.size > PALM;
            let finger = Finger {
                is_let_be: surface && (writes || is_palm),
                surface,
                x: contact.x,
                y: contact.y,
            };
            self.fingers.insert(id, finger);
        }
        let Some(finger) = self.fingers.get_mut(&id) else {
            return Vec::new();
        };
        let is_let_be = finger.is_let_be;
        (finger.x, finger.y) = (contact.x, contact.y);
        if contact.phase > 1 {
            self.fingers.remove(&id);
        }
        if is_let_be { Vec::new() } else { vec![contact] }
    }
}
