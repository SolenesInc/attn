use std::rc::Rc;

use attn_ui::Frame;
use attn_ui::blocks::snooze::{self, Choice, SnoozeDoes, SnoozeMenu};
use attn_ui::blocks::{self, Actions, Block, NameCard, PlayerFrame, Stack};
use attn_ui::system::{
    Beside, Button, FieldState, IconSize, ListRow, Look, Menu, TextArea, TextInput, Type,
    keys_hint, switch,
};
use rune::{
    Align, Drag, El, KeyEvent, Phase, PointerEvent, Side, TouchEvent, TouchPhase, Tx,
    canvas_with_live, col, el, row,
};
use rune_kit::{MenuItem, Placement};
use rune_luau::{Data, HostNode, NodeArgs, Press};

use crate::asks::AsksAt;
use crate::controls;
use crate::doors::{Popover, SharedDoors};
use crate::fields::{FieldsOf, Paste};
use crate::form::Input;
use crate::host::Hooks;
use crate::pictures::Shown;
use crate::screen::{Screen, Shows};
use crate::{agents, parts, sidebar};

/// The standard props that set how an element looks. A part that attn-ui draws refuses them, so
/// it looks the same wherever a script draws it.
const LOOKS: &[&str] = &[
    "fill",
    "hover",
    "press",
    "border",
    "borderWidth",
    "radius",
    "outline",
    "outlineWidth",
    "selected",
    "hoverGroup",
    "hoverGroupColor",
    "revealOnHover",
    "shadow",
    "opacity",
    "corners",
    "gradient",
    "angle",
    "radial",
    "cx",
    "cy",
    "pressScale",
    "pressOffset",
    "hoverTransition",
    "raise",
    "pad",
    "px",
    "py",
    "pt",
    "pr",
    "pb",
    "pl",
    "size",
    "weight",
    "color",
    "mono",
    "lineHeight",
    "tracking",
    "tabular",
    "noWrap",
    "textAlign",
    "maxLines",
    "fadeOut",
];

/// `ui.<name>` for a part that attn-ui draws, which sets its own look: a prop of [`LOOKS`] that
/// is not one of the part's `own` is an error. A value made with `ui.live` is motion, not look,
/// and reaches the element.
pub(crate) fn attn_part(
    name: &'static str,
    own: &'static [&'static str],
    build: impl Fn(&mut NodeArgs) -> Result<El, String> + 'static,
) -> HostNode {
    HostNode::new(name, move |args| {
        let set = (LOOKS.iter()).find(|look| args.get(look).is_some() && !own.contains(look));
        match set {
            Some(look) => Err(format!(
                "attn sets how ui.{name} looks: take out `{look}`, or draw your own with ui.row"
            )),
            None => build(args),
        }
    })
}

/// Marks what hears each finger and pen by itself, so a host can keep a resting palm off it.
pub(crate) struct Touched;

/// The bit a host sets in a touch's id when a pen makes it.
pub const PEN: u64 = 1 << 63;

/// Marks what a tile drags, so a host can leave the pointer over it to the tile.
pub(crate) struct Dragged;

fn children(args: &mut NodeArgs) -> El {
    let mut children = std::mem::take(&mut args.children);
    if children.len() == 1 {
        return children.remove(0);
    }
    children.into_iter().fold(col(), El::child)
}

pub(crate) fn key_name(k: &KeyEvent) -> Option<String> {
    use rune::Key;
    Some(
        match &k.key {
            Key::Up => "Up",
            Key::Down => "Down",
            Key::Left => "Left",
            Key::Right => "Right",
            Key::Enter => "Enter",
            Key::Escape => "Escape",
            Key::Home => "Home",
            Key::End => "End",
            Key::PageUp => "PageUp",
            Key::PageDown => "PageDown",
            Key::Backspace => "Backspace",
            Key::Delete => "Delete",
            Key::Text(t) if t == " " => "Space",
            Key::Text(t) if t.chars().count() == 1 => return Some(t.to_lowercase()),
            _ => return None,
        }
        .to_owned(),
    )
}

fn number(v: f32) -> Data {
    Data::Number(f64::from(v))
}

pub(crate) fn nodes<S: 'static>(
    doors: &SharedDoors,
    screen: &Rc<Screen>,
    hooks: Hooks<S>,
) -> Vec<HostNode> {
    let Hooks {
        fields,
        pastes,
        asks,
        editors,
        parts: opened,
    } = hooks;
    let mut nodes = vec![
        keys::<S>(doors.clone()),
        key_hints(doors.clone()),
        spinner(doors.clone()),
        drag::<S>(),
        touch::<S>(),
        canvas::<S>(doors.clone()),
        button::<S>(doors.clone()),
        toggle::<S>(doors.clone()),
        crate::slider::node::<S>(doors.clone()),
        crate::video::node::<S>(screen.clone(), doors.clone()),
        words(doors.clone()),
        icon(doors.clone()),
        image(screen.clone(), doors.clone()),
        well(doors.clone()),
        steady(),
        list::<S>(screen.clone(), doors.clone(), asks),
        popover::<S>(doors.clone()),
        menu::<S>(screen.clone(), doors.clone()),
        snooze_menu::<S>(screen.clone(), doors.clone()),
        drop_on(doors.clone()),
        drag_file::<S>(screen.clone(), doors.clone()),
        crate::asks::node(screen.clone(), doors.clone()),
        crate::places::node(screen.clone(), doors.clone()),
        field::<S>(doors.clone(), fields, pastes.clone()),
        crate::editors::node::<S>(doors.clone(), fields, pastes, editors),
        name_card::<S>(doors.clone(), fields),
    ];
    nodes.extend(parts::nodes::<S>(doors, screen));
    nodes.extend(agents::nodes::<S>(doors, screen, opened.clone()));
    nodes.extend(sidebar::nodes::<S>(doors, screen));
    nodes.extend(crate::bar::nodes::<S>(doors, screen, opened));
    nodes
}

pub(crate) fn type_named(name: &str) -> Result<Type, String> {
    Ok(match name {
        "page-title" => Type::PageTitle,
        "heading" => Type::Heading,
        "name" => Type::Name,
        "body" => Type::Body,
        "small" => Type::Small,
        "label" => Type::Label,
        "tag" => Type::Tag,
        "mono" => Type::Mono,
        "control" => Type::Control,
        "compose" => Type::Compose,
        other => {
            return Err(format!(
                "type is page-title, heading, name, body, small, label, tag, mono, control or compose, not {other}"
            ));
        }
    })
}

/// A script's `ui.words("Waiting", { type = "name", color = "warning", truncate = true })`: text
/// set as attn sets its own, in one of its type roles, on one line that ends in an ellipsis with
/// `truncate`.
fn words(doors: SharedDoors) -> HostNode {
    attn_part("words", &["color"], move |args| {
        let said = (args.content().or(args.string("text")))
            .ok_or("ui.words needs its text, such as ui.words(\"Waiting\", { type = \"name\" })")?
            .to_owned();
        let kind = type_named(args.string("type").unwrap_or("body"))?;
        let ink = args
            .color("color")
            .unwrap_or_else(|| doors.borrow().tokens(args.dark()).text_primary);
        let said = attn_ui::system::words(said, kind, ink);
        Ok(match (args.flag("truncate"), args.flag("wrap")) {
            (true, _) => said.single_line().truncate().shrink(),
            (false, true) => said.wrap(),
            (false, false) => said,
        })
    })
    .props(|n| matches!(n, "text" | "type" | "color" | "truncate" | "wrap"))
}

pub(crate) fn glyph_named(name: &str) -> Result<&'static rune::Icon, String> {
    let role = name.strip_prefix("role-").and_then(attn_ui::icon::role);
    attn_ui::icon::named(name).or(role).ok_or_else(|| {
        format!("no icon \"{name}\": name one of attn's icons, such as \"garden\" or \"bell\"")
    })
}

