//! The kinds attn draws, each built once here for both authors: a module screen calls a kind as
//! `ui.<kind>`, and a program's surface names it as `k`.

pub(crate) mod catalog_generated;

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use attn_ui::Tokens;
use attn_ui::blocks::{Apart, Card, Inline, Stack};
use attn_ui::system::{Button, Check, FieldState, Look, Type, line_box, tinted_pill, words};
use rune::{Color, DragPayload, El, Tx, col};
use rune_kit::TextInput;
use rune_kit::markdown::Markdown;
use rune_luau::{Data, HostNode, NodeArgs};

use crate::nodes::tokens;
pub(crate) use catalog_generated as catalog;

/// What one node's event runs, with the event's fields.
pub(crate) type On<S> = Rc<dyn Fn(&mut S, &mut Tx, Vec<(&'static str, Data)>)>;
pub(crate) type Edit<S> = Rc<dyn Fn(&mut S) -> &mut rune::TextEdit>;
pub(crate) type Hook<S> = Rc<dyn Fn(&mut S)>;

/// A node's props, from a screen's call or from a surface's stored node.
pub(crate) enum Props<'a> {
    Luau(&'a NodeArgs),
    Data(Option<&'a BTreeMap<String, Data>>),
}

impl Props<'_> {
    pub(crate) fn text(&self, name: &str) -> Option<&str> {
        match self {
            Props::Luau(args) => args.string(name),
            Props::Data(props) => props.and_then(|p| p.get(name)).and_then(Data::as_str),
        }
    }

    pub(crate) fn flag(&self, name: &str) -> bool {
        match self {
            Props::Luau(args) => args.flag(name),
            Props::Data(props) => matches!(props.and_then(|p| p.get(name)), Some(Data::Bool(true))),
        }
    }
}

/// The parts of a field the surface keeps outside its node: the text shown, where the person's
/// edits go, and what leaving it does. Without a place for edits it takes no typing.
pub(crate) struct FieldParts<S> {
    pub(crate) shown: rune::TextEdit,
    pub(crate) edit: Option<Edit<S>>,
    pub(crate) changed: Option<Hook<S>>,
    pub(crate) left: Option<Hook<S>>,
}

/// One node to build: its element key, props, built children, and the handler of each of its
/// events. A busy node runs no event until its last one's outcome; `said` is why it was refused.
pub(crate) struct Node<'a, S> {
    pub(crate) key: String,
    pub(crate) props: Props<'a>,
    pub(crate) children: Vec<El>,
    pub(crate) dark: bool,
    pub(crate) on: &'a dyn Fn(&str) -> Option<On<S>>,
    pub(crate) busy: bool,
    pub(crate) said: Option<String>,
    pub(crate) field: Option<FieldParts<S>>,
}

pub(crate) fn apart(props: &Props) -> Apart {
    match props.text("gap") {
        Some("none") => Apart::None,
        Some("small") => Apart::Small,
        Some("large") => Apart::Large,
        _ => Apart::Normal,
    }
}

fn ink(t: &Tokens, tone: Option<&str>) -> Color {
    match tone {
        Some("muted") => t.text_tertiary,
        Some("accent") => t.accent,
        Some("success") => t.success,
        Some("warning") => t.warning,
        Some("error") => t.error,
        _ => t.text_primary,
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `2027-03-01` as `Mar 1`; a value that is not a day draws as written.
fn short_day(value: &str) -> String {
    let month = value.get(5..7).and_then(|m| m.parse::<usize>().ok());
    let day = value.get(8..10).and_then(|d| d.parse::<u32>().ok());
    match (month.and_then(|m| MONTHS.get(m.wrapping_sub(1))), day) {
        (Some(month), Some(day)) => format!("{month} {day}"),
        _ => value.to_owned(),
    }
}

fn press<S: 'static>(el: El, on: Option<On<S>>, busy: bool) -> El {
    match on {
        Some(on) if !busy => el.on_press_tx(move |s: &mut S, tx: &mut Tx| on(s, tx, Vec::new())),
        _ => el,
    }
}

/// The node `kind` names, built over attn's parts.
pub(crate) fn build<S: 'static>(kind: &str, node: Node<S>) -> Result<El, String> {
    let t = tokens(node.dark);
    let Node {
        key,
        props,
        children,
        on,
        busy,
        said,
        field,
        ..
    } = node;
    let el: El = match kind {
        "row" => Inline::spaced(apart(&props)).key(key).children(children),
        "col" => {
            let head = (props.text("head"))
                .map(|head| words(head.to_owned(), Type::Label, t.text_secondary));
            Stack::spaced(apart(&props))
                .key(key)
                .children(head)
                .children(children)
        }
        "card" => {
            let card = Card::new(key).push_all(children).build(&t);
            press(card, on("press"), busy)
        }
        "text" => words(
            props.text("text").unwrap_or_default().to_owned(),
            Type::Body,
            ink(&t, props.text("tone")),
        )
        .wrap()
        .key(key),
        "md" => Markdown::new(props.text("text").unwrap_or_default())
            .streaming(true)
            .build(attn_ui::kit(&t))
            .key(key),
        "badge" => tinted_pill(
            key,
            props.text("text").unwrap_or_default().to_owned(),
            ink(&t, props.text("tone").or(Some("accent"))),
            &t,
        ),
        "date" => words(
            short_day(props.text("value").unwrap_or_default()),
            Type::Small,
            ink(&t, props.text("tone").or(Some("muted"))),
        )
        .single_line()
        .key(key),
        "check" => {
            let checked = props.flag("checked");
            let change = on("change").filter(|_| !busy);
            Check::new(key, props.text("label").unwrap_or_default().to_owned())
                .checked(checked)
                .disabled(busy)
                .build(&t, move |s: &mut S, tx: &mut Tx| {
                    if let Some(change) = &change {
                        change(s, tx, vec![("checked", Data::Bool(!checked))]);
                    }
                })
                .into()
        }
        "button" => {
            let look = match props.text("look") {
                Some("primary") => Look::Primary,
                Some("quiet") => Look::Quiet,
                Some("danger") => Look::Danger,
                _ => Look::Plain,
            };
            let mut button = Button::new(props.text("label").unwrap_or_default().to_owned())
                .look(look)
                .disabled(busy);
            if let Some(pressed) = on("press").filter(|_| !busy) {
                button =
                    button.on_press_tx(move |s: &mut S, tx: &mut Tx| pressed(s, tx, Vec::new()));
            }
            let button: El = button.build(&t).into();
            button.key(key)
        }
        "field" => {
            let parts = field.ok_or("a field needs the surface's parts")?;
            let mut input = TextInput::new(&parts.shown)
                .label(key.clone())
                .placeholder(props.text("placeholder").unwrap_or_default().to_owned());
            if let Some(edit) = parts.edit.clone() {
                let typing = edit.clone();
                input = input.on_edit(move |s: &mut S| typing(s));
                if let Some(submit) = on("submit").filter(|_| !busy) {
                    input = input.on_submit(move |s: &mut S, tx: &mut Tx| {
                        let text = edit(s).text.clone();
                        submit(s, tx, vec![("text", Data::from(text))]);
                    });
                }
            }
            if let Some(changed) = parts.changed {
                input = input.on_change(move |s: &mut S, _: &mut Tx| changed(s));
            }
            if let Some(left) = parts.left {
                input = input.on_focus_change(move |s: &mut S, focused: bool, _: &mut Tx| {
                    if !focused {
                        left(s);
                    }
                });
            }
            let field: El = line_box(input, FieldState::Ready, &t).into();
            field.key(key)
        }
        other => return Err(format!("no kind \"{other}\"")),
    };
    let el = if busy { el.opacity(0.6) } else { el };
    Ok(match said {
        Some(said) => Stack::tight()
            .child(el)
            .child(words(said, Type::Small, t.error).wrap()),
        None => el,
    })
}

/// What a drag carries: the node's id, and the surface or tile it came from, so only that one
/// takes its drop.
#[derive(Clone, Debug)]
pub(crate) struct Carried {
    pub(crate) from: Arc<str>,
    pub(crate) id: String,
}

pub(crate) fn carry(el: El, from: &Arc<str>, id: &str) -> El {
    el.drag_payload(Carried {
        from: from.clone(),
        id: id.to_owned(),
    })
}

fn carried<'a>(payload: &'a DragPayload, from: &str) -> Option<&'a Carried> {
    payload
        .downcast_ref::<Carried>()
        .filter(|carried| &*carried.from == from)
}

