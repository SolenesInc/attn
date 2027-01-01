//! The marks and the row of an agent that a module screen draws with attn-ui, as attn's own
//! sidebar shows one.

use std::rc::Rc;

use attn_ui::blocks::{
    AgentFace, AgentLead, AgentRow, AgentState, SettlingLine, agent_tint, asks_button, asks_marker,
    bot_asks_button, bot_asks_marker, chain_mark, run_mark, settling_line,
};
use attn_ui::system::{self, BusyDots, DotSize, ListRow};
use attn_ui::{Glyph, Tokens};
use rune::{Color, El, Tx, el};
use rune_luau::{Data, HostNode, NodeArgs, Press};

use crate::cards::{CardLook, Opens, PartAt, PartCall, Parts};
use crate::doors::SharedDoors;
use crate::nodes::{attn_part, glyph_named};
use crate::parts::{Stands, fields, is, key_of, pressable, said, surface, tint, tokens};
use crate::screen::Screen;

pub(crate) fn nodes<S: 'static>(
    doors: &SharedDoors,
    screen: &Rc<Screen>,
    cards: Option<Parts<S>>,
) -> Vec<HostNode> {
    vec![
        logo(screen.clone(), doors.clone()),
        dot(doors.clone()),
        busy_dots(doors.clone()),
        ask_mark::<S>(doors.clone()),
        agent_row::<S>(screen.clone(), doors.clone(), cards),
    ]
}

/// What a script says of an agent's mark, which borrows from it.
pub(crate) struct Lead {
    harness: String,
    state: Option<AgentState>,
    id: Option<String>,
    slot: Option<String>,
    offline: bool,
    pub(crate) label: Option<String>,
}

impl Lead {
    pub(crate) fn of(field: impl Fn(&str) -> Option<Data>) -> Result<Lead, String> {
        let text = |name| said(field(name).as_ref());
        Ok(Lead {
            harness: text("harness")
                .ok_or("needs harness = a harness id, such as an agent's harness")?,
            state: text("state").map(|state| AgentState::parse(&state)),
            id: text("id"),
            slot: text("slot"),
            offline: field("offline") == Some(Data::Bool(true)),
            label: text("label"),
        })
    }

    /// The mark in attn-ui, its harness's logo or, where attn gives screens none, its state's dot.
    pub(crate) fn drawn<'a>(&'a self, key: Option<&'a str>, screen: &Screen) -> AgentLead<'a> {
        AgentLead {
            key,
            id: self.id.as_deref(),
            face: match screen.logo(&self.harness) {
                Some(logo) => AgentFace::Logo(logo),
                None => AgentFace::Dot,
            },
            state: self.state,
            offline: self.offline,
            ringed: !screen.is_terminal(&self.harness),
            said: self.label.clone(),
            slot: self.slot.as_deref(),
        }
    }
}

/// The colour under a mark, which its ring and its desktop's number stand on.
pub(crate) fn ground(args: &NodeArgs, t: &Tokens) -> Result<Color, String> {
    match args.string("on") {
        None | Some("panel") => Ok(t.bg_panel),
        Some("well") => Ok(ListRow::well_surface(t)),
        Some("elevated") => Ok(t.bg_elevated),
        Some("selected") => Ok(t.bg_selected),
        Some(other) => Err(format!(
            "on is panel, well, elevated or selected, not {other}"
        )),
    }
}

/// A script's `ui.logo({ harness, state, label, offline, slot, id, on })`: an agent's mark as
/// attn's sidebar draws it, the logo of its harness ringed by its `state`, or the state's dot
/// where harness logos are off.
fn logo(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    attn_part("logo", &[], move |args| {
        let t = tokens(args, &doors);
        let key = args.string("key").map(|key| doors.borrow().part(key));
        let lead = Lead::of(|name| args.data(name))?;
        Ok(lead
            .drawn(key.as_deref(), &screen)
            .build(ground(args, &t)?, &t))
    })
    .props(|n| {
        matches!(
            n,
            "harness" | "state" | "label" | "offline" | "slot" | "id" | "on"
        )
    })
}