/// A script's `ui.icon("garden", { size = "small", color = "text-3" })`: one of attn's icons, in
/// its element's colour.
fn icon(doors: SharedDoors) -> HostNode {
    HostNode::new("icon", move |args| {
        let name = args
            .content()
            .or(args.string("name"))
            .ok_or("ui.icon needs the icon's name, such as ui.icon(\"garden\")")?;
        let drawn = glyph_named(name)?;
        let size = match args.string("size") {
            Some("small") => IconSize::Small,
            _ => IconSize::Regular,
        };
        let ink = args
            .color("color")
            .unwrap_or_else(|| doors.borrow().tokens(args.dark()).text_secondary);
        Ok(attn_ui::system::glyph(drawn, size, ink))
    })
    .props(|n| matches!(n, "name" | "size" | "color"))
}

/// A script's `ui.drop({ key, desktop }, { ... })`: its children laid out as `ui.col` lays them,
/// where a tile the person drags out of a desktop and lets go lands on the desktop `desktop`
/// names.
fn drop_on(doors: SharedDoors) -> HostNode {
    HostNode::new("drop", move |args| {
        let key = args.string("key").ok_or("ui.drop needs a key")?.to_owned();
        let desktop = args
            .string("desktop")
            .ok_or("ui.drop needs desktop = the id of the desktop a tile dropped on it moves to")?
            .to_owned();
        let key = doors.borrow().part(&key);
        doors.borrow_mut().drops.insert(key.clone(), desktop);
        let children = std::mem::take(&mut args.children);
        Ok(col().child(col().key(key).children(children)))
    })
    .props(|n| matches!(n, "key" | "desktop"))
}

/// A script's `ui.dragFile({ key, file, onPress }, { ... })`: its children laid out as `ui.col`
/// lays them, which the person drags into another app as `file`, or presses.
fn drag_file<S: 'static>(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    HostNode::new("dragFile", move |args| {
        let key = args.string("key").ok_or("ui.dragFile needs a key")?;
        let key = doors.borrow().part(key);
        let file = crate::files::read_file_prop(
            args.data("file").as_ref(),
            "ui.dragFile needs file: a File from attn (such as attn.subject()) or a full path on the home, such as \"/tmp/demo.mp4\"",
        )?;
        let press = args.press_later("onPress");
        let children = std::mem::take(&mut args.children);
        let mut el = col().key(key).children(children);
        if let Some(p) = press {
            el = el.on_press(move |s: &mut S, tx: &mut Tx| p.run(s, tx, vec![]));
        }
        Ok(crate::files::dragged_out::<S>(
            el,
            &screen,
            file.machine.as_deref(),
            &file.path,
        ))
    })
    .props(|n| matches!(n, "key" | "file" | "onPress"))
}

/// A script's `ui.image({ src = "photos/12-345.jpg", w = 240, h = 180, alt = "Photo from Mika" })`:
/// the picture at `src` in the module's files folder, `w` by `h` points, whole inside that box
/// or, with `fit = "fill"`, covering it. A quiet box of its size while the picture comes, and the
/// box with `alt` in it when attn cannot show it.
fn image(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    HostNode::new("image", move |args| {
        let src = args.string("src").ok_or(
            "ui.image needs src = a picture's path in the module's files folder, such as photos/1.jpg",
        )?;
        let (Some(w), Some(h)) = (args.number("w"), args.number("h")) else {
            return Err("ui.image needs w and h, its size in points, so nothing moves as the picture arrives".into());
        };
        let fit = match args.string("fit") {
            None | Some("fit") => rune::SurfaceFit::Fit,
            Some("fill") => rune::SurfaceFit::Fill,
            Some(other) => return Err(format!("fit is fit or fill, not {other}")),
        };
        let alt = args.string("alt").unwrap_or_default().to_owned();
        let (w, h) = (w as f32, h as f32);
        let t = doors.borrow().tokens(args.dark());
        let mut frame = el().w(w).h(h).min_w(w).min_h(h).role("image");
        if !alt.is_empty() {
            frame = frame.label(alt.clone());
        }
        Ok(match screen.picture(src, w) {
            Shown::Image(image) => frame.pixels_fit(image.pixels(), fit),
            Shown::Coming => frame.fill(t.bg_tile),
            Shown::Missing => frame.fill(t.bg_tile).clip_soft(0.0).center().child(
                attn_ui::system::words(alt, attn_ui::system::Type::Small, t.text_muted),
            ),
        })
    })
    .props(|n| matches!(n, "src" | "fit" | "alt"))
}

/// A script's `ui.well({ key }, { ... })`: its children held in the quiet tonal well attn's
/// sidebar holds the agents that owe a turn in.
fn well(doors: SharedDoors) -> HostNode {
    attn_part("well", &[], move |args| {
        let key = doors.borrow().part(args.string("key").unwrap_or("well"));
        let t = doors.borrow().tokens(args.dark());
        let children = std::mem::take(&mut args.children);
        Ok(ListRow::well(key, true, &t).children(children))
    })
    .props(|n| n == "key")
}

/// A script's `ui.steady({}, { shown, other, ... })`: its first child, in the room of the tallest
/// of them all, so what stands under a part that changes with the pick stays where it is. The
/// others are never seen, pressed or read out.
fn steady() -> HostNode {
    HostNode::new("steady", |args| {
        let mut children = std::mem::take(&mut args.children).into_iter();
        let shown = children
            .next()
            .ok_or("ui.steady needs a child to show, then the others it keeps room for")?;
        Ok(Stack::steady(shown, children))
    })
}

fn side_of(side: Option<&str>) -> Result<Side, String> {
    Ok(match side {
        None | Some("bottom") => Side::Bottom,
        Some("top") => Side::Top,
        Some("left") => Side::Left,
        Some("right") => Side::Right,
        Some(other) => return Err(format!("side is bottom, top, left or right, not {other}")),
    })
}

fn align_of(align: Option<&str>) -> Result<Align, String> {
    Ok(match align {
        None | Some("start") => Align::Start,
        Some("center") => Align::Center,
        Some("end") => Align::End,
        Some(other) => return Err(format!("align is start, center or end, not {other}")),
    })
}

