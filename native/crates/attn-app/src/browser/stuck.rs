//! Offers to restart a profile's browser once the tab a tile shows waits on a Chromium that has
//! stopped answering, and not on a slow site.
use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::Notice;
use attn_ui::system::{Button, Look, Size};
use rune::{El, Tx};

use super::host::{self, Awaits, PageId};
use crate::State;

const LONGEST_WITHOUT_PAGE_SECONDS: f64 = 5.0;
/// How long a page loads before attn asks whether Chromium still answers.
const SLOW_LOAD_SECONDS: f64 = 10.0;

pub(super) struct Wait {
    on: Awaits,
    since: f64,
    stage: Stage,
}

#[derive(PartialEq)]
enum Stage {
    Waits,
    Checked,
    Stuck,
}

/// What the tile's shown tab waits for now, if anything.
pub(super) fn waits(state: &State, tile: &TileKey, on: Option<Awaits>, now: f64) -> bool {
    let was_stuck = {
        let mut shared = state.shared.browser.lock();
        let Some(page) = shared.pages.get_mut(tile) else {
            return false;
        };
        if page.wait.as_ref().map(|wait| wait.on) == on {
            return false;
        }
        let next = on.map(|on| Wait {
            on,
            since: now,
            stage: Stage::Waits,
        });
        std::mem::replace(&mut page.wait, next).is_some_and(|wait| wait.stage == Stage::Stuck)
    };
    if was_stuck {
        super::share(state, |_| {});
    }
    was_stuck
}

/// Chromium did not answer while the tile's shown tab waited for `on`.
pub(super) fn unanswered(state: &State, tile: &TileKey, on: Awaits) -> bool {
    let waits = {
        let mut shared = state.shared.browser.lock();
        (shared.pages.get_mut(tile))
            .and_then(|page| page.wait.as_mut())
            .filter(|wait| wait.on == on)
            .map(|wait| wait.stage = Stage::Stuck)
            .is_some()
    };
    if waits {
        super::share(state, |_| {});
    }
    waits
}

/// Looks at each wait once, when it has taken too long.
pub(super) fn follow(state: &State, tx: &mut Tx) -> bool {
    if !super::can_restart(state) {
        return false;
    }
    let now = tx.clock();
    let mut late = Vec::new();
    for (tile, page) in &mut state.shared.browser.lock().pages {
        let Some(wait) = page.wait.as_mut().filter(|wait| wait.stage == Stage::Waits) else {
            continue;
        };
        let due = wait.since
            + match wait.on {
                Awaits::Page(_) => LONGEST_WITHOUT_PAGE_SECONDS,
                Awaits::Load(_) => SLOW_LOAD_SECONDS,
            };
        if now < due {
            tx.wake_at(due);
            continue;
        }
        wait.stage = Stage::Checked;
        late.push((tile.clone(), wait.on));
    }
    let mut changed = false;
    for (tile, on) in late {
        match on {
            Awaits::Page(_) => changed |= unanswered(state, &tile, on),
            Awaits::Load(_) => host::with_host(|h| h.check_answers(&PageId::Tile(tile), on)),
        }
    }
    changed
}

fn stands(state: &State, tile: &TileKey) -> bool {
    super::can_restart(state)
        && (state.shared.browser.lock().pages.get(tile))
            .and_then(|page| page.wait.as_ref())
            .is_some_and(|wait| wait.stage == Stage::Stuck)
}

pub(super) fn follow_offers(state: &mut State, now: f64) {
    let shared = state.shared.browser.lock();
    let stuck = (shared.pages.iter())
        .filter(|(_, page)| (page.wait.as_ref()).is_some_and(|wait| wait.stage == Stage::Stuck))
        .map(|(tile, _)| tile.clone());
    state.browser.stuck.follow(stuck, now);
}

pub(super) fn offer(state: &State, tile: &TileKey, t: &Tokens) -> Option<El> {
    if !stands(state, tile) {
        return None;
    }
    let key = format!("tile.{}.stuck.{}", tile.tile, tile.desktop);
    let pressed = tile.clone();
    let restart = Button::new("Restart browser")
        .look(Look::Primary)
        .size(Size::Compact)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            if stands(state, &pressed) && state.browser.stuck.settled(&pressed, tx.clock()) {
                super::restart(state, tx);
            }
        })
        .build(t);
    let said = "The browser has stopped loading pages. A restart brings this profile's tabs and \
                sign-ins back. What you typed in pages is lost, and downloads stop.";
    let notice = Notice::warn(key.clone(), said)
        .action(El::from(restart).key(format!("{key}.restart")))
        .build(t);
    Some(attn_ui::finder::notices(vec![notice]))
}