/// A script's `ui.dot({ state, offline })`: the dot of an agent's state.
fn dot(doors: SharedDoors) -> HostNode {
    attn_part("dot", &[], move |args| {
        let t = tokens(args, &doors);
        let state = args.string("state").ok_or("needs its state")?;
        let ink = AgentState::parse(state).ink(&t);
        Ok(system::state_dot(
            ink,
            args.flag("offline"),
            DotSize::Regular,
            &t,
        ))
    })
    .props(|n| matches!(n, "state" | "offline"))
}

/// A script's `ui.busyDots({ size, label })`: the sign that a bot or an agent is busy.
fn busy_dots(doors: SharedDoors) -> HostNode {
    attn_part("busyDots", &["size"], move |args| {
        let size = said(args.data("size").as_ref());
        let size = match size.as_deref() {
            None => BusyDots::Small,
            Some(name) => BusyDots::named(name)
                .ok_or_else(|| format!("ui.busyDots has no size {name}: small or large"))?,
        };
        let label = said(args.data("label").as_ref());
        Ok(size.build(label, &tokens(args, &doors)))
    })
    .props(|n| matches!(n, "size" | "label"))
}

/// A script's `ui.askMark({ count, bot, onPress })`: how many asks an agent has open, as a button
/// with `onPress`, and nothing at none. With `bot` it is a bot's.
fn ask_mark<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("askMark", &[], move |args| {
        let t = tokens(args, &doors);
        let count = count(args, "count")?;
        if count == 0 {
            return Ok(el());
        }
        let key = doors.borrow().part(args.string("key").unwrap_or("asks"));
        let presses = args.press_later("onPress").is_some();
        Ok(match (args.flag("bot"), presses) {
            (false, false) => asks_marker(key, count, &t),
            (true, false) => bot_asks_marker(key, count, &t),
            (false, true) => pressable::<S>(asks_button(key, count, &t), args),
            (true, true) => pressable::<S>(bot_asks_button(key, count, &t), args),
        })
    })
    .props(|n| matches!(n, "count" | "bot" | "onPress"))
}

pub(crate) fn count(args: &NodeArgs, prop: &str) -> Result<usize, String> {
    match args.data(prop) {
        None | Some(Data::Nil) => Ok(0),
        Some(Data::Integer(n)) if n >= 0 => Ok(n as usize),
        Some(Data::Number(n)) if n >= 0.0 && n.fract() == 0.0 => Ok(n as usize),
        Some(_) => Err(format!("{prop} is a whole number")),
    }
}

/// How the line under a settling row stands, as `settling = { firesAt, held }` says.
enum Settles {
    Held,
    Counting,
}

/// Reads `settling` of the row drawn as `key`, and has the screen keep its countdown.
fn settles(args: &NodeArgs, screen: &Screen, key: &str) -> Result<Option<Settles>, String> {
    let Some(settling) = fields(args, "settling")? else {
        return Ok(None);
    };
    if is(&settling, "held") {
        return Ok(Some(Settles::Held));
    }
    let fires_at = (settling.get("firesAt").and_then(Data::as_str))
        .ok_or("settling is { firesAt = a time } or { held = true }")?;
    screen.keep_countdown(key, fires_at);
    Ok(Some(Settles::Counting))
}

/// Draws with the settling line of the row `key`, when it has one.
fn with_line<R>(
    settles: Option<Settles>,
    screen: &Screen,
    key: &str,
    draw: impl FnOnce(Option<SettlingLine<'_>>) -> R,
) -> R {
    match settles {
        None => draw(None),
        Some(Settles::Held) => draw(Some(SettlingLine::Held)),
        Some(Settles::Counting) => {
            screen.with_countdown(key, |kept| draw(Some(SettlingLine::Counting(kept))))
        }
    }
}

/// `row`, drawn as `key`, with the settling line its `settling` asks for.
pub(crate) fn settled(
    row: El,
    args: &NodeArgs,
    screen: &Screen,
    key: &str,
    t: &Tokens,
) -> Result<El, String> {
    let settles = settles(args, screen, key)?;
    Ok(with_line(settles, screen, key, |line| {
        row.children(line.map(|line| settling_line(key, line, t)))
    }))
}

/// Runs `press` with the key of the control pressed, which a menu or a popover opens beside.
pub(crate) fn anchored<S: 'static>(
    press: Press,
    anchor: String,
) -> impl Fn(&mut S, &mut Tx) + 'static {
    move |s, tx| press.run(s, tx, vec![("anchor", Data::from(anchor.as_str()))])
}