/// A script's `ui.popover({ anchor = "pill", open = shown, onHover = f }, { ... })`: while `open`,
/// its children in attn's panel, in the window's layers beside the element keyed `anchor`, so
/// nothing the screen draws in clips it. `w` sets its width, which a field inside needs, as a field
/// fills the width it is given. `gap` is room between the two inside the popover's
/// hover region, so the pointer crosses it without leaving either. With `onDismiss` it holds the
/// keyboard while open, and Escape or a press outside it runs `onDismiss`. In place it draws nothing.
fn popover<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("popover", &[], move |args| {
        let anchor = args
            .string("anchor")
            .ok_or("ui.popover needs anchor = the key of the element it opens beside")?
            .to_owned();
        let key = doors.borrow().part(
            &args
                .string("key")
                .map_or_else(|| format!("{anchor}.popover"), str::to_owned),
        );
        let anchor = doors.borrow().part(&anchor);
        let side = side_of(args.string("side"))?;
        let align = align_of(args.string("align"))?;
        let gap = args.number("gap").unwrap_or(0.0) as f32;
        let label = args.string("label").map(str::to_owned);
        let returns_focus = args.flag("returnFocus");
        if args.flag("open") && args.get("title").is_some() {
            let (shown, modal) = titled::<S>(args, &key, &doors)?;
            let kit = attn_ui::kit(&doors.borrow().tokens(args.dark()));
            let placement = placed(side, align);
            return Ok(opened(&doors, anchor, modal, None, move |anchor| {
                let shown = rune_kit::popover::anchored(kit, shown, &anchor, placement, gap);
                vec![focus_returned(shown, returns_focus, anchor)]
            }));
        } else if args.get("title").is_none() && args.get("actions").is_some() {
            return Err("a popover with actions needs its title".into());
        } else if args.flag("open") {
            let t = doors.borrow().tokens(args.dark());
            let panel = Frame::panel(&t).draw_clipped(
                col()
                    .key(format!("{key}.panel"))
                    .shrink()
                    .min_h(0.0)
                    .child(children(args)),
            );
            let panel = match args.number("w") {
                Some(w) => panel.w(w as f32),
                None => panel,
            };
            let tall = matches!(side, Side::Bottom | Side::Top);
            let room = if tall { el().h(gap) } else { el().w(gap) };
            let parts = if matches!(side, Side::Bottom | Side::Right) {
                [room, panel]
            } else {
                [panel, room]
            };
            let around = if tall { col() } else { row() };
            let mut shown = around
                .key(key)
                .role("group")
                .shrink()
                .min_h(0.0)
                .children(parts);
            if let Some(label) = label {
                shown = shown.label(label);
            }
            let dismiss = args.press_later("onDismiss");
            let modal = dismiss.is_some();
            if let Some(p) = dismiss {
                shown = shown.modal_tx(true, move |s: &mut S, tx: &mut Tx| {
                    p.hear(s, tx, Vec::new())
                });
            }
            let shown = args.on_hover(shown, "onHover");
            return Ok(opened(&doors, anchor, modal, None, move |anchor| {
                let shown = shown.anchored_fit(anchor.clone(), side, align, 0.0);
                vec![focus_returned(shown, returns_focus, anchor)]
            }));
        }
        Ok(el().absolute(0.0, 0.0))
    })
    .props(|n| {
        matches!(
            n,
            "anchor"
                | "open"
                | "side"
                | "align"
                | "gap"
                | "label"
                | "w"
                | "title"
                | "actions"
                | "returnFocus"
                | "onHover"
                | "onAction"
                | "onDismiss"
        )
    })
}

/// Opens what `beside` hangs from the element keyed as it is given, and gives what stands in its
/// place in the drawing. A `menu` has a name and the time it opened.
fn opened(
    doors: &SharedDoors,
    anchor: String,
    modal: bool,
    menu: Option<(String, i64)>,
    beside: impl FnOnce(String) -> Vec<El> + 'static,
) -> El {
    let popover = Popover::Opened {
        anchor,
        beside: Box::new(beside),
    };
    controls::opened(popover, modal, menu, doors)
}

fn focus_returned(shown: El, returns_focus: bool, anchor: String) -> El {
    if returns_focus {
        shown.focus_return(anchor)
    } else {
        shown
    }
}

fn placed(side: Side, align: Align) -> Placement {
    match (side, align) {
        (Side::Top, Align::Start) => Placement::TopStart,
        (Side::Top, Align::End) => Placement::TopEnd,
        (Side::Top, _) => Placement::Top,
        (Side::Bottom, Align::Start) => Placement::BottomStart,
        (Side::Bottom, Align::End) => Placement::BottomEnd,
        (Side::Bottom, _) => Placement::Bottom,
        (Side::Left, Align::Start) => Placement::LeftStart,
        (Side::Left, Align::End) => Placement::LeftEnd,
        (Side::Left, _) => Placement::Left,
        (Side::Right, Align::Start) => Placement::RightStart,
        (Side::Right, Align::End) => Placement::RightEnd,
        (Side::Right, _) => Placement::Right,
    }
}

/// The popover `key` with a `title`: attn's small form, its children one under another over a line
/// of its `actions`, as wide as attn's own. Says whether it holds the keyboard.
fn titled<S: 'static>(
    args: &mut NodeArgs,
    key: &str,
    doors: &SharedDoors,
) -> Result<(El, bool), String> {
    if ["w", "onHover", "label"]
        .iter()
        .any(|prop| args.get(prop).is_some())
    {
        return Err("a popover with a title takes no w, onHover or label: it has attn's own width and its title names it".into());
    }
    let t = doors.borrow().tokens(args.dark());
    let title = args.string("title").ok_or("title is text")?.to_owned();
    let body = std::mem::take(&mut args.children).into_iter().enumerate();
    let mut popover = blocks::Popover::new(key, title)
        .push_all(body.map(|(at, part)| Block::custom(format!("{key}.part.{at}"), part)));
    let named = parts::items(args, "actions")?;
    if !named.is_empty() {
        let press = args
            .press_later("onAction")
            .ok_or("actions need onAction")?;
        let mut line = Actions::new(format!("{key}.actions")).then_end();
        for action in &named {
            let field = |name| action.get(name).and_then(Data::as_str);
            let (Some(action_key), Some(label)) = (field("key"), field("label")) else {
                return Err("each of actions is { key, label, look, disabled }".into());
            };
            let (press, pressed) = (press.clone(), action_key.to_owned());
            let button = Button::new(label.to_owned())
                .look(look_of(field("look"))?)
                .disabled(parts::is(action, "disabled"))
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    press.run(s, tx, vec![("key", Data::from(pressed.as_str()))]);
                });
            line = line.push(El::from(button.build(&t)).key(format!("{key}.{action_key}")));
        }
        popover = popover.actions(line);
    }
    let mut shown = popover.build(&t);
    let dismiss = args.press_later("onDismiss");
    let modal = dismiss.is_some();
    if let Some(p) = dismiss {
        shown = shown.modal_tx(true, move |s: &mut S, tx: &mut Tx| {
            p.hear(s, tx, Vec::new())
        });
    }
    Ok((shown, modal))
}

fn look_of(look: Option<&str>) -> Result<Look, String> {
    match look {
        None => Ok(Look::Plain),
        Some("primary") => Ok(Look::Primary),
        Some("quiet") => Ok(Look::Quiet),
        Some("danger") => Ok(Look::Danger),
        Some(other) => Err(format!("look is primary, quiet or danger, not {other}")),
    }
}

