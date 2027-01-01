//! The parts of attn's lists that a module screen draws with attn-ui: rows, heads, notes, gaps,
//! columns, pills and fold lines.

use std::collections::BTreeMap;
use std::rc::Rc;

use attn_ui::blocks::{AgentState, Inline, Refusal, error_box};
use attn_ui::system::{
    self, DotSize, GroupHead, IconButton, IconSize, ListRow, PillFace, PillLook, PillWears, Size,
    TreeLead, TreeLines, Type,
};
use attn_ui::{Glyph, Tokens};
use rune::{Color, El, ScrollSpec, Tx, el};
use rune_kit::ScrollBar;
use rune_luau::{Data, HostNode, NodeArgs, Press};

use crate::agents::{Lead, mark_of, settled};
use crate::doors::SharedDoors;
use crate::nodes::{attn_part, glyph_named, type_named};
use crate::screen::Screen;

type Fields = BTreeMap<String, Data>;

pub(crate) fn nodes<S: 'static>(doors: &SharedDoors, screen: &Rc<Screen>) -> Vec<HostNode> {
    vec![
        list_row::<S>(screen.clone(), doors.clone()),
        head::<S>(doors.clone()),
        note(doors.clone()),
        gap(),
        tree_lines(doors.clone()),
        column(doors.clone()),
        pill::<S>(doors.clone()),
        fold_row::<S>(doors.clone()),
        pill_strip(doors.clone()),
        refusal(doors.clone()),
        error_part(doors.clone()),
    ]
}

/// The table in `prop`, by its fields' names.
pub(crate) fn fields(args: &NodeArgs, prop: &str) -> Result<Option<Fields>, String> {
    match args.data(prop) {
        None | Some(Data::Nil) => Ok(None),
        Some(Data::Map(fields)) => Ok(Some(fields)),
        Some(_) => Err(format!("{prop} is a table of named fields")),
    }
}

/// Where a row stands in a tree, as its `tree = { depth, through, more, below, joined, level }`
/// says.
pub(crate) struct Stands {
    pub(crate) depth: u8,
    pub(crate) lines: TreeLines,
    level: u32,
}

impl Stands {
    pub(crate) fn of(args: &NodeArgs) -> Result<Option<Stands>, String> {
        fields(args, "tree")?
            .map(|tree| Stands::read(|name| tree.get(name).cloned()))
            .transpose()
    }

    fn read(field: impl Fn(&str) -> Option<Data>) -> Result<Stands, String> {
        let whole = |name: &str| match field(name) {
            None | Some(Data::Nil) => Ok(None),
            Some(Data::Integer(n)) if n >= 0 => Ok(Some(n as u32)),
            Some(Data::Number(n)) if n >= 0.0 && n.fract() == 0.0 => Ok(Some(n as u32)),
            Some(_) => Err(format!("a tree's {name} is a whole number")),
        };
        let depth = whole("depth")?.ok_or("a tree needs the row's depth, from 0")?;
        let through = match field("through") {
            None | Some(Data::Nil) => Vec::new(),
            Some(Data::List(levels)) => (levels.iter()).map(|on| *on == Data::Bool(true)).collect(),
            Some(Data::Map(none)) if none.is_empty() => Vec::new(),
            Some(_) => return Err("a tree's through is a list of booleans".into()),
        };
        Ok(Stands {
            depth: u8::try_from(depth).unwrap_or(u8::MAX),
            lines: TreeLines {
                through,
                more: field("more") == Some(Data::Bool(true)),
                below: field("below") == Some(Data::Bool(true)),
                joined: field("joined") == Some(Data::Bool(true)),
                lead: TreeLead::Dot,
            },
            level: whole("level")?.unwrap_or(depth + 1),
        })
    }

    /// `row` with its level, which a screen reader says.
    pub(crate) fn levelled(at: Option<u32>, row: El) -> El {
        match at {
            Some(level) => row.level(level),
            None => row,
        }
    }

    pub(crate) fn level(&self) -> u32 {
        self.level
    }
}

/// The tables in `prop`, in order.
pub(crate) fn items(args: &NodeArgs, prop: &str) -> Result<Vec<Fields>, String> {
    let wants = || format!("{prop} is a list of tables");
    match args.data(prop) {
        None | Some(Data::Nil) => Ok(Vec::new()),
        Some(Data::Map(empty)) if empty.is_empty() => Ok(Vec::new()),
        Some(Data::List(items)) => (items.into_iter())
            .map(|item| match item {
                Data::Map(fields) => Ok(fields),
                _ => Err(wants()),
            })
            .collect(),
        Some(_) => Err(wants()),
    }
}

