//! The parts of attn's title bar that a module screen draws with attn-ui.

use std::rc::Rc;

use attn_ui::blocks::{CriticalNotice, RunsChip, WaitingPill};
use rune::{El, Tx, el};
use rune_luau::{Data, HostNode, NodeArgs, Press};

use crate::agents::count;
use crate::cards::{Opens, PartAt, PartCall, Parts};
use crate::doors::SharedDoors;
use crate::give_way::{self, Frees};
use crate::nodes::attn_part;
use crate::parts::{key_of, tokens};
use crate::screen::Screen;

pub(crate) fn nodes<S: 'static>(
    doors: &SharedDoors,
    screen: &Rc<Screen>,
    parts: Option<Parts<S>>,
) -> Vec<HostNode> {
    vec![
        waiting_pill::<S>(screen.clone(), doors.clone(), parts.clone()),
        runs_chip::<S>(screen.clone(), doors.clone(), parts.clone()),
        critical_notice::<S>(screen.clone(), doors.clone(), parts),
    ]
}

/// A part of the title bar whose press and hover are attn's, but for those the script handles.
struct Opener<S> {
    at: PartAt,
    parts: Option<Parts<S>>,
    press: Option<Press>,
}

impl<S: 'static> Opener<S> {
    fn of(args: &NodeArgs, key: &str, opens: Opens, parts: Option<&Parts<S>>) -> Opener<S> {
        Opener {
            at: PartAt {
                key: key.to_owned(),
                opens,
            },
            parts: parts.cloned(),
            press: args.press_later("onPress"),
        }
    }

    fn pressed(&self) -> impl Fn(&mut S, &mut Tx) + 'static {
        let (at, parts, press) = (self.at.clone(), self.parts.clone(), self.press.clone());
        move |s, tx| {
            let call = match &press {
                Some(press) => {
                    press.run(s, tx, Vec::new());
                    PartCall::PressedForScript
                }
                None => PartCall::Pressed,
            };
            if let Some(parts) = &parts {
                parts(s, &at, call, tx);
            }
        }
    }

    /// The part as drawn, which the screen keeps so that the host can tell when it goes.
    fn drawn(self, part: El, args: &NodeArgs, screen: &Screen) -> El {
        screen.drew_part(self.at.clone());
        match (args.get("onHover").is_some(), self.parts) {
            (true, _) => args.on_hover(part, "onHover"),
            (false, Some(parts)) => {
                let at = self.at;
                part.on_hover_change(move |s: &mut S, inside, tx: &mut Tx| {
                    let call = if inside {
                        PartCall::Over
                    } else {
                        PartCall::Left
                    };
                    parts(s, &at, call, tx);
                })
            }
            (false, None) => part,
        }
    }
}

/// What a part with nothing to say draws, which takes no room in a row or its gaps.
pub(crate) fn nothing() -> El {
    el().absolute(0.0, 0.0)
}

fn names(args: &NodeArgs) -> Result<Vec<String>, String> {
    let wants = || "names is a list of texts".to_owned();
    match args.data("names") {
        None | Some(Data::Nil) => Ok(Vec::new()),
        Some(Data::Map(empty)) if empty.is_empty() => Ok(Vec::new()),
        Some(Data::List(names)) => (names.iter())
            .map(|name| name.as_str().map(str::to_owned).ok_or_else(wants))
            .collect(),
        Some(_) => Err(wants()),
    }
}

/// A script's `ui.waitingPill({ key, waiting, unreachable, names, more, words })`: how many agents
/// wait for the person. Its hover opens attn's list of them, and its press attn's agent search.
fn waiting_pill<S: 'static>(
    screen: Rc<Screen>,
    doors: SharedDoors,
    parts: Option<Parts<S>>,
) -> HostNode {
    attn_part("waitingPill", &[], move |args| {
        let key = doors.borrow().part(&key_of(args)?);
        let t = tokens(args, &doors);
        let names = names(args)?;
        let opener = Opener::of(args, &key, Opens::WaitingList, parts.as_ref());
        let wordy = args.get("words").is_none() || args.flag("words");
        let trail = Frees::Trail {
            of: key.clone(),
            trail: WaitingPill::trail_key(&key),
            caret: WaitingPill::caret_key(&key),
        };
        let trail = doors.borrow_mut().before(give_way::NAMES, trail);
        let words = wordy && (doors.borrow_mut()).before(give_way::PILL_WORD, Frees::Unknown);
        let pill = WaitingPill {
            key,
            waiting: count(args, "waiting")?,
            unreachable: count(args, "unreachable")?,
            names: &names,
            more: count(args, "more")?,
            trail,
            words,
        }
        .build(opener.pressed(), &t);
        Ok(opener.drawn(pill, args, &screen))
    })
    .props(|n| {
        matches!(
            n,
            "key" | "waiting" | "unreachable" | "names" | "more" | "words" | "onPress" | "onHover"
        )
    })
}

/// A script's `ui.runsChip({ key, automations, runs, needing })`: how many automation runs are on
/// desktops. Its hover opens attn's list of them, and its press the oldest that waits.
fn runs_chip<S: 'static>(
    screen: Rc<Screen>,
    doors: SharedDoors,
    parts: Option<Parts<S>>,
) -> HostNode {
    attn_part("runsChip", &[], move |args| {
        let key = doors.borrow().part(&key_of(args)?);
        let t = tokens(args, &doors);
        let opener = Opener::of(args, &key, Opens::RunsList, parts.as_ref());
        let chip = RunsChip {
            key: key.clone(),
            automations: count(args, "automations")?,
            runs: count(args, "runs")?,
            needing: count(args, "needing")?,
            opens_oldest: opener.press.is_none(),
            keys: args.string("keys"),
        }
        .build(opener.pressed(), &t);
        let chip = chip.filter(|_| {
            let frees = Frees::Part(key);
            doors.borrow_mut().before(give_way::RUNS, frees)
        });
        Ok(match chip {
            Some(chip) => opener.drawn(chip, args, &screen),
            None => nothing(),
        })
    })
    .props(|n| {
        matches!(
            n,
            "key" | "automations" | "runs" | "needing" | "keys" | "onPress" | "onHover"
        )
    })
}

/// A script's `ui.criticalNotice({ key, count, title })`: the critical notifications still unread,
/// with the title of the newest. Its press opens attn's notifications.
fn critical_notice<S: 'static>(
    screen: Rc<Screen>,
    doors: SharedDoors,
    parts: Option<Parts<S>>,
) -> HostNode {
    attn_part("criticalNotice", &[], move |args| {
        let key = doors.borrow().part(&key_of(args)?);
        let t = tokens(args, &doors);
        let opener = Opener::of(args, &key, Opens::Notifications, parts.as_ref());
        let notice = CriticalNotice {
            key: key.clone(),
            count: count(args, "count")?,
            title: args.string("title"),
        }
        .in_bar(&t);
        let notice = notice.filter(|_| {
            let frees = Frees::Part(key);
            doors.borrow_mut().before(give_way::CRITICAL, frees)
        });
        Ok(match notice {
            Some(notice) => {
                let notice = notice.on_press(opener.pressed());
                opener.drawn(notice, args, &screen)
            }
            None => nothing(),
        })
    })
    .props(|n| matches!(n, "key" | "count" | "title" | "onPress" | "onHover"))
}
