//! The parts of attn's sidebar that a module screen draws with attn-ui: the pills of its crew, the
//! mark and the row of a bot, and the strip of chips that stands for its desktops.

use std::rc::Rc;

use attn_ui::blocks::{
    ActivePill, AgentFace, AgentState, BotRow, ChiefSetup, DesktopChip, DesktopMark, MentionMark,
    MonogramSize, MoreDesktops, RestingDoes, RestingPill, SetupPill, chip_strip,
};
use attn_ui::system::GroupHead;
use attn_ui::{Glyph, Tokens};
use rune::{El, Tx};
use rune_luau::{Data, HostNode, NodeArgs, Press};

use crate::agents::{Lead, anchored, count};
use crate::bar::nothing;
use crate::doors::SharedDoors;
use crate::give_way::{self, Frees};
use crate::nodes::attn_part;
use crate::parts::{key_of, pressable, said, tokens, with_action};
use crate::screen::Screen;

pub(crate) fn nodes<S: 'static>(doors: &SharedDoors, screen: &Rc<Screen>) -> Vec<HostNode> {
    vec![
        crew_pill::<S>(screen.clone(), doors.clone()),
        monogram(doors.clone()),
        bot_row(screen.clone(), doors.clone()),
        desktop_chip::<S>(doors.clone()),
        strip::<S>(doors.clone()),
    ]
}

fn runs<S: 'static>(press: Press) -> impl Fn(&mut S, &mut Tx) + 'static {
    move |s, tx| press.run(s, tx, vec![])
}

/// A crew member's pill as the script asks for it: the script's own key, the key it is drawn
/// under, and the member's name.
struct Pill {
    own: String,
    key: String,
    name: String,
    t: Tokens,
}

impl Pill {
    fn setup<S: 'static>(&self, args: &NodeArgs, screen: &Screen) -> Result<El, String> {
        let setup = (args.string("phase").and_then(ChiefSetup::named)).ok_or(
            "a pill that is setting up needs phase = unconfigured, configuring or starting",
        )?;
        let press = args.press_later("onPress");
        let pill = SetupPill {
            key: &self.key,
            name: &self.name,
            setup,
            busy: args.flag("busy"),
            logo: screen.logo(args.string("harness").unwrap_or_default()),
        };
        Ok(pill.build(
            move |s: &mut S, tx: &mut Tx| {
                if let Some(press) = &press {
                    press.run(s, tx, vec![]);
                }
            },
            &self.t,
        ))
    }

    fn active<S: 'static>(&self, args: &NodeArgs, screen: &Screen) -> Result<El, String> {
        let mut lead = Lead::of(|name| args.data(name))?;
        lead.label = args.string("says").map(str::to_owned);
        let icon = args.string("member").and_then(|id| screen.member_icon(id));
        let mut mark = lead.drawn(Some(&self.key), screen);
        if let Some(icon) = &icon
            && (matches!(mark.face, AgentFace::Logo(_)) || !mark.offline)
        {
            mark.face = AgentFace::Own(icon);
        }
        let mut pill = ActivePill::new(&self.key, &self.name, mark)
            .current(args.flag("current"))
            .closing(args.flag("closing"))
            .asks(count(args, "asks")?);
        if let Some(help) = args.string("help") {
            pill = pill.help(help);
        }
        if let Some(press) = args.press_later("onAsk") {
            pill = pill.on_ask(anchored::<S>(press, format!("{}.ask", self.own)));
        }
        if let Some(press) = args.press_later("onActions") {
            pill = pill.on_actions(anchored::<S>(press, format!("{}.actions", self.own)));
        }
        let pill = pill.build(&self.t);
        Ok(match args.press_later("onPress") {
            Some(press) => pill.on_press(runs::<S>(press)),
            None => pill,
        })
    }

    fn resting<S: 'static>(&self, args: &NodeArgs, screen: &Rc<Screen>) -> Result<El, String> {
        let start = (args.press_later("onStart")).ok_or("a resting pill needs onStart")?;
        let icon = args.string("member").and_then(|id| screen.member_icon(id));
        let chief = args.flag("chief");
        let (pressed, let_go) = (Rc::downgrade(screen), Rc::downgrade(screen));
        let (press_key, let_go_key) = (self.key.clone(), self.key.clone());
        let pill = RestingPill {
            key: &self.key,
            name: &self.name,
            chief,
            arming: screen.arming(&self.key),
            mark: icon.unwrap_or(Glyph::Icon(&attn_ui::icon::CREW_SUN)),
        };
        Ok(pill.build(
            RestingDoes {
                press: Rc::new(move |s: &mut S, tx: &mut Tx| {
                    if (pressed.upgrade()).is_some_and(|at| at.press_to_arm(&press_key, chief, tx))
                    {
                        start.run(s, tx, vec![]);
                    }
                }),
                disarm: Rc::new(move |_: &mut S, _: &mut Tx| {
                    (let_go.upgrade()).is_some_and(|at| at.disarm_key(&let_go_key))
                }),
                actions: (args.press_later("onActions")).map(|press| {
                    let open = anchored::<S>(press, format!("{}.actions", self.own));
                    Rc::new(open) as Rc<dyn Fn(&mut S, &mut Tx)>
                }),
            },
            &self.t,
        ))
    }
}