pub(crate) fn is(fields: &Fields, name: &str) -> bool {
    fields.get(name) == Some(&Data::Bool(true))
}

/// The text in `value`, with a number written as Luau writes it.
pub(crate) fn said(value: Option<&Data>) -> Option<String> {
    match value? {
        Data::String(text) => Some(text.clone()),
        Data::Integer(n) => Some(n.to_string()),
        Data::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn tokens(args: &NodeArgs, doors: &SharedDoors) -> Tokens {
    doors.borrow().tokens(args.dark())
}

/// The key of the part the script keyed `key`, which attn needs to key the parts inside it.
pub(crate) fn key_of(args: &NodeArgs) -> Result<String, String> {
    (args.string("key").map(str::to_owned))
        .ok_or_else(|| "needs key = a name for it, its own on the screen".into())
}

/// The surface `on` says a part lies on.
pub(crate) fn surface(args: &NodeArgs, t: &Tokens) -> Result<Color, String> {
    match args.string("on") {
        None | Some("panel") => Ok(t.bg_panel),
        Some("well") => Ok(ListRow::well_surface(t)),
        Some(other) => Err(format!("on is panel or well, not {other}")),
    }
}

/// The wash `tint` lays over a row.
pub(crate) fn tint(args: &NodeArgs, t: &Tokens) -> Result<Option<Color>, String> {
    match args.string("tint") {
        None => Ok(None),
        Some("error") => Ok(Some(t.error)),
        Some("accent") => Ok(Some(t.accent)),
        Some(other) => Err(format!("tint is error or accent, not {other}")),
    }
}

fn palette(args: &NodeArgs, name: &str) -> Result<Color, String> {
    args.palette(name)
        .ok_or_else(|| format!("no colour \"{name}\" in the palette"))
}

/// Runs `press` with the key the script gave a control and the key of the control as drawn, which
/// a menu or a popover opens beside.
fn pressed<S: 'static>(
    press: Press,
    key: String,
    anchor: String,
) -> impl Fn(&mut S, &mut Tx) + 'static {
    move |s, tx| {
        press.run(
            s,
            tx,
            vec![
                ("key", Data::from(key.as_str())),
                ("anchor", Data::from(anchor.as_str())),
            ],
        );
    }
}

/// `el` with the script's `onPress`, or dimmed and taking no press while `disabled`.
pub(crate) fn pressable<S: 'static>(el: El, args: &NodeArgs) -> El {
    match (args.press_later("onPress"), args.flag("disabled")) {
        (_, true) => system::dim(el),
        (Some(p), false) => el.on_press(move |s: &mut S, tx: &mut Tx| p.run(s, tx, vec![])),
        (None, false) => el,
    }
}

fn lead(args: &NodeArgs, screen: &Screen, ground: Color, t: &Tokens) -> Result<Option<El>, String> {
    let Some(lead) = fields(args, "lead")? else {
        return Ok(None);
    };
    if let Some(icon) = lead.get("icon").and_then(Data::as_str) {
        let icon = glyph_named(icon)?;
        return Ok(Some(ListRow::place_icon(icon, args.flag("current"), t)));
    }
    if let Some(mark @ Data::Map(_)) = lead.get("mark") {
        let mark = mark_of(Some(mark))?;
        return Ok(Some(ListRow::place_icon(mark, args.flag("current"), t)));
    }
    if let Some(name) = lead.get("dot").and_then(Data::as_str) {
        let ink = match AgentState::named(name) {
            Some(state) => state.ink(t),
            None => palette(args, name)?,
        };
        let size = match lead.get("size").and_then(Data::as_str) {
            None => DotSize::Regular,
            Some("small") => DotSize::Small,
            Some(other) => return Err(format!("a dot's size is small, not {other}")),
        };
        return Ok(Some(system::state_dot(ink, is(&lead, "offline"), size, t)));
    }
    if let Some(Data::Bool(open)) = lead.get("caret") {
        return Ok(Some(ListRow::caret(*open, t)));
    }
    if let Some(Data::Map(logo)) = lead.get("logo") {
        let logo = Lead::of(|name| logo.get(name).cloned())?;
        return Ok(Some(logo.drawn(None, screen).build(ground, t)));
    }
    Err("lead is { icon }, { mark }, { dot }, { caret } or { logo }".into())
}

