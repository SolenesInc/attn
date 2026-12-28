use std::collections::HashMap;

use attn_ui::Tokens;
use rune::{Beat, Easing, El, Sequence, Tx, el};

use crate::State;
use crate::outpost::LinkNotice;

const FLASH_SECONDS: f64 = 0.55;
const FLASH_ALPHA: f32 = 0.22;
const FLASH_BORDER_PX: f32 = 2.0;
const FADE: &[Beat] = &[
    Beat::new(0.0).opacity(1.0),
    Beat::new(FLASH_SECONDS)
        .opacity(0.0)
        .easing(Easing::EASE_OUT),
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Refusal {
    keys_not_sent: u32,
    flashing_until: Option<f64>,
}

impl Refusal {
    fn settled(&self) -> bool {
        self.keys_not_sent == 0 && self.flashing_until.is_none()
    }
}

#[derive(Default)]
pub(crate) struct Refusals(HashMap<String, Refusal>);

impl Refusals {
    pub(crate) fn sent(&mut self, terminal: &str) {
        if let Some(refusal) = self.0.get_mut(terminal) {
            refusal.keys_not_sent = 0;
            if refusal.settled() {
                self.0.remove(terminal);
            }
        }
    }

    fn expire(&mut self, now: f64) -> bool {
        let mut changed = false;
        for refusal in self.0.values_mut() {
            if refusal.flashing_until.is_some_and(|until| until <= now) {
                refusal.flashing_until = None;
                changed = true;
            }
        }
        self.0.retain(|_, r| !r.settled());
        changed
    }

    pub(crate) fn keys(&self) -> Vec<(String, u32, Option<u64>)> {
        let mut keys: Vec<_> = self
            .0
            .iter()
            .map(|(terminal, r)| {
                (
                    terminal.clone(),
                    r.keys_not_sent,
                    r.flashing_until.map(f64::to_bits),
                )
            })
            .collect();
        keys.sort();
        keys
    }

    pub(crate) fn flash(&self, terminal: &str, t: &Tokens) -> Option<El> {
        let until = self.0.get(terminal)?.flashing_until?;
        Some(
            el().key(format!("tile.refused.{terminal}.flash.{}", until.to_bits()))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .paint_order(2)
                .inert()
                .fill(t.error.alpha(FLASH_ALPHA))
                .border(FLASH_BORDER_PX, t.error)
                .transition(rune::Transition::none())
                .sequence(Sequence::new(FADE)),
        )
    }

    pub(crate) fn strip(
        &self,
        terminal: &str,
        notice: Option<LinkNotice>,
        screen_on: Option<String>,
        t: &Tokens,
    ) -> Option<El> {
        let is_away = notice.as_ref().is_some_and(|notice| notice.is_cut);
        let notice = notice.map(|notice| notice.said);
        let keys = self.0.get(terminal).map_or(0, |r| r.keys_not_sent);
        let count = match keys {
            0 => None,
            1 => Some("1 key may not have been sent".to_owned()),
            n => Some(format!("{n} keys may not have been sent")),
        };
        let screen_on = screen_on.map(|host| format!("The screen is on {host}."));
        let said: Vec<String> = [notice.clone(), screen_on.clone(), count.clone()]
            .into_iter()
            .flatten()
            .collect();
        if said.is_empty() {
            return None;
        }
        let parts: Vec<(String, String)> = [
            notice.map(|n| (format!("tile.{terminal}.reach"), n)),
            screen_on.map(|n| (format!("tile.{terminal}.screen-on"), n)),
            count.map(|n| (format!("tile.refused.{terminal}"), n)),
        ]
        .into_iter()
        .flatten()
        .collect();
        Some(attn_ui::blocks::machine_status(
            format!("tile.{terminal}.status"),
            said.join(" "),
            parts,
            is_away,
            t,
        ))
    }
}

pub(crate) fn flash(state: &mut State, terminal: &str, tx: &mut Tx) {
    refuse(state, terminal, 0, tx);
}

fn refuse(state: &mut State, terminal: &str, keys: u32, tx: &mut Tx) {
    let until = tx.clock() + FLASH_SECONDS;
    let refusal = state
        .window
        .desk
        .refusals
        .0
        .entry(terminal.to_owned())
        .or_default();
    refusal.keys_not_sent += keys;
    refusal.flashing_until = Some(until);
    tx.wake_at(until);
}

pub(crate) fn receive(state: &mut State, reply: &attn_client::Reply, tx: &mut Tx) -> bool {
    if reply.event != "command_error" {
        return false;
    }
    let keys = match reply.body["cmd"].as_str() {
        Some("pty_input") => 1,
        Some("pty_resize") => 0,
        _ => return false,
    };
    let Some(terminal) = reply.body["terminal_id"].as_str() else {
        return false;
    };
    if !state.terminals.shows(terminal) {
        return false;
    }
    refuse(state, terminal, keys, tx);
    true
}

pub(super) fn expire(state: &mut State, now: f64) -> bool {
    state.window.desk.refusals.expire(now)
}