/// A script's `ui.menu({ key = "menu", anchor = "row.actions", open = shown, items = { ... },
/// onPick = f, onDismiss = g })`: while `open`, attn's row menu beside the element keyed
/// `anchor`, at least `width` points wide (190 by default), holding the keyboard on its first item as attn's own menus do. Each item is `{ key, label, detail, icon }`,
/// or `{ separator = true }` for a line between groups. Return or a press on an item runs
/// `onPick` with the item's `key`; Escape or a press outside runs `onDismiss`. In place it
/// draws nothing.
fn menu<S: 'static>(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    attn_part("menu", &[], move |args| {
        let key = args
            .string("key")
            .ok_or("ui.menu needs key = a name for the menu, its own on the screen")?
            .to_owned();
        let anchor = args
            .string("anchor")
            .ok_or("ui.menu needs anchor = the key of the element it opens beside")?
            .to_owned();
        if !args.flag("open") {
            return Ok(el().absolute(0.0, 0.0));
        }
        let t = doors.borrow().tokens(args.dark());
        let placement = match args.string("align") {
            None | Some("end") => Placement::BottomEnd,
            Some("start") => Placement::BottomStart,
            Some(other) => return Err(format!("align is start or end, not {other}")),
        };
        let part = |key: &str| doors.borrow().part(key);
        let mut built = attn_ui::system::Menu::of_row(part(&key), &t)
            .placement(placement)
            .min_width(args.number("width").map_or(190.0, |w| w as f32))
            .open(true);
        if let Some(label) = args.string("label") {
            built = built.label(label.to_owned());
        }
        if let Some(title) = args.string("title") {
            built = built.group_label(title.to_owned());
        }
        if let Some(p) = args.press_later("onDismiss") {
            built = built.on_close_tx(move |s: &mut S, tx: &mut Tx| p.hear(s, tx, Vec::new()));
        }
        let pick = args.press_later("onPick");
        let mut first = None;
        let Some(Data::List(items)) = args.data("items") else {
            return Err("ui.menu needs items = a list of { key, label }".into());
        };
        for item in items {
            let field = |name: &str| match &item {
                Data::Map(fields) => match fields.get(name) {
                    Some(Data::String(s)) => Some(s.clone()),
                    _ => None,
                },
                _ => None,
            };
            if matches!(&item, Data::Map(fields) if fields.get("separator") == Some(&Data::Bool(true)))
            {
                built = built.separator();
                continue;
            }
            let (Some(item_key), Some(label)) = (field("key"), field("label")) else {
                return Err("each item of ui.menu is { key, label } or { separator = true }".into());
            };
            let entry_key = part(&format!("{key}.{item_key}"));
            first.get_or_insert_with(|| entry_key.clone());
            let mut entry = MenuItem::new(label).key(entry_key);
            if let Some(detail) = field("detail") {
                entry = entry.badge(detail);
            }
            if let Some(name) = field("icon") {
                entry = entry.lead(attn_ui::system::menu_mark(glyph_named(&name)?, &t));
            } else if let Some(mark) = field("glyph") {
                entry = entry.lead(attn_ui::system::menu_mark(mark, &t));
            }
            if let Some(p) = pick.clone() {
                entry = entry.on_select_tx(move |s: &mut S, tx: &mut Tx| {
                    p.run(s, tx, vec![("key", Data::from(item_key.as_str()))]);
                });
            }
            built = built.item(entry);
        }
        if let Some(note) = args.string("note") {
            built = built.note(note.to_owned());
        }
        let menu = (key.clone(), opened_at(&doors, &key, &screen));
        let anchor = part(&anchor);
        Ok(show_menu::<S>(built, menu, anchor, first, &doors))
    })
    .props(|n| {
        matches!(
            n,
            "key" | "anchor" | "open" | "align" | "width" | "label" | "title" | "items" | "note"
                | "onPick" | "onDismiss"
        )
    })
}

/// When the menu that a screen names `menu` opened: now, unless the last render drew it too.
fn opened_at(doors: &SharedDoors, menu: &str, screen: &Screen) -> i64 {
    (doors.borrow().menu_opened(menu)).unwrap_or_else(|| screen.now_ms())
}

/// Puts `built` over the window as the `menu` that a screen names, open since its time, with the
/// keyboard on the item `first` each time the menu comes into the person's view. Gives what stands
/// in its place in the drawing.
fn show_menu<S: 'static>(
    built: Menu,
    menu: (String, i64),
    anchor: String,
    first: Option<String>,
    doors: &SharedDoors,
) -> El {
    opened(doors, anchor, true, Some(menu), move |anchor| {
        let mut layer = Vec::new();
        built.anchor(anchor).build(&mut layer);
        if let Some(item) = first
            && let Some(surface) = layer.pop()
        {
            layer.push(surface.on_mount(move |_: &mut S, tx: &mut Tx| {
                tx.focus_and_reveal(item.clone(), true);
            }));
        }
        layer
    })
}

/// A script's `ui.snoozeMenu({ key, anchor, open, name, wait, onPick, onWait, onDismiss })`: while
/// `open`, attn's menu of how long to snooze `name`, or with `wait` how long to wait for it. Its
/// times count from when it opened, and `onPick` hears the `key` of a choice and the time it ends,
/// as RFC 3339, in `until`.
fn snooze_menu<S: 'static>(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    attn_part("snoozeMenu", &[], move |args| {
        let own = parts::key_of(args)?;
        let anchor = (args.string("anchor"))
            .ok_or("needs anchor = the key of the element it opens beside")?
            .to_owned();
        if !args.flag("open") {
            return Ok(el().absolute(0.0, 0.0));
        }
        let name = args
            .string("name")
            .ok_or("needs name = whose turn it is about")?;
        let pick = args.press_later("onPick").ok_or("needs onPick")?;
        let (on_wait, close) = (args.press_later("onWait"), args.press_later("onDismiss"));
        let wait = args.flag("wait");
        if !wait && on_wait.is_none() {
            return Err("needs onWait, which its \"Wait until…\" runs, or wait = true".into());
        }
        let (key, anchor) = (doors.borrow().part(&own), doors.borrow().part(&anchor));
        let opened_ms = opened_at(&doors, &own, &screen);
        let t = doors.borrow().tokens(args.dark());
        let does = SnoozeDoes {
            pick: move |s: &mut S, choice: Choice, tx: &mut Tx| {
                let until = attn_ui::calendar::iso(choice.until(opened_ms));
                pick.run(
                    s,
                    tx,
                    vec![
                        ("key", Data::from(choice.id())),
                        ("until", Data::from(until.as_str())),
                    ],
                );
            },
            wait: move |s: &mut S, tx: &mut Tx| {
                if let Some(wait) = &on_wait {
                    wait.run(s, tx, vec![]);
                }
            },
            close: move |s: &mut S, tx: &mut Tx| {
                if let Some(close) = &close {
                    close.hear(s, tx, vec![]);
                }
            },
        };
        let built = SnoozeMenu {
            key: &key,
            name,
            wait,
            opened_ms,
            cycle: screen.hour_cycle(),
        }
        .build(does, &t);
        let first = snooze::first_item(&key, wait);
        let menu = (own, opened_ms);
        Ok(show_menu::<S>(built, menu, anchor, Some(first), &doors))
    })
    .props(|n| {
        matches!(
            n,
            "key" | "anchor" | "open" | "name" | "wait" | "onPick" | "onWait" | "onDismiss"
        )
    })
}

/// A field's editor: one line, or the lines a script's `lines` asks for.
pub(crate) enum Editor {
    Line(TextInput),
    Lines(TextArea),
}

/// `editor` with `built` applied to whichever editor it holds, as `e`.
macro_rules! each {
    ($editor:expr, $e:ident => $built:expr) => {
        match $editor {
            Editor::Line($e) => Editor::Line($built),
            Editor::Lines($e) => Editor::Lines($built),
        }
    };
}
pub(crate) use each;

/// A script's `ui.field({ key = "note", placeholder = "Add a note", onSubmit = f })`: a one-line
/// text field whose text, selection and undo the host keeps under the screen's name and `key`,
/// outside the script, so they outlast a restart. With `lines = 4` it is a field of several
/// lines, four tall, where Return adds a line and Cmd+Return or Ctrl+Return submits. `onChange`
/// and `onSubmit` hear its `text`; with `clears = true`, a submit empties the field once
/// `onSubmit` has its text. A picture pasted into it reaches `onPaste` as the host keeps it;
/// pasted text goes into the field. With `look = "search"` it is the field that narrows a list.
fn field<S: 'static>(
    doors: SharedDoors,
    fields: Option<FieldsOf<S>>,
    pastes: Option<Paste<S>>,
) -> HostNode {
    attn_part("field", &[], move |args| {
        written_field(args, args.number("lines"), &doors, fields, pastes.as_ref())
    })
    .props(|n| {
        matches!(
            n,
            "label"
                | "placeholder"
                | "lines"
                | "look"
                | "clears"
                | "failed"
                | "onChange"
                | "onSubmit"
                | "onPaste"
                | "onFocus"
                | "keys"
                | "whenEmpty"
                | "onKey"
        )
    })
}

