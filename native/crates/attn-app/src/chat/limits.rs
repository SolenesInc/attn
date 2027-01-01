use attn_client::Chat;
use attn_ui::Tokens;
use attn_ui::blocks::{
    Block, CHAT_MEASURE, LimitBlock, LimitColumn, Popover, chat_limit_blocks,
    chat_limits as columns, limit_line_moves_at,
};
use rune::{Align, El, Side, Tx};
use serde_json::Value;

use crate::State;
use crate::desktop::header_pop::{self, Host, Pop, What};

const RUNS_LOW: i64 = 70;
const NEARLY_USED: i64 = 90;

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;

/// The share of a period that passes before its pace shows. A harness gives the used share as a whole percent, up to
/// half a point off. Carried on to the reset, half a point after a tenth of the period is 5 points of the limit, and
/// more the earlier it is.
const PACE_AFTER: i64 = 10;

/// The room between the card's sides and its limits, as a popover leaves it.
const INSIDE_CARD: f32 = 24.0;

struct Limit {
    name: String,
    percent: i64,
    resets_at: i64,
    period: i64,
}

enum Pace {
    Lasts,
    RunsOut(i64),
}

/// The limits that the chat's plan has, without those past their reset.
fn of(chat: &Chat, now_ms: i64) -> Vec<Limit> {
    let listed = chat.state().and_then(|state| state.get("limits"));
    let listed = listed.and_then(Value::as_array).into_iter().flatten();
    let read = |limit: &Value| {
        let number = |field: &str| limit.get(field).and_then(Value::as_i64);
        Some(Limit {
            name: limit.get("name")?.as_str()?.to_owned(),
            percent: number("percent")?,
            resets_at: number("resets_at")? * 1000,
            period: number("minutes")? * MINUTE_MS,
        })
    };
    listed
        .filter_map(read)
        .filter(|limit| limit.resets_at > now_ms && limit.period > 0)
        .collect()
}

impl Limit {
    fn called(&self) -> String {
        let mut letters = self.name.chars();
        let first = letters.next().into_iter().flat_map(char::to_uppercase);
        format!("{}{} limit", first.collect::<String>(), letters.as_str())
    }

    fn until_reset(&self, now_ms: i64) -> String {
        time_left(self.resets_at - now_ms)
    }

    fn said(&self, now_ms: i64) -> String {
        format!(
            "{} {}% used, resets in {}",
            self.called(),
            self.percent,
            self.until_reset(now_ms)
        )
    }

    fn time(&self, now_ms: i64) -> f64 {
        (self.resets_at - now_ms) as f64 / self.period as f64
    }

    fn column(&self, now_ms: i64, t: &Tokens) -> LimitColumn {
        LimitColumn {
            left: (100 - self.percent) as f32 / 100.0,
            time: self.time(now_ms),
            ink: match self.percent {
                NEARLY_USED.. => t.error,
                RUNS_LOW.. => t.warning,
                _ => t.text_secondary,
            },
        }
    }

    fn pace(&self, now_ms: i64) -> Option<Pace> {
        let now = now_ms + (self.resets_at - now_ms) % MINUTE_MS;
        let left = self.resets_at - now;
        let passed = self.period - left;
        if !(1..100).contains(&self.percent) || passed * PACE_AFTER < self.period {
            return None;
        }
        let lasts = (100 - self.percent) * passed / self.percent;
        Some(match lasts >= left {
            true => Pace::Lasts,
            false => Pace::RunsOut(now + lasts),
        })
    }

    fn block(&self, now_ms: i64, t: &Tokens) -> LimitBlock {
        LimitBlock {
            name: self.called(),
            column: self.column(now_ms, t),
            left: format!("{}% left", (100 - self.percent).max(0)),
            until_reset: format!("{} to the reset", self.until_reset(now_ms)),
            resets: format!("Resets {}", day_or_clock(self.resets_at, now_ms)),
            pace: self.pace(now_ms).map(|pace| match pace {
                Pace::Lasts => "Lasts until the reset at this pace".to_owned(),
                Pace::RunsOut(at) => {
                    format!("Runs out {} at this pace", day_or_clock(at, now_ms))
                }
            }),
        }
    }
}

fn day_or_clock(ms: i64, now_ms: i64) -> String {
    let days = attn_ui::calendar::local_day(ms) - attn_ui::calendar::local_day(now_ms);
    match days {
        0..=6 => crate::calendar::clock_or_weekday(ms, now_ms),
        _ => attn_ui::calendar::clock_or_date(ms, now_ms, crate::calendar::hour_cycle()),
    }
}