fn takes<S: 'static>(
    el: El,
    from: &Arc<str>,
    on: &On<S>,
    before: impl Fn(f32, f32) -> Option<String> + 'static,
) -> El {
    let (accepts, dropped, on) = (from.clone(), from.clone(), on.clone());
    el.accepts_payload(move |_: &S, payload| carried(payload, &accepts).is_some())
        .on_payload_drop(move |s: &mut S, payload, point, tx: &mut Tx| {
            let Some(carried) = carried(payload, &dropped) else {
                return;
            };
            let before = before(point.y, point.h);
            if before.as_ref() == Some(&carried.id) {
                return;
            }
            let mut fields = vec![("dragged", Data::from(carried.id.clone()))];
            if let Some(before) = before {
                fields.push(("before", Data::from(before)));
            }
            on(s, tx, fields);
        })
}

/// Children that take a drop, each `(id, element)`: a drop on a child's upper half lands
/// before it, on its lower half before the next.
pub(crate) fn drop_children<S: 'static>(
    children: Vec<(String, El)>,
    from: &Arc<str>,
    on: &On<S>,
) -> Vec<El> {
    let ids: Vec<String> = children.iter().map(|(id, _)| id.clone()).collect();
    children
        .into_iter()
        .enumerate()
        .map(|(i, (id, child))| drop_child(child, id, ids.get(i + 1).cloned(), from, on))
        .collect()
}