/// The field that `args` describe, of one line or `lines` tall.
pub(crate) fn written_field<S: 'static>(
    args: &mut NodeArgs,
    lines: Option<f64>,
    doors: &SharedDoors,
    fields: Option<FieldsOf<S>>,
    pastes: Option<&Paste<S>>,
) -> Result<El, String> {
    let key = args
        .string("key")
        .ok_or("ui.field needs key = a name for the field, its own on the screen")?
        .to_owned();
    let answer = Input::Field { key: key.clone() };
    let shown_as = doors.borrow().part(&key);
    let name = doors.borrow().name.clone();
    let focus_of = (name.clone(), key.clone());
    let edit = (doors.borrow().fields.get(&key))
        .map_or_else(rune::TextEdit::default, crate::fields::Field::edit);
    let t = doors.borrow().tokens(args.dark());
    let label = args.string("label").unwrap_or(&key).to_owned();
    let placeholder = args.string("placeholder").unwrap_or_default().to_owned();
    let input_key = format!("{shown_as}.input");
    let mut input = match lines {
        None => Editor::Line(
            TextInput::new(&edit)
                .key(input_key)
                .label(label)
                .placeholder(placeholder),
        ),
        Some(lines) => Editor::Lines(
            attn_ui::system::text_area(&edit)
                .key(input_key)
                .rows(lines as usize)
                .label(label)
                .placeholder(placeholder),
        ),
    };
    if let Some(fields) = fields {
        let (at, named) = (name.clone(), key.clone());
        input = each!(input, e => e.on_edit(move |s: &mut S| fields(s).edit(&at, &named)));
        let text = move |s: &mut S, name: &str, key: &str| {
            vec![("text", Data::from(fields(s).edit(name, key).text.clone()))]
        };
        let on_change = args.press_later("onChange");
        let (named, keyed, d) = (name.clone(), key.clone(), doors.clone());
        input = each!(input, e => e.on_change(move |s: &mut S, tx: &mut Tx| {
            let field = fields(s).field(&named, &keyed);
            field.typed += 1;
            let field = field.clone();
            let event = vec![("text", Data::from(field.text().into_owned()))];
            d.borrow_mut().fields.insert(keyed.clone(), field);
            if let Some(p) = &on_change {
                p.hear(s, tx, event);
            }
        }));
        let keys = TileKeys {
            at: Rc::from(shown_as.as_str()),
            bound: Rc::new(bound(args.data("keys"))),
            press: args.press_later("onKey"),
            text: None,
            paste: None,
        };
        let empty_only = bound(args.data("whenEmpty"));
        let escape = FieldEscape {
            at: Rc::from(shown_as.as_str()),
            key: key.clone(),
            handles_escape: keys.press.is_some() && keys.binds("escape"),
            escape_when_empty: empty_only.iter().any(|name| name == "escape"),
        };
        doors.borrow_mut().takes_text(escape);
        if keys.press.is_some() {
            let (name, key) = (name.clone(), key.clone());
            input = each!(input, e => e.on_key(move |s: &mut S, k: &KeyEvent, tx: &mut Tx| {
                let Some(named) = keys.bound_name(k) else {
                    return false;
                };
                if empty_only.contains(&named.to_lowercase())
                    && !fields(s).edit(&name, &key).text.is_empty()
                {
                    return false;
                }
                keys.run(s, named, k, tx);
                true
            }));
        }
        let clears = args.flag("clears");
        if let Some(p) = args.press_later("onSubmit") {
            let d = doors.clone();
            input = each!(input, e => e.on_submit(move |s: &mut S, tx: &mut Tx| {
                let event = text(s, &name, &key);
                if clears {
                    let field = fields(s).field(&name, &key);
                    field.edit_mut().clear();
                    d.borrow_mut().fields.insert(key.clone(), field.clone());
                }
                p.run(s, tx, event);
            }));
        }
    }
    let on_focus = args.press_later("onFocus");
    input = each!(input, e => e.on_focus_change(move |s: &mut S, focused: bool, tx: &mut Tx| {
        if let Some(fields) = fields {
            fields(s).edit(&focus_of.0, &focus_of.1).focused = focused;
        }
        if let Some(p) = &on_focus {
            p.hear(s, tx, vec![("focused", Data::Bool(focused))]);
        }
    }));
    if let (Some(p), Some(pastes)) = (args.press_later("onPaste"), pastes.cloned()) {
        input = each!(input, e => e.on_input_paste(
            move |s: &mut S, content: &rune::ClipboardContent, tx: &mut Tx| {
                let Some(image) = content.image().filter(|_| content.text().is_empty()) else {
                    return false;
                };
                let event = pastes(s, image, tx);
                p.hear(s, tx, event);
                true
            },
        ));
    }
    let search = match args.string("look") {
        None => false,
        Some("search") => true,
        Some(other) => return Err(format!("look is search, not {other}")),
    };
    if search && args.flag("failed") {
        return Err("a field with look = \"search\" takes no failed".into());
    }
    let state = FieldState::failed_if(args.flag("failed"));
    let field: El = match input {
        Editor::Lines(_) if search => {
            return Err("a field with look = \"search\" has one line: take out lines".into());
        }
        Editor::Line(line) if search => attn_ui::system::search_field(line, &t).into(),
        Editor::Line(line) => attn_ui::system::line_box(line, state, &t).into(),
        Editor::Lines(lines) => attn_ui::system::area_box(lines, state, &t).into(),
    };
    Ok(answer.mark(field.key(shown_as)))
}

/// A script's `ui.list({ from = store.list(...), onOpen = function(event), rowHeight = 28 })`: the
/// list's items in the order its order function gives, a row each as its row function builds it.
fn list<S: 'static>(screen: Rc<Screen>, doors: SharedDoors, asks: Option<AsksAt<S>>) -> HostNode {
    HostNode::new("list", move |args| {
        let id = match args.data("from") {
            Some(Data::Map(fields)) => match fields.get("id") {
                Some(Data::Integer(id)) => *id,
                Some(Data::Number(id)) => *id as i64,
                _ => 0,
            },
            _ => 0,
        };
        let id = usize::try_from(id - 1)
            .map_err(|_| "ui.list needs from = a list store.list made".to_owned())?;
        if !screen.rowed(id) {
            return Err(
                "ui.list draws a store.list's rows, and this store.list has no row: give it row = function(item, read, at)"
                    .to_owned(),
            );
        }
        let key = doors.borrow().part(args.string("key").unwrap_or("list"));
        let height = args.number("rowHeight").unwrap_or(28.0) as f32;
        let shows = Shows {
            sections: section_names(args, "sections")?,
            folded: section_names(args, "folded")?.unwrap_or_default(),
        };
        let scroll = !matches!(args.data("scrollY"), Some(Data::Bool(false)));
        doors.borrow_mut().key_owners.insert(key.clone());
        Ok(screen.list_el::<S>(
            id,
            key,
            height,
            args.press_later("onOpen"),
            shows,
            scroll,
            asks.clone(),
        ))
    })
    .props(|name| {
        matches!(
            name,
            "from" | "onOpen" | "rowHeight" | "sections" | "folded" | "scrollY"
        )
    })
}

/// A `ui.list` prop that names sections, such as `sections = { "waiting" }`, each name once.
fn section_names(args: &NodeArgs, prop: &str) -> Result<Option<Rc<[String]>>, String> {
    let names = match args.data(prop) {
        None | Some(Data::Nil) => return Ok(None),
        Some(Data::Map(empty)) if empty.is_empty() => Vec::new(),
        Some(Data::List(names)) => names,
        Some(_) => {
            return Err(format!(
                "ui.list {prop} are names, such as {{ \"waiting\" }}"
            ));
        }
    };
    let mut seen = Vec::with_capacity(names.len());
    for name in &names {
        let name = (name.as_str())
            .ok_or_else(|| format!("ui.list {prop} are names, such as {{ \"waiting\" }}"))?;
        if !seen.iter().any(|s: &String| s == name) {
            seen.push(name.to_owned());
        }
    }
    Ok(Some(seen.into()))
}