fn controls<S: 'static>(
    args: &NodeArgs,
    key: &str,
    doors: &SharedDoors,
) -> Result<Vec<IconButton>, String> {
    let controls = items(args, "controls")?;
    let press = args.press_later("onControl");
    if controls.is_empty() {
        return Ok(Vec::new());
    }
    let press = press.ok_or("controls need onControl, which hears the key of the one pressed")?;
    (controls.iter())
        .map(|control| {
            let field = |name| control.get(name).and_then(Data::as_str);
            let (Some(named), Some(icon), Some(label)) =
                (field("key"), field("icon"), field("label"))
            else {
                return Err("each of controls is { key, icon, label }".into());
            };
            let anchor = format!("{key}.{named}");
            let drawn = doors.borrow().part(&anchor);
            Ok(
                system::icon_button(drawn, label, glyph_named(icon)?, IconSize::Small)
                    .on_press(pressed::<S>(press.clone(), named.to_owned(), anchor)),
            )
        })
        .collect()
}

/// A script's `ui.listRow({ key, title, lead, ... }, asides)`: a row of attn's lists, with its
/// children at its end. In a `ui.list` the list holds the keyboard and its `onOpen` is the row's
/// press.
fn list_row<S: 'static>(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    attn_part("listRow", &[], move |args| {
        let key = key_of(args)?;
        let title = (said(args.data("title").as_ref())).ok_or("needs its title")?;
        let t = tokens(args, &doors);
        let label = args.string("label").unwrap_or(&title).to_owned();
        let mut line = ListRow::new(doors.borrow().part(&key), label)
            .on(surface(args, &t)?)
            .current(args.flag("current"))
            .in_view(args.flag("inView"))
            .cursor(args.flag("atCursor"))
            .dimmed(args.flag("dimmed"))
            .disabled(args.flag("disabled"))
            .tint(tint(args, &t)?)
            .keys(args.string("keys").map(str::to_owned), &t)
            .hover_controls(controls::<S>(args, &key, &doors)?);
        if let Some(lead) = lead(args, &screen, line.ground(&t), &t)? {
            line = line.lead(lead);
        }
        line = match args.flag("quiet") {
            true => line.quiet_title(title),
            false => line.title(title),
        };
        line = line.strong(args.flag("strong"));
        if args.flag("thin") {
            line = line.thin(&t);
        }
        if let Some(subtitle) = args.string("subtitle") {
            line = line.subtitle(subtitle.to_owned(), &t);
        }
        let stands = Stands::of(args)?;
        let level = stands.as_ref().map(Stands::level);
        if let Some(stands) = stands {
            let small = fields(args, "lead")?
                .is_none_or(|lead| lead.contains_key("dot") || lead.contains_key("caret"));
            let lines = match small {
                true => stands.lines,
                false => stands.lines.full_lead(),
            };
            line = line.depth(stands.depth).tree_lines(lines);
        }
        if let Some(detail) = args.string("detail") {
            line = line.detail(detail.to_owned());
        }
        if let Some(help) = args.string("help") {
            line = line.help(help);
        }
        if let Some(description) = args.string("description") {
            line = line.description(description);
        }
        if let Some(value) = said(args.data("value").as_ref()) {
            line = line.value(value);
        }
        if let Some(Data::Bool(open)) = fields(args, "lead")?.as_ref().and_then(|l| l.get("caret"))
        {
            line = line.expanded(*open);
        }
        let expanded = match args.data("expanded") {
            Some(Data::Bool(open)) => Some(open),
            _ => None,
        };
        if let Some(open) = expanded {
            line = line.expanded(open);
        }
        line = match (args.press_later("onPress"), screen.row_opens()) {
            (None, Some(true)) if expanded.is_some() => line,
            (Some(p), _) => line.on_press(move |s: &mut S, tx: &mut Tx| p.run(s, tx, vec![])),
            (None, Some(true)) => line.role("listitem"),
            (None, _) => line.still(),
        };
        if screen.row_opens().is_some() {
            line = line.unfocusable();
        }
        for aside in std::mem::take(&mut args.children) {
            line = line.aside(aside);
        }
        let ring = args.flag("ring");
        let drawn = Stands::levelled(level, line.build(&t));
        let drawn = match ring {
            true => ListRow::ringed(drawn, &t),
            false => drawn,
        };
        let key = doors.borrow().part(&key);
        settled(drawn, args, &screen, &key, &t)
    })
    .props(|n| {
        matches!(
            n,
            "key"
                | "title"
                | "label"
                | "quiet"
                | "strong"
                | "thin"
                | "expanded"
                | "subtitle"
                | "tree"
                | "detail"
                | "keys"
                | "current"
                | "inView"
                | "atCursor"
                | "dimmed"
                | "disabled"
                | "help"
                | "description"
                | "value"
                | "lead"
                | "tint"
                | "ring"
                | "settling"
                | "on"
                | "controls"
                | "onControl"
                | "onPress"
        )
    })
}