/// The child `id`, followed by `next`, taking a drop: on its upper half before it, on its
/// lower half before `next`.
pub(crate) fn drop_child<S: 'static>(
    child: El,
    id: String,
    next: Option<String>,
    from: &Arc<str>,
    on: &On<S>,
) -> El {
    takes(rune::el().child(child), from, on, move |y, h| {
        if y < h / 2.0 {
            Some(id.clone())
        } else {
            next.clone()
        }
    })
}

/// A node that takes a drop past its last child.
pub(crate) fn drop_at_end<S: 'static>(el: El, from: &Arc<str>, on: &On<S>) -> El {
    takes(el, from, on, |_, _| None)
}

fn luau_on<S: 'static>(args: &NodeArgs, event: &str) -> Option<On<S>> {
    let name = format!("on{}{}", event[..1].to_uppercase(), &event[1..]);
    let press = args.press_later(&name)?;
    Some(Rc::new(move |s: &mut S, tx: &mut Tx, fields| {
        press.run(s, tx, fields)
    }))
}

fn known(spec: &'static catalog::KindSpec) -> impl Fn(&str) -> bool + 'static {
    move |name| {
        spec.props.contains(&name)
            || spec.events.iter().any(|e| {
                name.strip_prefix("on")
                    .is_some_and(|rest| rest.eq_ignore_ascii_case(e))
            })
    }
}

/// `ui.<kind>` for each kind a screen does not already draw as Rune's own.
pub(crate) fn nodes<S: 'static>() -> Vec<HostNode> {
    let mut nodes: Vec<HostNode> = catalog::KINDS
        .iter()
        .filter(|spec| !spec.rune)
        .map(|spec| {
            HostNode::new(spec.name, move |args| {
                let children = std::mem::take(&mut args.children);
                let args = &*args;
                let key = args.string("key").unwrap_or(spec.name).to_owned();
                let on = |event: &str| luau_on::<S>(args, event);
                build::<S>(
                    spec.name,
                    Node {
                        key,
                        props: Props::Luau(args),
                        children,
                        dark: args.dark(),
                        on: &on,
                        busy: false,
                        said: None,
                        field: None,
                    },
                )
            })
            .props(known(spec))
        })
        .collect();
    nodes.push(
        HostNode::new("dragSource", |args| {
            let id = args
                .string("id")
                .ok_or("ui.dragSource needs id = the name its drop hears as dragged")?
                .to_owned();
            let from: Arc<str> = args.string("from").unwrap_or("screen").into();
            let child = std::mem::take(&mut args.children)
                .into_iter()
                .next()
                .unwrap_or_else(rune::el);
            Ok(carry(child, &from, &id))
        })
        .props(|n| matches!(n, "id" | "from")),
    );
    nodes.push(
        HostNode::new("dropTarget", |args| {
            let on =
                luau_on::<S>(args, "drop").ok_or("ui.dropTarget needs onDrop = function(event)")?;
            let from: Arc<str> = args.string("from").unwrap_or("screen").into();
            let children = std::mem::take(&mut args.children)
                .into_iter()
                .map(|child| (child.key_ref().unwrap_or_default().to_owned(), child))
                .collect();
            let target = col().children(drop_children(children, &from, &on));
            Ok(drop_at_end(target, &from, &on))
        })
        .props(|n| matches!(n, "onDrop" | "from")),
    );
    nodes
}