/// A script's `ui.crewPill({ key, kind, name, ... })`: a crew member as attn's sidebar shows it.
/// Its `kind` is `"setup"` for a Chief who never ran, `"active"` with a session and `"resting"`
/// without one. attn asks for the second press that starts a resting member, and `onStart` runs
/// only on that one, or on the first for the Chief.
fn crew_pill<S: 'static>(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    attn_part("crewPill", &[], move |args| {
        let own = key_of(args)?;
        let pill = Pill {
            key: doors.borrow().part(&own),
            own,
            name: args.string("name").ok_or("needs its name")?.to_owned(),
            t: tokens(args, &doors),
        };
        match args.string("kind") {
            Some("setup") => pill.setup::<S>(args, &screen),
            Some("active") => pill.active::<S>(args, &screen),
            Some("resting") => pill.resting::<S>(args, &screen),
            other => Err(format!(
                "kind is setup, active or resting, not {}",
                other.unwrap_or("nil")
            )),
        }
    })
    .props(|n| {
        matches!(
            n,
            "key"
                | "kind"
                | "member"
                | "id"
                | "name"
                | "says"
                | "chief"
                | "phase"
                | "busy"
                | "harness"
                | "state"
                | "offline"
                | "asks"
                | "closing"
                | "current"
                | "help"
                | "onPress"
                | "onActions"
                | "onAsk"
                | "onStart"
        )
    })
}

/// A script's `ui.monogram({ name, size })`: the first letter of a bot's name on the colour attn
/// gives that name.
fn monogram(doors: SharedDoors) -> HostNode {
    attn_part("monogram", &["size"], move |args| {
        let name = args.string("name").ok_or("needs its name")?;
        let size = MonogramSize::named(args.string("size").unwrap_or("regular"))
            .ok_or("size is small, regular or large")?;
        let mark = attn_ui::blocks::monogram(name, size, &tokens(args, &doors));
        Ok(match args.string("key") {
            Some(key) => mark.key(doors.borrow().part(key)),
            None => mark,
        })
    })
    .props(|n| matches!(n, "name" | "size"))
}

/// A script's `ui.botRow({ key, name, subtitle, mentions, state, asks, unread, inView, atCursor })`: a bot as
/// attn's sidebar shows it, a row of a `ui.list` whose `onOpen` opens the bot.
fn bot_row(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    attn_part("botRow", &[], move |args| {
        let row = BotRow {
            key: doors.borrow().part(&key_of(args)?),
            name: args.string("name").ok_or("needs its name")?,
            subtitle: args.string("subtitle").filter(|said| !said.is_empty()),
            mentions: mentions(args, &screen)?,
            state: args
                .string("state")
                .map_or(AgentState::Idle, AgentState::parse),
            asks: crate::agents::count(args, "asks")?,
            unread: args.flag("unread"),
            in_view: args.flag("inView"),
            at_cursor: args.flag("atCursor"),
            in_list: true,
        };
        if screen.row_opens() != Some(true) {
            return Err("goes in the row of a ui.list with onOpen".into());
        }
        Ok(row.build(&tokens(args, &doors)))
    })
    .props(|n| {
        matches!(
            n,
            "key"
                | "name"
                | "subtitle"
                | "mentions"
                | "state"
                | "asks"
                | "unread"
                | "inView"
                | "atCursor"
        )
    })
}