/// The name of a head, as the script gives it: words, or spans that each set their own type and
/// colour, with what they say together.
fn name_of(args: &NodeArgs, t: &Tokens) -> Result<(Option<El>, String), String> {
    if let Some(name) = said(args.data("name").as_ref()) {
        return Ok((None, name));
    }
    let spans = items(args, "name")?;
    if spans.is_empty() {
        return Err("needs its name, a string or a list of { text, type, color }".into());
    }
    let mut words = Vec::with_capacity(spans.len());
    let mut together = Vec::with_capacity(spans.len());
    for span in &spans {
        let field = |name| span.get(name).and_then(Data::as_str);
        let text = said(span.get("text")).ok_or("each span of name needs its text")?;
        let ink = match field("color") {
            Some(color) => palette(args, color)?,
            None => t.text_primary,
        };
        let kind = type_named(field("type").unwrap_or("body"))?;
        words.push(system::words(text.clone(), kind, ink));
        together.push(text);
    }
    Ok((Some(Inline::joined().children(words)), together.join(" ")))
}

/// `head` with the `action` the script gives at its end, as the part keyed `key`.
pub(crate) fn with_action<S: 'static>(
    head: GroupHead,
    args: &NodeArgs,
    key: &str,
    doors: &SharedDoors,
) -> Result<GroupHead, String> {
    let Some(action) = fields(args, "action")? else {
        return Ok(head);
    };
    let field = |name| action.get(name).and_then(Data::as_str);
    let (Some(named), Some(words)) = (field("key"), field("words")) else {
        return Err("action is { key, words, label, keys }".into());
    };
    let press = (args.press_later("onAction")).ok_or("action needs onAction")?;
    let anchor = format!("{key}.{named}");
    let drawn = doors.borrow().part(&anchor);
    Ok(head
        .action::<S>(
            drawn,
            words.to_owned(),
            field("label").unwrap_or(words),
            pressed::<S>(press, named.to_owned(), anchor),
        )
        .action_keys(field("keys").map(str::to_owned)))
}

/// `head` with the `control` the script gives at its end, which always shows, as the part keyed
/// `key`.
fn with_control<S: 'static>(
    head: GroupHead,
    args: &NodeArgs,
    key: &str,
    doors: &SharedDoors,
    t: &Tokens,
) -> Result<GroupHead, String> {
    let Some(control) = fields(args, "control")? else {
        return Ok(head);
    };
    let field = |name| control.get(name).and_then(Data::as_str);
    let mark: Glyph = match (field("icon"), field("glyph")) {
        (Some(icon), None) => glyph_named(icon)?.into(),
        (None, Some(glyph)) => Glyph::Text(glyph.to_owned()),
        _ => return Err("control takes either icon or glyph, not both or neither".into()),
    };
    let (Some(named), Some(label)) = (field("key"), field("label")) else {
        return Err("control is { key, icon or glyph, label, tone, selected }".into());
    };
    let press = (args.press_later("onControl")).ok_or("control needs onControl")?;
    let anchor = format!("{key}.{named}");
    let drawn = doors.borrow().part(&anchor);
    let mut button = system::icon_button(drawn, label, mark, IconSize::Small)
        .size(Size::Small)
        .selected(is(&control, "selected"))
        .on_press(pressed::<S>(press, named.to_owned(), anchor));
    if let Some(tone) = field("tone") {
        button = button.ink(palette(args, tone)?);
    }
    Ok(head.trailing(button.build(t).into()))
}