/// The part of a module screen holding the keyboard that Escape goes to: a pill waiting for its
/// second press, else in the order D27 of the modules plot settles, the focused `ui.field` that
/// binds it, else the innermost `ui.keys` around the focus that binds it, else the focused field
/// lets go, else the screen is left.
pub enum Escape {
    /// The pill let go, and the keyboard stays where it is.
    Disarmed,
    Field,
    Keys(TileKeys),
    /// The field lets go, and the keyboard goes to the innermost `ui.keys` around it, by key.
    LetGo(Option<String>),
    Leave,
}

/// Why a name card's name was refused, and the name it was refused for: the card shows the reason
/// while its field still holds that name.
#[derive(Clone)]
pub(crate) struct RefusedName {
    why: String,
    name: String,
}

/// What a name card that the last render drew carries into the next.
#[derive(Clone, Default)]
pub(crate) struct DrawnNameCard {
    pub(crate) refused: Option<RefusedName>,
    pub(crate) took_keyboard: bool,
}

/// A script's `ui.nameCard({ key, placeholder, action, error, busy, returnFocus, onSubmit,
/// onCancel })`: a card in a list that asks for a name and makes something by it. Its field, keyed
/// `<key>.name`, starts empty and takes the keyboard each time the card shows, and `onSubmit`
/// hears its `text`. Escape and Cancel run `onCancel`. When the card goes with the keyboard in it,
/// the keyboard goes to the part keyed `returnFocus`.
fn name_card<S: 'static>(doors: SharedDoors, fields: Option<FieldsOf<S>>) -> HostNode {
    attn_part("nameCard", &[], move |args| {
        let own = parts::key_of(args)?;
        let action = args.string("action").ok_or("needs action = its button")?;
        let submit = args.press_later("onSubmit").ok_or("needs onSubmit")?;
        let cancel = args.press_later("onCancel").ok_or("needs onCancel")?;
        let field = NameCard::field_key(&own);
        let (key, shown_as) = (doors.borrow().part(&own), doors.borrow().part(&field));
        let screen = doors.borrow().name.clone();
        let kept = doors.borrow().fields.get(&field).cloned();
        let edit = kept.unwrap_or_default().edit();
        let mut input = TextInput::new(&edit);
        if let Some(fields) = fields {
            let (edited, edited_field) = (screen.clone(), field.clone());
            let (changed, changed_field) = (screen.clone(), field.clone());
            let (focused_in, focused_field) = (screen.clone(), field.clone());
            let held = doors.clone();
            input = input
                .on_edit(move |s: &mut S| fields(s).edit(&edited, &edited_field))
                .on_change(move |s: &mut S, _: &mut Tx| {
                    let kept = fields(s).field(&changed, &changed_field);
                    kept.typed += 1;
                    (held.borrow_mut().fields).insert(changed_field.clone(), kept.clone());
                })
                .on_focus_change(move |s: &mut S, focused: bool, _: &mut Tx| {
                    fields(s).edit(&focused_in, &focused_field).focused = focused;
                });
        }
        let (refused, took_keyboard) = {
            let mut d = doors.borrow_mut();
            let was = (d.name_cards_were.get(&field).cloned()).unwrap_or_default();
            let refused = args.string("error").map(|why| {
                was.refused
                    .filter(|was| was.why == why)
                    .unwrap_or_else(|| RefusedName {
                        why: why.to_owned(),
                        name: edit.text.trim().to_owned(),
                    })
            });
            let drawn = DrawnNameCard {
                refused: refused.clone(),
                took_keyboard: was.took_keyboard,
            };
            d.name_cards.insert(field.clone(), drawn);
            d.field_keys.push(FieldEscape {
                at: Rc::from(shown_as.as_str()),
                key: field.clone(),
                handles_escape: true,
                escape_when_empty: false,
            });
            d.key_owners.insert(shown_as.clone());
            (refused, was.took_keyboard)
        };
        let busy = args.flag("busy");
        let submitted = doors.clone();
        let placeholder = args.string("placeholder").unwrap_or_default();
        let card = NameCard {
            key: &key,
            label: args.string("label").unwrap_or(placeholder),
            placeholder,
            action,
            error: (refused.as_ref())
                .filter(|refused| refused.name == edit.text.trim())
                .map(|refused| refused.why.as_str()),
            busy,
        }
        .build(
            &edit.text,
            input,
            move |s: &mut S, tx: &mut Tx| {
                let Some(fields) = fields.filter(|_| !busy) else {
                    return;
                };
                let text = fields(s).edit(&screen, &field).text.clone();
                (submitted.borrow_mut().names_submitted).push(field.clone());
                submit.run(s, tx, vec![("text", Data::from(text))]);
            },
            move |s: &mut S, tx: &mut Tx| cancel.run(s, tx, vec![]),
            &doors.borrow().tokens(args.dark()),
        );
        let card = match took_keyboard {
            false => {
                let (doors, field) = (doors.clone(), NameCard::field_key(&own));
                card.on_mount(move |_: &mut S, tx: &mut Tx| {
                    let mut d = doors.borrow_mut();
                    if d.unseen {
                        return;
                    }
                    if let Some(drawn) = d.name_cards.get_mut(&field) {
                        drawn.took_keyboard = true;
                    }
                    tx.focus_and_reveal(shown_as.clone(), true);
                })
            }
            true => card,
        };
        Ok(match args.string("returnFocus") {
            Some(back) => card.focus_return(doors.borrow().part(back)),
            None => card,
        })
    })
    .props(|n| {
        matches!(
            n,
            "key"
                | "label"
                | "placeholder"
                | "action"
                | "error"
                | "busy"
                | "returnFocus"
                | "onSubmit"
                | "onCancel"
        )
    })
}

#[derive(Clone)]
pub(crate) struct FieldEscape {
    pub(crate) at: Rc<str>,
    key: String,
    handles_escape: bool,
    escape_when_empty: bool,
}

impl FieldEscape {
    /// That of a field whose script never hears Escape.
    pub(crate) fn none(shown_as: &str, key: &str) -> FieldEscape {
        FieldEscape {
            at: Rc::from(shown_as),
            key: key.to_owned(),
            handles_escape: false,
            escape_when_empty: false,
        }
    }

    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    fn takes_escape(&self, empty: bool) -> bool {
        self.handles_escape && (!self.escape_when_empty || empty)
    }
}

/// Where Escape goes in a screen whose `fields` and `keys` were drawn in that order, innermost
/// first, with the keyboard where `tx` says. While the screen `fills` its window the script hears no
/// Escape, so it cannot keep the person there. What is open inside a field that `holds` one, such as
/// a find bar, closes first.
pub(crate) fn escape(
    fields: &[FieldEscape],
    keys: &[TileKeys],
    fills: bool,
    tx: &Tx,
    is_empty: impl Fn(&str) -> bool,
    holds: impl Fn(&str) -> bool,
) -> Escape {
    let field = fields.iter().find(|field| tx.focus_within(&field.at));
    if field.is_some_and(|field| holds(&field.key)) {
        return Escape::Field;
    }
    if !fills && field.is_some_and(|field| field.takes_escape(is_empty(&field.key))) {
        return Escape::Field;
    }
    let focused = tx.focused().is_some();
    let mut around = keys.iter().filter(|k| !focused || tx.focus_within(&k.at));
    if !fills && let Some(keys) = around.clone().find(|k| k.binds("escape")) {
        return Escape::Keys(keys.clone());
    }
    match field.is_some() || tx.text_focused() {
        true => Escape::LetGo(around.next().map(|k| k.at.to_string())),
        false => Escape::Leave,
    }
}