/// The press of a control that `flag` asks for, which needs its handler `on`.
fn control(args: &NodeArgs, flag: &str, on: &str) -> Result<Option<Press>, String> {
    let press = args.press_later(on);
    match (args.flag(flag), press) {
        (false, _) => Ok(None),
        (true, Some(press)) => Ok(Some(press)),
        (true, None) => Err(format!("{flag} needs {on}")),
    }
}

/// A script's `ui.agentRow({ key, name, harness, state, ... })`: one agent on a line, as attn's
/// sidebar shows it. In a `ui.list` the list holds the keyboard and its `onOpen` is the row's
/// press. Its chain mark runs `onChain`, or without it opens the host's own card of the agent `id`.
fn agent_row<S: 'static>(
    screen: Rc<Screen>,
    doors: SharedDoors,
    cards: Option<Parts<S>>,
) -> HostNode {
    attn_part("agentRow", &[], move |args| {
        let own = key_of(args)?;
        let key = doors.borrow().part(&own);
        let name = args.string("name").ok_or("needs its name")?.to_owned();
        let t = tokens(args, &doors);
        surface(args, &t)?;
        let lead = Lead {
            label: args.string("says").map(str::to_owned),
            ..Lead::of(|name| args.data(name))?
        };
        let at = (lead.id.clone()).map(|agent| PartAt {
            key: key.clone(),
            opens: Opens::AgentCard(agent),
        });
        if let Some(at) = &at {
            screen.drew_part(at.clone());
        }
        let look =
            (lead.id.as_deref()).map_or_else(CardLook::default, |agent| screen.card_look(agent));
        let on_chain = args.press_later("onChain");
        if on_chain.is_none() && args.get("onChainHover").is_some() {
            return Err("onChainHover needs onChain".into());
        }
        let mut opens_card = None;
        let settles = settles(args, &screen, &key)?;
        let run = match fields(args, "run")? {
            None => None,
            Some(run) => {
                let definition = said(run.get("definition")).ok_or("run needs its definition")?;
                let number = match run.get("number") {
                    Some(Data::Integer(n)) => Some(*n),
                    Some(Data::Number(n)) => Some(*n as i64),
                    _ => None,
                };
                let label =
                    said(run.get("label")).unwrap_or_else(|| format!("Automation: {definition}"));
                Some(run_mark(&key, label, &definition, number, &t))
            }
        };
        let chain = match fields(args, "chain")? {
            None => None,
            Some(chain) => {
                let label = said(chain.get("label")).ok_or("chain needs its label")?;
                let anchor = format!("{own}.chain");
                let drawn = doors.borrow().part(&anchor);
                let mark = chain_mark(drawn, label, mark_of(chain.get("mark"))?, &t);
                Some(match on_chain {
                    Some(press) => mark.on_press(anchored::<S>(press, anchor)),
                    None => {
                        let at = at.ok_or(
                            "chain needs onChain, or the agent's id for attn's own card to open",
                        )?;
                        opens_card = cards.clone().map(|cards| (cards, at));
                        match opens_card.clone() {
                            Some((cards, at)) => mark.on_press(move |s: &mut S, tx: &mut Tx| {
                                cards(s, &at, PartCall::Pressed, tx);
                            }),
                            None => mark,
                        }
                    }
                })
            }
        };
        let (settle, snooze, unsnooze) = (
            control(args, "settle", "onSettle")?,
            control(args, "snooze", "onSnooze")?,
            control(args, "unsnooze", "onUnsnooze")?,
        );
        let opens = args.press_later("onPress");
        let listed = screen.row_opens();
        let asks = count(args, "asks")?;
        let trailing = said(args.data("trailing").as_ref());
        let tint = match look.picked {
            true => agent_tint(true, false, &t),
            false => tint(args, &t)?,
        };
        let help = args.string("help").map(str::to_owned);
        let stands = Stands::of(args)?;
        let level = stands.as_ref().map(Stands::level);
        let row = with_line(settles, &screen, &key, |line| {
            let mut row = AgentRow::new(key.as_str(), name, lead.drawn(Some(&key), &screen))
                .in_list(listed.is_some())
                .still(opens.is_none() && listed != Some(true))
                .in_well(args.string("on") == Some("well"))
                .in_view(args.flag("inView"))
                .at_cursor(args.flag("atCursor"))
                .ringed(args.flag("ring") || look.opened)
                .priority(args.flag("priority"))
                .strong(args.flag("strong"))
                .asks(asks)
                .trailing(trailing)
                .subtitle(args.string("subtitle").map(str::to_owned))
                .tree(stands.map(|stands| (stands.depth, stands.lines)))
                .tint(tint)
                .run(run)
                .chain(chain)
                .settling(line);
            if let Some(help) = help {
                row = row.help(help);
            }
            if let Some(press) = args.press_later("onAsk") {
                row = row.on_ask(anchored::<S>(press, format!("{own}.ask")));
            }
            if let Some(press) = settle {
                row = row.on_settle(anchored::<S>(press, format!("{own}.settle")));
            }
            if let Some(press) = snooze {
                row = row.on_snooze(anchored::<S>(press, format!("{own}.snooze")));
            }
            if let Some(press) = unsnooze {
                row = row.on_unsnooze(anchored::<S>(press, format!("{own}.unsnooze")));
            }
            if let Some(press) = args.press_later("onActions") {
                row = row.on_actions(anchored::<S>(press, format!("{own}.actions")));
            }
            row.build(&t)
        });
        let row = Stands::levelled(level, row);
        let row = match opens {
            Some(p) => row.on_press(move |s: &mut S, tx: &mut Tx| p.run(s, tx, vec![])),
            None => row,
        };
        let row = match opens_card {
            Some((cards, at)) => {
                let (left, left_at) = (cards.clone(), at.clone());
                row.on_pointer_move_local(move |s: &mut S, _, tx: &mut Tx| {
                    cards(s, &at, PartCall::Over, tx);
                })
                .on_hover_change(move |s: &mut S, entered, tx: &mut Tx| {
                    if !entered {
                        left(s, &left_at, PartCall::Left, tx);
                    }
                })
            }
            None => row,
        };
        Ok(match args.press_later("onChainHover") {
            Some(p) => row.on_hover_change(move |s: &mut S, entered, tx: &mut Tx| {
                p.hear(s, tx, vec![("entered", Data::Bool(entered))]);
            }),
            None => row,
        })
    })
    .props(|n| {
        matches!(
            n,
            "key"
                | "id"
                | "name"
                | "help"
                | "says"
                | "harness"
                | "state"
                | "offline"
                | "slot"
                | "priority"
                | "strong"
                | "asks"
                | "trailing"
                | "subtitle"
                | "tree"
                | "on"
                | "inView"
                | "atCursor"
                | "ring"
                | "tint"
                | "settling"
                | "run"
                | "chain"
                | "settle"
                | "snooze"
                | "unsnooze"
                | "onPress"
                | "onSettle"
                | "onSnooze"
                | "onUnsnooze"
                | "onActions"
                | "onAsk"
                | "onChain"
                | "onChainHover"
        )
    })
}

/// The mark of a role, `{ icon = <one of attn's icons> }` or `{ letter = <a letter> }`.
pub(crate) fn mark_of(mark: Option<&Data>) -> Result<Glyph, String> {
    let wants = "a mark is { icon } or { letter }";
    let Some(Data::Map(mark)) = mark else {
        return Err(wants.into());
    };
    if let Some(icon) = mark.get("icon").and_then(Data::as_str) {
        return Ok(glyph_named(icon)?.into());
    }
    said(mark.get("letter"))
        .map(Glyph::Text)
        .ok_or(wants.into())
}