/// A script's `ui.head({ key, name, open, action, control, onPress }, asides)`: the heading of a
/// group in one of attn's lists, with its children after its name. Without `onPress` it only names
/// the group.
fn head<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("head", &[], move |args| {
        let key = key_of(args)?;
        let t = tokens(args, &doors);
        let (spans, name) = name_of(args, &t)?;
        let label = args.string("label").unwrap_or(&name).to_owned();
        let mut line = GroupHead::new(doors.borrow().part(&key), label)
            .on(surface(args, &t)?)
            .current(args.flag("current"))
            .disabled(args.flag("disabled"))
            .keys(args.string("keys").map(str::to_owned));
        line = match (spans, args.flag("section")) {
            (Some(spans), _) => line.name_el(spans),
            (None, true) => line.section(name),
            (None, false) => line.name(name),
        };
        if let Some(Data::Bool(open)) = args.data("open") {
            line = line.open(open);
        }
        line = with_action::<S>(line, args, &key, &doors)?;
        line = with_control::<S>(line, args, &key, &doors, &t)?;
        let press = args.press_later("onPress");
        if press.is_none() || args.flag("heading") {
            line = line.heading();
        }
        for aside in std::mem::take(&mut args.children) {
            line = line.aside(aside);
        }
        let mut drawn = line.build(&t);
        if let Some(description) = args.string("description") {
            drawn = drawn.description(description);
        }
        if let Some(p) = press.filter(|_| !args.flag("heading")) {
            drawn = drawn.on_press(move |s: &mut S, tx: &mut Tx| p.run(s, tx, vec![]));
        }
        Ok(drawn)
    })
    .props(|n| {
        matches!(
            n,
            "key"
                | "name"
                | "label"
                | "section"
                | "heading"
                | "current"
                | "open"
                | "keys"
                | "disabled"
                | "on"
                | "description"
                | "action"
                | "onAction"
                | "control"
                | "onControl"
                | "onPress"
        )
    })
}

/// A script's `ui.note("Nobody else.", { key = "empty" })`: a line of a list that is not a row,
/// on the line its heads start their words on.
fn note(doors: SharedDoors) -> HostNode {
    attn_part("note", &[], move |args| {
        let words = args.content().ok_or("needs its text")?.to_owned();
        let key = doors.borrow().part(&key_of(args)?);
        let t = tokens(args, &doors);
        Ok(ListRow::note(
            key,
            words,
            Type::Small,
            t.text_muted,
            None,
            &t,
        ))
    })
    .props(|n| n == "key")
}

/// A script's `ui.gap("section")`: the room attn leaves between two sections of a list, or
/// between two groups in one with `"group"`.
fn gap() -> HostNode {
    attn_part("gap", &[], |args| {
        let room = match args.content() {
            Some("section") => ListRow::section_gap(),
            Some("group") => ListRow::group_gap(),
            _ => return Err("is ui.gap(\"section\") or ui.gap(\"group\")".into()),
        };
        Ok(el().w_full().h(room).a11y_hidden())
    })
    .props(|_| false)
}

/// A script's `ui.treeLines({ depth, through, more, below, joined, h, full, thin })`: the indent of
/// a row in a tree that the script draws itself, with the lines that `tree` of a `ui.listRow`
/// draws.
fn tree_lines(doors: SharedDoors) -> HostNode {
    attn_part("treeLines", &[], move |args| {
        let stands = Stands::read(|name| args.data(name))?;
        let height = match args.data("h") {
            Some(Data::Integer(h)) => h as f32,
            Some(Data::Number(h)) => h as f32,
            _ => return Err("needs h, how tall its row is".into()),
        };
        let lines = TreeLines {
            lead: match (args.flag("full"), args.flag("thin")) {
                (_, true) => TreeLead::Circle,
                (true, false) => TreeLead::Full,
                (false, false) => TreeLead::Dot,
            },
            ..stands.lines
        };
        Ok(lines.indent(stands.depth, height, &tokens(args, &doors)))
    })
    .props(|n| {
        matches!(
            n,
            "depth" | "through" | "more" | "below" | "joined" | "level" | "h" | "full" | "thin"
        )
    })
}