fn step(left: i64) -> i64 {
    if left >= DAY_MS { HOUR_MS } else { MINUTE_MS }
}

fn time_left(ms: i64) -> String {
    match ms {
        DAY_MS.. => format!("{}d {}h", ms / DAY_MS, ms % DAY_MS / HOUR_MS),
        HOUR_MS.. => format!("{}h {}m", ms / HOUR_MS, ms % HOUR_MS / MINUTE_MS),
        _ => format!("{}m", (ms / MINUTE_MS).max(1)),
    }
}

fn said(limits: &[Limit], now_ms: i64) -> String {
    let each: Vec<String> = limits.iter().map(|limit| limit.said(now_ms)).collect();
    each.join(". ")
}

pub(super) fn line(
    (pane, session): (&str, &str),
    chat: &Chat,
    (now_ms, open): (i64, bool),
    t: &Tokens,
) -> Option<El> {
    let limits = of(chat, now_ms);
    if limits.is_empty() {
        return None;
    }
    let pressed = (pane.to_owned(), session.to_owned());
    let line = columns(
        header_pop::anchor(pane, What::Limits),
        said(&limits, now_ms),
        limits.iter().map(|limit| limit.column(now_ms, t)),
        open,
        t,
    )
    .on_press(move |state: &mut State, tx: &mut Tx| {
        header_pop::press(state, &pressed.0, &pressed.1, What::Limits, tx)
    });
    Some(header_pop::hovers(line, pane, session, What::Limits))
}

pub(crate) fn shown(state: &State, session: &str) -> bool {
    let chat = state.facts.chats.get(session);
    chat.is_some_and(|chat| !of(chat, state.window.now_ms).is_empty())
}

pub(super) fn is_open(state: &State, session: &str) -> bool {
    let card = state.window.desk.header_pop.open.as_ref();
    card.is_some_and(|pop| pop.what == What::Limits && pop.session == session)
}

pub(crate) fn card(state: &State, pop: &Pop, t: &Tokens) -> Option<El> {
    let Host::Tile(pane) = &pop.host else {
        return None;
    };
    let now_ms = state.window.now_ms;
    let limits = of(state.facts.chats.get(&pop.session)?, now_ms);
    if limits.is_empty() {
        return None;
    }
    let composer = super::talk::composer_card_key(pane);
    let room = super::talk::width_of(&composer).unwrap_or(CHAT_MEASURE) - INSIDE_CARD;
    let blocks = limits.iter().map(|limit| limit.block(now_ms, t)).collect();
    let (blocks, wide) = chat_limit_blocks(blocks, room, t);
    let key = pop.surface();
    let card = Popover::new(key.clone(), said(&limits, now_ms))
        .sectioned()
        .push(Block::custom(format!("{key}.limits"), blocks))
        .build(t)
        .w(wide + INSIDE_CARD)
        .on_hover_change(|state: &mut State, inside, tx: &mut Tx| {
            header_pop::hover_popover(state, inside, tx)
        });
    let card = match pop.pinned {
        true => card
            .modal_tx(true, |state: &mut State, _: &mut Tx| {
                header_pop::close(state)
            })
            .modal_primary_repost(true)
            .modal_wheel_through(true),
        false => card,
    };
    Some(card.anchored_fit(composer, Side::Top, Align::End, 8.0))
}

/// When the limits that the chats show next read another way: where a line moves, and by their words for a screen reader
/// and on the card, whose pace reads by the minute.
pub(super) fn change_at(state: &State, now_ms: i64) -> Option<i64> {
    let read_aloud = state.notebook.read_aloud.get();
    let next = |(limit, open): (Limit, bool)| {
        let left = limit.resets_at - now_ms;
        let moves_at = limit_line_moves_at(limit.time(now_ms)) * limit.period as f64;
        let words_at = match (open, read_aloud) {
            (true, _) => left - left % MINUTE_MS,
            (false, true) => left - left % step(left),
            (false, false) => 0,
        };
        limit.resets_at - words_at.max(moves_at as i64) + 1
    };
    (state.window.desk.chats.tiles.keys())
        .filter(|session| super::bot_of(&state.facts, session).is_none())
        .filter_map(|session| Some((state.facts.chats.get(session)?, is_open(state, session))))
        .flat_map(|(chat, open)| of(chat, now_ms).into_iter().map(move |limit| (limit, open)))
        .map(next)
        .min()
}