/// A script's `ui.keys`: the keys it binds and the function it runs on them, the function
/// that hears the text typed into it, and the one that hears a pasted image.
#[derive(Clone)]
pub struct TileKeys {
    pub(crate) at: Rc<str>,
    bound: Rc<Vec<String>>,
    press: Option<Press>,
    text: Option<Press>,
    paste: Option<Press>,
}

fn typed(k: &KeyEvent) -> Option<&str> {
    match &k.key {
        rune::Key::Text(text) if !k.mods.cmd && !k.mods.ctrl && !text.is_empty() => Some(text),
        _ => None,
    }
}

impl TileKeys {
    fn binds(&self, name: &str) -> bool {
        self.bound.contains(&name.to_lowercase())
    }

    fn bound_name(&self, k: &KeyEvent) -> Option<String> {
        if k.mods.cmd || k.mods.ctrl || k.mods.alt {
            return None;
        }
        let name = key_name(k)?;
        self.bound.contains(&name.to_lowercase()).then_some(name)
    }

    fn run<S: 'static>(&self, s: &mut S, name: String, k: &KeyEvent, tx: &mut Tx) {
        if let Some(p) = &self.press {
            p.run(
                s,
                tx,
                vec![
                    ("name", Data::from(name)),
                    ("shift", Data::Bool(k.mods.shift)),
                ],
            );
        }
    }

    /// Runs `onKey` for `k` as typing it with the keyboard inside the tile would, without the
    /// keyboard, or `onText` for the text it types. Whether either heard `k`.
    pub fn press<S: 'static>(&self, s: &mut S, k: &KeyEvent, tx: &mut Tx) -> bool {
        match self.bound_name(k) {
            Some(name) => {
                self.run(s, name, k, tx);
                true
            }
            None => typed(k).is_some_and(|text| self.text(s, text, false, tx)),
        }
    }

    /// Whether these keys hear text, through `onText`.
    pub fn hear_text(&self) -> bool {
        self.text.is_some()
    }

    /// Runs `onText` with `text`: typed, composed by an input method, or pasted. Whether these
    /// keys hear text.
    pub fn text<S: 'static>(&self, s: &mut S, text: &str, paste: bool, tx: &mut Tx) -> bool {
        let Some(p) = &self.text else {
            return false;
        };
        p.hear(
            s,
            tx,
            vec![("text", Data::from(text)), ("paste", Data::Bool(paste))],
        );
        true
    }

    /// Whether these keys hear a pasted image, through `onPaste`.
    pub fn hear_paste(&self) -> bool {
        self.paste.is_some()
    }

    /// Runs `onPaste` with the event `pasted`. Whether these keys hear a pasted image.
    pub fn paste<S: 'static>(
        &self,
        s: &mut S,
        pasted: Vec<(&'static str, Data)>,
        tx: &mut Tx,
    ) -> bool {
        let Some(p) = &self.paste else {
            return false;
        };
        p.hear(s, tx, pasted);
        true
    }
}

/// One entry of a `keys` list: `"Up"`, `{ "Up", "previous" }` or `{ { "Up", "Down" }, "move" }`.
struct KeyEntry {
    names: Vec<String>,
    does: Option<String>,
}

fn key_entries(keys: Option<Data>) -> Vec<KeyEntry> {
    let Some(Data::List(list)) = keys else {
        return Vec::new();
    };
    let text = |data: Data| data.as_str().map(str::to_owned);
    (list.into_iter())
        .map(|entry| {
            let (names, does) = match entry {
                Data::List(pair) => {
                    let mut pair = pair.into_iter();
                    (pair.next(), pair.next())
                }
                name => (Some(name), None),
            };
            let names = match names {
                Some(Data::List(names)) => names,
                name => name.into_iter().collect(),
            };
            KeyEntry {
                names: names.into_iter().filter_map(text).collect(),
                does: does.and_then(text).filter(|does| !does.is_empty()),
            }
        })
        .collect()
}

/// The key names a `keys` list binds, lowercased.
fn bound(keys: Option<Data>) -> Vec<String> {
    (key_entries(keys).iter())
        .flat_map(|entry| &entry.names)
        .map(|name| name.to_lowercase())
        .collect()
}

/// The key `name` as attn's hints write it on a cap.
fn cap(name: String) -> String {
    match name.to_lowercase().as_str() {
        "up" => "↑",
        "down" => "↓",
        "left" => "←",
        "right" => "→",
        "enter" => "↵",
        "escape" => "esc",
        "space" => "space",
        _ => return name,
    }
    .to_owned()
}

/// A script's `ui.keyHints({ key, keys })`: what the keys of a `ui.keys` list do, on one line that
/// leaves out whole the last hints that do not fit. An entry that does not say what it does has no
/// hint.
fn key_hints(doors: SharedDoors) -> HostNode {
    attn_part("keyHints", &[], move |args| {
        let key = doors.borrow().part(&parts::key_of(args)?);
        let t = parts::tokens(args, &doors);
        let hints = (key_entries(args.data("keys")).into_iter())
            .filter_map(|KeyEntry { names, does }| Some((names, does?)))
            .map(|(names, does)| keys_hint(names.into_iter().map(cap), does, &t));
        Ok(PlayerFrame::hints(key, hints))
    })
    .props(|n| matches!(n, "key" | "keys"))
}

/// How large a spinner stands in a line of controls, as in the video player's.
const SPINNER: f32 = 14.0;

/// A script's `ui.spinner({ key })`: attn's spinner, for work that goes on.
fn spinner(doors: SharedDoors) -> HostNode {
    attn_part("spinner", &[], move |args| {
        let key = doors.borrow().part(&parts::key_of(args)?);
        let t = parts::tokens(args, &doors);
        Ok(rune_kit::Spinner::new()
            .size(SPINNER)
            .build(attn_ui::kit(&t))
            .key(key))
    })
    .props(|n| n == "key")
}

fn keys<S: 'static>(doors: SharedDoors) -> HostNode {
    HostNode::new("keys", move |args| {
        let at = {
            let key = args
                .string("key")
                .ok_or("ui.keys needs key = a name for its part, its own on the screen")?;
            doors.borrow().part(key)
        };
        let keys = TileKeys {
            at: Rc::from(at.as_str()),
            bound: Rc::new(bound(args.data("keys"))),
            press: args.press_later("onKey"),
            text: args.press_later("onText"),
            paste: args.press_later("onPaste"),
        };
        {
            let mut d = doors.borrow_mut();
            match d.entry.as_mut() {
                Some(entry) => entry.keys.push(keys.clone()),
                None => d.keys.push(keys.clone()),
            }
        }
        let autofocus = args.flag("autofocus");
        let (down, up, lost, left_within) =
            (doors.clone(), doors.clone(), doors.clone(), doors.clone());
        let held = keys.bound.clone();
        let mut children = std::mem::take(&mut args.children);
        let child_owner = if children.len() == 1 {
            children[0]
                .key_ref()
                .is_some_and(|key| doors.borrow().key_owners.contains(key))
        } else {
            false
        };
        doors.borrow_mut().key_owners.insert(at.clone());
        let drawn_as_child = children.len() == 1 && !child_owner;
        doors
            .borrow()
            .shortcut_scope(&at, &mut children, drawn_as_child);
        let el = match (children.len(), child_owner) {
            (1, false) => children.remove(0),
            (1, true) => col().w_full().min_h(0.0).child(children.remove(0)),
            _ => children.into_iter().fold(col(), El::child),
        };
        let el = el
            .key(at)
            .focusable(true)
            .on_key(move |s: &mut S, k: &KeyEvent, tx: &mut Tx| {
                let Some(name) = keys.bound_name(k) else {
                    let presses =
                        typed(k) == Some(" ") && !k.mods.shift && down.borrow().on_a_control(tx);
                    return !presses && typed(k).is_some_and(|text| keys.text(s, text, false, tx));
                };
                down.borrow_mut().held.insert(name.to_lowercase());
                keys.run(s, name, k, tx);
                true
            })
            .on_key_up(move |_: &mut S, k: &KeyEvent, tx: &mut Tx| {
                let Some(name) = key_name(k).map(|n| n.to_lowercase()) else {
                    return false;
                };
                tx.live_only();
                held.contains(&name) && up.borrow_mut().held.remove(&name)
            })
            .on_focus_lost(move |_: &mut S, _: &mut Tx| lost.borrow_mut().held.clear())
            .on_focus_within_change_any(move |within, _| {
                if !within {
                    left_within.borrow_mut().held.clear();
                }
            });
        Ok(if autofocus { el.autofocus() } else { el })
    })
    .props(|n| matches!(n, "keys" | "onKey" | "onText" | "onPaste" | "autofocus"))
}