/// A script's `ui.column({ key, scroll }, { ... })`: rows, heads and notes one under another, as
/// far from the edges as attn's own lists stand. With `scroll` it takes the room left and scrolls
/// with attn's bar.
fn column(doors: SharedDoors) -> HostNode {
    attn_part("column", &[], move |args| {
        let key = doors.borrow().part(&key_of(args)?);
        let column = ListRow::column()
            .key(key)
            .children(std::mem::take(&mut args.children));
        Ok(match args.flag("scroll") {
            false => column,
            true => column
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .scroll_bar_styled(attn_ui::scroll_bar(&tokens(args, &doors))),
        })
    })
    .props(|n| matches!(n, "key" | "scroll"))
}

/// A script's `ui.pill({ key, label, look = "quiet", icon = "code", onPress })`: one of attn's
/// pills, in a `look` or washed in the palette colour `tone`. It shows its dot, its icon and its
/// text, in that order.
fn pill<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("pill", &[], move |args| {
        let key = doors.borrow().part(&key_of(args)?);
        let label = (args.string("label"))
            .ok_or("needs its label, which says what it is")?
            .to_owned();
        let wears = match (args.string("look"), args.string("tone")) {
            (Some(look), None) => PillWears::Look(match look {
                "current" => PillLook::Current,
                "quiet" => PillLook::Quiet,
                "elevated" => PillLook::Elevated,
                "armed" => PillLook::Armed,
                other => {
                    return Err(format!(
                        "look is current, quiet, elevated or armed, not {other}"
                    ));
                }
            }),
            (None, Some(tone)) => PillWears::Tone(palette(args, tone)?),
            _ => return Err("takes a look or a tone, one of them".into()),
        };
        let face = PillFace {
            dot: args.flag("dot"),
            icon: match args.string("icon") {
                Some(icon) => Some(glyph_named(icon)?.into()),
                None => None,
            },
            text: said(args.data("text").as_ref()),
        };
        let drawn = system::face_pill(key, label, wears, face, &tokens(args, &doors));
        Ok(pressable::<S>(drawn, args))
    })
    .props(|n| {
        matches!(
            n,
            "key" | "label" | "look" | "tone" | "icon" | "text" | "dot" | "onPress"
        )
    })
}

/// A script's `ui.foldRow({ key, label, open, onPress })`: the quiet line that opens and closes
/// the rest of a list under it.
fn fold_row<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("foldRow", &[], move |args| {
        let key = doors.borrow().part(&key_of(args)?);
        let label = (args.string("label"))
            .ok_or("needs its label, such as \"3 finished runs\"")?
            .to_owned();
        let line = ListRow::fold(key, label, args.flag("open"), &tokens(args, &doors));
        Ok(pressable::<S>(line, args))
    })
    .props(|n| matches!(n, "key" | "label" | "open" | "onPress"))
}

/// A script's `ui.pillStrip({ key, label }, pills)`: pills side by side, wrapping onto more lines, as
/// attn's sidebar sets its crew.
fn pill_strip(doors: SharedDoors) -> HostNode {
    attn_part("pillStrip", &[], move |args| {
        let key = doors.borrow().part(&key_of(args)?);
        let label = args.string("label").ok_or("needs its label")?.to_owned();
        Ok(ListRow::pill_strip(key)
            .role("list")
            .label(label)
            .children(std::mem::take(&mut args.children)))
    })
    .props(|n| matches!(n, "key" | "label"))
}

/// A script's `ui.refusal("That name is taken.", { key = "why" })`: why attn refused what a control
/// holds, for the line under it.
fn refusal(doors: SharedDoors) -> HostNode {
    attn_part("refusal", &[], move |args| {
        let reason = args.content().ok_or("needs its text")?.to_owned();
        let key = doors.borrow().part(&key_of(args)?);
        Ok(Refusal::new(key, reason).build(&tokens(args, &doors)))
    })
    .props(|n| n == "key")
}

/// A script's `ui.errorBox("open /tmp/key: permission denied", { key = "why" })`: an error as it
/// came, in the box attn's launch card shows one in.
fn error_part(doors: SharedDoors) -> HostNode {
    attn_part("errorBox", &[], move |args| {
        let error = args.content().ok_or("needs its text")?.to_owned();
        let key = doors.borrow().part(&key_of(args)?);
        Ok(error_box(key, error, &tokens(args, &doors)))
    })
    .props(|n| n == "key")
}