fn mentions(args: &NodeArgs, screen: &Screen) -> Result<Vec<(i64, MentionMark)>, String> {
    const SHAPE: &str = "mentions is a bot's last_line_mentions: a list of { at, kind, id }";
    let named = match args.data("mentions") {
        None | Some(Data::Nil) => return Ok(Vec::new()),
        Some(Data::List(named)) => named,
        Some(Data::Map(none)) if none.is_empty() => return Ok(Vec::new()),
        Some(_) => return Err(SHAPE.into()),
    };
    let mut marks = Vec::new();
    for mention in named {
        let Data::Map(mention) = mention else {
            return Err(SHAPE.into());
        };
        let word = |field: &str| mention.get(field).and_then(Data::as_str);
        let (Some(Data::Integer(at)), Some(kind), Some(id)) =
            (mention.get("at"), word("kind"), word("id"))
        else {
            return Err(SHAPE.into());
        };
        marks.extend(screen.mention(kind, id).map(|mark| (*at, mark)));
    }
    Ok(marks)
}

/// A script's `ui.desktopChip({ key, id, name, slot, ... })`: a desktop as its number, where a
/// tile the person drags lands on the desktop `id` names. With `more` it is the chip that counts
/// the desktops with no chip of their own. With `bar` it is the title bar's chip.
fn desktop_chip<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("desktopChip", &[], move |args| {
        let key = doors.borrow().part(&key_of(args)?);
        let t = tokens(args, &doors);
        let bar_key = args.flag("bar").then(|| key.clone());
        let chip = match args.data("more") {
            None | Some(Data::Nil) => {
                let name = args.string("name").ok_or("needs its name")?;
                let slot = args
                    .number("slot")
                    .ok_or("needs its slot, the number it shows")?;
                if let Some(id) = args.string("id") {
                    (doors.borrow_mut().drops).insert(key.clone(), id.to_owned());
                }
                DesktopChip {
                    key,
                    name,
                    slot: slot as i64,
                    current: args.flag("current"),
                    home: args.flag("home"),
                    empty: args.flag("empty"),
                    waiting: count(args, "waiting")?,
                    asks: count(args, "asks")? > 0,
                    keys: args.string("keys"),
                    drop: drop_mark(args)?,
                    bar: args.flag("bar"),
                }
                .build(&t)
            }
            Some(_) => MoreDesktops {
                key,
                count: count(args, "more")?,
                current: args.flag("current"),
                waiting: count(args, "waiting")?,
                crowded: args.flag("crowded"),
                bar: args.flag("bar"),
            }
            .build(&t),
        };
        let shown = bar_key
            .is_none_or(|key| (doors.borrow_mut()).before(give_way::DESKTOPS, Frees::Part(key)));
        match shown {
            true => Ok(pressable::<S>(chip, args)),
            false => Ok(nothing()),
        }
    })
    .props(|n| {
        matches!(
            n,
            "key"
                | "id"
                | "name"
                | "slot"
                | "current"
                | "home"
                | "empty"
                | "waiting"
                | "asks"
                | "keys"
                | "more"
                | "crowded"
                | "drop"
                | "bar"
                | "onPress"
        )
    })
}

fn drop_mark(args: &NodeArgs) -> Result<Option<DesktopMark>, String> {
    match args.string("drop") {
        None => Ok(None),
        Some("source") => Ok(Some(DesktopMark::Source)),
        Some("accepts") => Ok(Some(DesktopMark::Accepts)),
        Some("target") => Ok(Some(DesktopMark::Target)),
        Some(other) => Err(format!("drop is source, accepts or target, not {other}")),
    }
}

/// A script's `ui.chipStrip({ key, name, action, onAction }, chips)`: the last line of a list, its
/// chips over `name` and the `action` beside it.
fn strip<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("chipStrip", &[], move |args| {
        let own = key_of(args)?;
        let key = doors.borrow().part(&own);
        let name = said(args.data("name").as_ref()).ok_or("needs its name")?;
        let label = args.string("label").unwrap_or(&name).to_owned();
        let head = GroupHead::new(format!("{key}.name"), name.clone()).name(name);
        let head = with_action::<S>(head, args, &own, &doors)?;
        let chips = std::mem::take(&mut args.children);
        let chips_key = format!("{key}.chips");
        let t = tokens(args, &doors);
        Ok(chip_strip(key, chips_key, label, chips, head, &t))
    })
    .props(|n| matches!(n, "key" | "name" | "label" | "action" | "onAction"))
}
