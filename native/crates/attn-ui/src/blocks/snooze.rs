//! The menu that says how long to snooze an agent, or to wait for it.

use rune::Tx;
use rune_kit::MenuItem;

use crate::Tokens;
use crate::system::Menu;

use crate::calendar::{HourCycle, clock, local_day, local_instant, weekday};

/// The hour a day-named snooze ends at.
const WAKE_HOUR: i64 = 9;
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const SATURDAY: i64 = 6;
const MONDAY: i64 = 1;

/// How long, as the menu offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Choice {
    Minutes30,
    Hour1,
    Hours2,
    Hours4,
    Hours8,
    Tomorrow,
    Saturday,
    Monday,
}

pub const CHOICES: [Choice; 8] = [
    Choice::Minutes30,
    Choice::Hour1,
    Choice::Hours2,
    Choice::Hours4,
    Choice::Hours8,
    Choice::Tomorrow,
    Choice::Saturday,
    Choice::Monday,
];

impl Choice {
    pub fn id(self) -> &'static str {
        match self {
            Choice::Minutes30 => "30m",
            Choice::Hour1 => "1h",
            Choice::Hours2 => "2h",
            Choice::Hours4 => "4h",
            Choice::Hours8 => "8h",
            Choice::Tomorrow => "tomorrow",
            Choice::Saturday => "saturday",
            Choice::Monday => "monday",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Choice::Minutes30 => "For 30 minutes",
            Choice::Hour1 => "For an hour",
            Choice::Hours2 => "For 2 hours",
            Choice::Hours4 => "For 4 hours",
            Choice::Hours8 => "For 8 hours",
            Choice::Tomorrow => "Until tomorrow",
            Choice::Saturday => "Until Saturday",
            Choice::Monday => "Until Monday",
        }
    }

    /// When it ends, chosen at `now_ms`.
    pub fn until(self, now_ms: i64) -> i64 {
        let plus = |hours: i64| now_ms + hours * HOUR_MS;
        match self {
            Choice::Minutes30 => now_ms + 30 * MINUTE_MS,
            Choice::Hour1 => plus(1),
            Choice::Hours2 => plus(2),
            Choice::Hours4 => plus(4),
            Choice::Hours8 => plus(8),
            Choice::Tomorrow => wake_hour_on(local_day(now_ms) + 1),
            Choice::Saturday => next_weekday(now_ms, SATURDAY),
            Choice::Monday => next_weekday(now_ms, MONDAY),
        }
    }

    /// When it ends, as the menu says it: `9:30`, or `Wed 9:00` for a day.
    pub fn detail(self, now_ms: i64, cycle: HourCycle) -> String {
        let at = self.until(now_ms);
        let clock = clock(at, cycle);
        match self {
            Choice::Tomorrow | Choice::Saturday | Choice::Monday => {
                format!("{} {clock}", WEEKDAYS[weekday(local_day(at)) as usize])
            }
            _ => clock,
        }
    }
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

fn wake_hour_on(day: i64) -> i64 {
    local_instant(day, WAKE_HOUR * 3600)
}

fn next_weekday(now_ms: i64, target: i64) -> i64 {
    let today = local_day(now_ms);
    let ahead = (target - weekday(today)).rem_euclid(7);
    let at = wake_hour_on(today + ahead);
    if at > now_ms {
        at
    } else {
        wake_hour_on(today + ahead + 7)
    }
}

/// The menu's narrowest, in points.
const MIN_W: f32 = 216.0;

/// What the menu is about.
pub struct SnoozeMenu<'a> {
    pub key: &'a str,
    /// Whose turn is snoozed, or waited for.
    pub name: &'a str,
    /// It says how long to wait, and not how long to snooze.
    pub wait: bool,
    /// When it opened, which its times count from.
    pub opened_ms: i64,
    pub cycle: HourCycle,
}

/// What the menu does.
pub struct SnoozeDoes<P, W, C> {
    pub pick: P,
    /// Its "Wait until…", which the menu for waiting leaves out.
    pub wait: W,
    pub close: C,
}

/// The key of the item the keyboard starts on in the menu keyed `key`.
pub fn first_item(key: &str, wait: bool) -> String {
    item_key(key, wait, CHOICES[0])
}

fn item_key(key: &str, wait: bool, choice: Choice) -> String {
    format!("{key}.{}.{}", mode(wait), choice.id())
}

fn mode(wait: bool) -> &'static str {
    match wait {
        true => "wait",
        false => "snooze",
    }
}

impl SnoozeMenu<'_> {
    /// The menu, open, which its caller places.
    pub fn build<S: 'static>(
        self,
        does: SnoozeDoes<
            impl Fn(&mut S, Choice, &mut Tx) + Clone + 'static,
            impl Fn(&mut S, &mut Tx) + 'static,
            impl Fn(&mut S, &mut Tx) + 'static,
        >,
        t: &Tokens,
    ) -> Menu {
        let mode = mode(self.wait);
        let title = match self.wait {
            true => format!("Wait {} until", self.name),
            false => format!("Snooze {}", self.name),
        };
        let mut menu = Menu::of_row(format!("{}.{mode}", self.key), t)
            .min_width(MIN_W)
            .label(title.clone())
            .open(true)
            .on_close_tx(does.close)
            .group_label(title.to_uppercase());
        for choice in CHOICES {
            let pick = does.pick.clone();
            menu = menu.item(
                MenuItem::new(choice.label())
                    .key(item_key(self.key, self.wait, choice))
                    .badge(choice.detail(self.opened_ms, self.cycle))
                    .on_select_tx(move |s: &mut S, tx: &mut Tx| pick(s, choice, tx)),
            );
        }
        if !self.wait {
            menu = menu.separator().item(
                MenuItem::new("Wait until…")
                    .key(format!("{}.wait", self.key))
                    .on_select_tx(does.wait),
            );
        }
        menu.note(format!("↑ ↓ choose · ↵ {mode} · esc cancel"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_ends_after_it_was_pressed_and_a_day_choice_ends_at_the_wake_hour_of_its_day() {
        let start = 1_767_225_600_000;
        for step in 0..(2 * 366 * 24 * 60 / 37) {
            let now = start + step * 37 * MINUTE_MS;
            for choice in CHOICES {
                let at = choice.until(now);
                assert!(at > now, "{choice:?} at {now}");
                let local = rune::time::LocalTime::at(at);
                let day = local_day(at);
                let days_ahead = day - local_day(now);
                match choice {
                    Choice::Tomorrow => assert_eq!(days_ahead, 1, "{choice:?} at {now}"),
                    Choice::Saturday => assert_eq!(weekday(day), SATURDAY),
                    Choice::Monday => assert_eq!(weekday(day), MONDAY),
                    _ => continue,
                }
                assert_eq!((local.hour, local.minute), (9, 0), "{choice:?} at {now}");
                assert!((1..=7).contains(&days_ahead) || (days_ahead == 0 && at > now));
            }
        }
    }
}