fn drag<S: 'static>() -> HostNode {
    HostNode::new("drag", move |args| {
        let press = args.press_later("onDrag");
        Ok(children(args)
            .data(Dragged)
            .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
                let phase = match d.phase {
                    Phase::Down => "down",
                    Phase::Move => "move",
                    Phase::Up => "up",
                };
                if let Some(p) = &press {
                    p.hear(
                        s,
                        tx,
                        vec![
                            ("phase", Data::from(phase)),
                            ("x", number(d.x)),
                            ("y", number(d.y)),
                            ("dx", number(d.dx)),
                            ("dy", number(d.dy)),
                            ("w", number(d.w)),
                            ("h", number(d.h)),
                            ("startX", number(d.start_x)),
                            ("startY", number(d.start_y)),
                        ],
                    );
                }
            }))
    })
    .props(|n| n == "onDrag")
}

/// A script's `ui.touch({ onTouch }, { ... })`: its child, on which `onTouch` hears every finger and
/// pen from where it lands until it lifts. Its child hears none of them, only a mouse.
fn touch<S: 'static>() -> HostNode {
    HostNode::new("touch", move |args| {
        let press = args.press_later("onTouch");
        Ok(children(args).data(Touched).on_touch(
            move |s: &mut S, touch: TouchEvent, tx: &mut Tx| {
                let Some(press) = &press else { return false };
                let phase = match touch.phase {
                    TouchPhase::Started => "down",
                    TouchPhase::Moved => "move",
                    TouchPhase::Ended => "up",
                    TouchPhase::Cancelled => "cancel",
                };
                press.hear(
                    s,
                    tx,
                    vec![
                        ("phase", Data::from(phase)),
                        ("finger", Data::from(format!("{:x}", touch.id & !PEN))),
                        ("pen", Data::Bool(touch.id & PEN != 0)),
                        ("x", number(touch.x)),
                        ("y", number(touch.y)),
                        ("time", Data::Number(touch.time)),
                    ],
                );
                true
            },
        ))
    })
    .props(|n| n == "onTouch")
}

fn canvas<S: 'static>(doors: SharedDoors) -> HostNode {
    HostNode::new("canvas", move |args| {
        let name = args
            .string("key")
            .filter(|k| !k.is_empty())
            .ok_or("ui.canvas needs key = the name of an attn.canvas")?
            .to_owned();
        let list = doors
            .borrow_mut()
            .canvas(&name)
            .ok_or("ui.canvas: the tile has too many canvases")?;
        let (paint, moved, left) = (list.clone(), list.clone(), list);
        let handler = args.press_later("onPointer");
        let redraw = paint.borrow().redraw.clone();
        let drawing = canvas_with_live(&redraw, move |size, _, shape| {
            let mut l = paint.borrow_mut();
            l.size = size;
            l.shape(shape)
        })
        .w_full()
        .h_full();
        let container = el().clip_soft(0.0).key(doors.borrow().part(&name));
        Ok(container
            .child(drawing)
            .on_pointer_move_local(move |s: &mut S, e: PointerEvent, tx: &mut Tx| {
                moved.borrow_mut().pointer = (e.x, e.y, true, e.pressing);
                match &handler {
                    Some(p) => {
                        p.hear(
                            s,
                            tx,
                            vec![
                                ("x", number(e.x)),
                                ("y", number(e.y)),
                                ("w", number(e.w)),
                                ("h", number(e.h)),
                                ("down", Data::Bool(e.pressing)),
                            ],
                        );
                    }
                    None => tx.live_only(),
                }
            })
            .on_hover_change(move |_: &mut S, on: bool, tx: &mut Tx| {
                if !on {
                    left.borrow_mut().pointer.2 = false;
                }
                tx.live_only();
            }))
    })
    .props(|n| n == "onPointer")
}

/// `control`, which takes the keyboard as it first shows when `autofocus`.
fn focused_first(control: El, autofocus: bool) -> El {
    match autofocus {
        true => control.autofocus(),
        false => control,
    }
}

fn button<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("button", &["size"], move |args| {
        let t = doors.borrow().tokens(args.dark());
        let label = args
            .content()
            .or(args.string("label"))
            .unwrap_or_default()
            .to_owned();
        if let Some(name) = args.string("icon") {
            let key = args
                .string("key")
                .ok_or("ui.button with an icon needs key, as attn's own icon buttons have")?;
            let key = doors.borrow().part(key);
            let (size, ink) = match args.data("size") {
                None => (IconSize::Regular, t.text_tertiary),
                Some(Data::String(size)) if size == "large" => (IconSize::Large, t.text_primary),
                Some(_) => return Err("size is \"large\", or left out".into()),
            };
            let mut b = attn_ui::system::icon_button(key, label, glyph_named(name)?, size)
                .ink(ink)
                .disabled(args.flag("disabled"));
            if let Some(p) = args.press_later("onPress") {
                b = b.on_press(move |s: &mut S, tx: &mut Tx| p.run(s, tx, vec![]));
            }
            return Ok(focused_first(b.build(&t).into(), args.flag("autofocus")));
        }
        if args.get("size").is_some() {
            return Err("only a button with an icon takes size".into());
        }
        let look = match args.string("look") {
            Some("primary") => Look::Primary,
            Some("quiet") => Look::Quiet,
            Some("danger") => Look::Danger,
            _ => Look::Plain,
        };
        let mut b = Button::new(label)
            .look(look)
            .disabled(args.flag("disabled"));
        if let Some(p) = args.press_later("onPress") {
            b = b.on_press(move |s: &mut S, tx: &mut Tx| p.run(s, tx, vec![]));
        }
        Ok(focused_first(b.build(&t).into(), args.flag("autofocus")))
    })
    .props(|n| {
        matches!(
            n,
            "label" | "look" | "disabled" | "onPress" | "icon" | "size" | "autofocus"
        )
    })
}

fn toggle<S: 'static>(doors: SharedDoors) -> HostNode {
    attn_part("switch", &[], move |args| {
        let t = doors.borrow().tokens(args.dark());
        let label = args.string("label").unwrap_or_default().to_owned();
        let on = args.flag("on");
        let p = args.press_later("onToggle");
        let name = args.string("name").unwrap_or("switch").to_owned();
        Ok(switch::<S>(
            name,
            &label,
            on,
            if args.flag("hideLabel") {
                Beside::Nothing
            } else {
                Beside::Label
            },
            args.flag("disabled"),
            &t,
            move |s, tx| {
                if let Some(p) = &p {
                    p.run(s, tx, vec![("on", Data::Bool(!on))]);
                }
            },
        )
        .into())
    })
    .props(|n| {
        matches!(
            n,
            "label" | "hideLabel" | "on" | "onToggle" | "name" | "disabled"
        )
    })
}
