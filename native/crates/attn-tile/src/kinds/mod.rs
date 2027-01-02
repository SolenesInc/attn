//! The kinds attn draws, each built once here for both authors: a module screen calls a kind as
//! `ui.<kind>`, and a program's surface names it as `k`.

pub(crate) mod catalog_generated;

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use attn_ui::Tokens;
use attn_ui::blocks::{Apart, Block, Card, Field, Inline, List, Stack};
use attn_ui::system::{
    Button, Check, FieldState, ListRow, LongText, Look, Radius, TextInput, Type, area_box,
    line_box, resizable_text_area, rounded, text_area, tinted_pill, words,
};
use rune::{Color, DragPayload, El, KeyEvent, Tx};
use rune_luau::{Data, HostNode, NodeArgs};

use crate::choice::{self, Choice};
use crate::doors::SharedDoors;
use crate::form::{self, Input};
use crate::nodes::{Editor, each};
use crate::pictures::Shown as MediaShown;
use crate::screen::Screen;
use crate::steps::{self, Act, Move, Verdict};
pub(crate) use catalog_generated as catalog;

/// What one node's event runs, with the event's fields.
pub(crate) type On<S> = Rc<dyn Fn(&mut S, &mut Tx, Vec<(&'static str, Data)>)>;
pub(crate) type Edit<S> = Rc<dyn Fn(&mut S) -> &mut LongText>;
pub(crate) type Hook<S> = Rc<dyn Fn(&mut S)>;
pub(crate) type Pick<S> = Rc<dyn Fn(&mut S, &mut Tx, String)>;
pub(crate) type Step<S> = Rc<dyn Fn(&mut S, &mut Tx, Move)>;
pub(crate) type KeyAction<S> = Rc<dyn Fn(&mut S, &KeyEvent, &mut Tx) -> bool>;

pub(crate) struct ChoiceParts<S> {
    pub(crate) picked: Vec<String>,
    pub(crate) on_pick: Pick<S>,
    pub(crate) on_key: KeyAction<S>,
}

pub(crate) struct StepsParts<S> {
    pub(crate) index: usize,
    pub(crate) labels: Vec<String>,
    pub(crate) verdicts: Vec<Option<Verdict>>,
    pub(crate) on_move: Step<S>,
    pub(crate) on_submit: On<S>,
    pub(crate) on_key: KeyAction<S>,
}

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

    fn count(&self, name: &str) -> Option<usize> {
        let count = match self {
            Props::Luau(args) => args.number(name),
            Props::Data(props) => props.and_then(|p| p.get(name)).and_then(Data::as_f64),
        };
        count.map(|count| count as usize)
    }

    pub(crate) fn list(&self, name: &str) -> Vec<String> {
        let data = match self {
            Props::Luau(args) => args.data(name),
            Props::Data(props) => props.and_then(|p| p.get(name)).cloned(),
        };
        match data {
            Some(Data::List(items)) => items
                .into_iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn rows(&self, name: &str) -> Vec<Vec<String>> {
        let data = match self {
            Props::Luau(args) => args.data(name),
            Props::Data(props) => props.and_then(|p| p.get(name)).cloned(),
        };
        match data {
            Some(Data::List(rows)) => rows
                .into_iter()
                .map(|row| match row {
                    Data::List(cells) => cells
                        .into_iter()
                        .filter_map(|c| c.as_str().map(str::to_owned))
                        .collect(),
                    _ => Vec::new(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// The parts of a field the surface keeps outside its node: the text shown, where the person's
/// edits go, and what leaving it does. Without a place for edits it takes no typing.
pub(crate) struct FieldParts<S> {
    /// What a screen reader calls it.
    pub(crate) name: String,
    /// Why its text was refused.
    pub(crate) refused: Option<String>,
    pub(crate) takes_typing: bool,
    /// Whether it is drawn as the fields of a dialog are.
    pub(crate) in_dialog: bool,
    pub(crate) shown: LongText,
    pub(crate) edit: Option<Edit<S>>,
    pub(crate) changed: Option<Hook<S>>,
    pub(crate) left: Option<Hook<S>>,
}

/// One node to build: its element key, props, built children, and the handler of each of its
/// events. A busy node runs no event until its last one's outcome, and a held
/// one runs none while its dialog's asker checks; `said` is why it was refused.
pub(crate) struct Node<'a, S> {
    pub(crate) key: String,
    pub(crate) props: Props<'a>,
    pub(crate) children: Vec<El>,
    pub(crate) t: Tokens,
    pub(crate) on: &'a dyn Fn(&str) -> Option<On<S>>,
    pub(crate) busy: bool,
    pub(crate) held: bool,
    pub(crate) said: Option<String>,
    pub(crate) field: Option<FieldParts<S>>,
    pub(crate) choice: Option<ChoiceParts<S>>,
    pub(crate) steps: Option<StepsParts<S>>,
    pub(crate) media: Option<MediaShown>,
    pub(crate) doors: &'a SharedDoors,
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
        Some(on) if !busy => el.on_press(move |s: &mut S, tx: &mut Tx| on(s, tx, Vec::new())),
        _ => el,
    }
}

/// The node `kind` names, built over attn's parts.
pub(crate) fn build<S: 'static>(kind: &str, node: Node<S>) -> Result<El, String> {
    let Node {
        t,
        key,
        props,
        children,
        on,
        busy,
        held,
        said,
        field,
        choice,
        steps,
        media,
        doors,
        ..
    } = node;
    let inert = busy || held;
    let el: El = match kind {
        "row" => Inline::spaced(apart(&props))
            .items_start()
            .key(key)
            .children(children),
        "col" => {
            let head = (props.text("head"))
                .map(|head| words(head.to_owned(), Type::Label, t.text_secondary));
            let stack = Stack::spaced(apart(&props))
                .key(key.clone())
                .children(head)
                .children(children);
            let col = if props.flag("well") {
                ListRow::well(format!("{key}.well"), true, &t).child(stack)
            } else {
                stack
            };
            if props.flag("grow") {
                col.grow(1.0).flex_basis(0.0).min_w(0.0)
            } else {
                col
            }
        }
        "card" => {
            let card = Card::new(key).push_all(children).build(&t);
            press(card, on("press"), inert)
        }
        "text" => words(
            props.text("text").unwrap_or_default().to_owned(),
            Type::Body,
            ink(&t, props.text("tone")),
        )
        .wrap()
        .min_w(0.0)
        .shrink()
        .key(key),
        "md" => {
            let source = props.text("text").unwrap_or_default();
            let style = attn_ui::system::note_style(t.text_primary, &t);
            crate::editors::read::<S>(source, style, doors, &t).key(key)
        }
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
            let change = on("change").filter(|_| !inert);
            Check::new(key, props.text("label").unwrap_or_default().to_owned())
                .checked(checked)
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
            let mut button =
                Button::new(props.text("label").unwrap_or_default().to_owned()).look(look);
            if let Some(pressed) = on("press").filter(|_| !inert) {
                button = button.on_press(move |s: &mut S, tx: &mut Tx| pressed(s, tx, Vec::new()));
            }
            let button: El = button.build(&t).into();
            button.key(key)
        }
        "field" => {
            let parts = field.ok_or("a field needs the surface's parts")?;
            let (named, hinted) = (
                parts.name,
                props.text("placeholder").unwrap_or_default().to_owned(),
            );
            let mut input = match (props.count("lines"), parts.edit.clone()) {
                (None | Some(1), _) => Editor::Line(
                    TextInput::new(&parts.shown)
                        .key(key.clone())
                        .label(named)
                        .placeholder(hinted),
                ),
                (Some(lines), edit) => {
                    let area = match edit {
                        Some(edit) => resizable_text_area(&parts.shown, move |s: &mut S| edit(s)),
                        None => text_area(&parts.shown),
                    };
                    Editor::Lines(
                        area.key(key.clone())
                            .rows(lines)
                            .label(named)
                            .placeholder(hinted),
                    )
                }
            };
            if let Some(edit) = parts.edit {
                if let Editor::Line(line) = input {
                    let typing = edit.clone();
                    input = Editor::Line(line.on_edit(move |s: &mut S| &mut **typing(s)));
                }
                if let Some(submit) = on("submit").filter(|_| !inert) {
                    input = each!(input, e => e.on_submit(move |s: &mut S, tx: &mut Tx| {
                        let text = edit(s).text.clone();
                        submit(s, tx, vec![("text", Data::from(text))]);
                    }));
                }
            }
            if let Some(changed) = parts.changed {
                input = each!(input, e => e.on_change(move |s: &mut S, _: &mut Tx| changed(s)));
            }
            if let Some(left) = parts.left {
                input = each!(input, e => e.on_focus_change(
                    move |s: &mut S, focused: bool, _: &mut Tx| {
                        if !focused {
                            left(s);
                        }
                    },
                ));
            }
            let state = match parts.takes_typing {
                true => FieldState::failed_if(parts.refused.is_some()),
                false => FieldState::Disabled,
            };
            let field: El = match input {
                Editor::Line(line) => line_box(line, state, &t).into(),
                Editor::Lines(lines) => area_box(lines, state, &t).into(),
            };
            let [label, hint] =
                ["label", "hint"].map(|name| props.text(name).filter(|text| !text.is_empty()));
            let note = |part: &str, text: String, color| {
                words(text, Type::Small, color)
                    .key(format!("{key}.{part}"))
                    .wrap()
            };
            match (parts.in_dialog, label) {
                (true, Some(label)) => {
                    let drawn = Field::new(key, label.to_owned())
                        .control(field)
                        .error(parts.refused);
                    match hint {
                        Some(hint) => drawn.hint(hint.to_owned()),
                        None => drawn,
                    }
                    .el(&t)
                    .w_full()
                }
                _ => Stack::tight()
                    .w_full()
                    .key(format!("{key}.field"))
                    .children(
                        label.map(|label| words(label.to_owned(), Type::Label, t.text_secondary)),
                    )
                    .child(field)
                    .children(
                        parts.refused.map(|why| {
                            note("error", why.clone(), t.error).role("alert").label(why)
                        }),
                    )
                    .children(hint.map(|hint| note("hint", hint.to_owned(), t.text_tertiary))),
            }
        }
        "form" => {
            let mut stack = Stack::spaced(apart(&props))
                .key(key.clone())
                .children(children);
            if let Some(submit_label) = props.text("submit").filter(|s| !s.is_empty()) {
                let mut btn = Button::new(submit_label.to_owned()).look(Look::Primary);
                if let Some(submit) = on("submit").filter(|_| !inert) {
                    btn = btn.on_press(move |s: &mut S, tx: &mut Tx| submit(s, tx, Vec::new()));
                }
                let submit_el: El = btn.build(&t).into();
                stack = stack.child(
                    Inline::spaced(Apart::Small).child(submit_el.key(format!("{key}.submit"))),
                );
            }
            stack
        }
        "choice" => {
            let options = props.list("options");
            let multiple = props.flag("multiple");
            let recommended = props.text("recommended").map(str::to_owned);
            let picked = choice
                .as_ref()
                .map(|c| c.picked.clone())
                .unwrap_or_else(|| {
                    props
                        .text("value")
                        .map(|v| vec![v.to_owned()])
                        .unwrap_or_default()
                });
            let on_pick = choice.as_ref().map(|c| c.on_pick.clone());
            let mut stack = Stack::tight().key(key.clone());
            if let Some(label) = props.text("label").filter(|l| !l.is_empty()) {
                stack = stack.child(words(label.to_owned(), Type::Label, t.text_secondary));
            }
            for (i, opt) in options.iter().enumerate() {
                let is_picked = picked.iter().any(|p| p == opt);
                let mark = match (multiple, is_picked) {
                    (true, true) => "[x]",
                    (true, false) => "[ ]",
                    (false, true) => "●",
                    (false, false) => "○",
                };
                let mut row = rounded(
                    Inline::spaced(Apart::Small)
                        .key(format!("{key}.opt.{i}"))
                        .role(if multiple { "checkbox" } else { "radio" })
                        .label(opt.clone())
                        .child(words(
                            format!("{}. {mark}", i + 1),
                            Type::Small,
                            if is_picked {
                                t.primary
                            } else {
                                t.text_tertiary
                            },
                        ))
                        .child(
                            words(opt.clone(), Type::Body, t.text_primary)
                                .wrap()
                                .min_w(0.0)
                                .shrink(),
                        ),
                    Radius::Control,
                );
                if recommended.as_deref() == Some(opt.as_str()) {
                    row = row.child(tinted_pill(
                        format!("{key}.rec.{i}"),
                        "Recommended".to_owned(),
                        t.accent,
                        &t,
                    ));
                }
                if is_picked {
                    row = row.fill(t.bg_selected).checked(true);
                }
                if let Some(pick) = on_pick.clone().filter(|_| !inert) {
                    let value = opt.clone();
                    row = row.on_press(move |s: &mut S, tx: &mut Tx| pick(s, tx, value.clone()));
                }
                stack = stack.child(row);
            }
            if let Some(on_key) = choice.map(|c| c.on_key).filter(|_| !inert) {
                stack
                    .focusable(true)
                    .on_key(move |s: &mut S, k: &KeyEvent, tx: &mut Tx| on_key(s, k, tx))
            } else {
                stack
            }
        }
        "steps" => {
            let total = children.len();
            let parts = steps.ok_or("steps need the person's place in them")?;
            let on_move = parts.on_move;
            let moves = |to: Move| {
                let on_move = on_move.clone();
                move |s: &mut S, tx: &mut Tx| on_move(s, tx, to)
            };
            let idx = parts.index.min(total);
            let at_summary = idx >= total;
            let header_text = if at_summary {
                format!(
                    "Summary — {total} item{}",
                    if total == 1 { "" } else { "s" }
                )
            } else {
                format!("Item {} of {total}", idx + 1)
            };
            let mut dots = Inline::spaced(Apart::Small);
            for i in 0..total {
                let verdict = parts.verdicts.get(i).copied().flatten();
                let color = if i == idx {
                    t.primary
                } else if verdict == Some(Verdict::Kept) {
                    t.success
                } else if verdict == Some(Verdict::Skipped) {
                    t.text_muted
                } else {
                    t.text_tertiary
                };
                let pill = tinted_pill(format!("{key}.dot.{i}"), format!("{}", i + 1), color, &t)
                    .on_press(moves(Move::To(i)));
                dots = dots.child(pill);
            }
            let header = Inline::spaced(Apart::Normal)
                .child(words(header_text, Type::Label, t.text_secondary))
                .child(dots);

            let body: El = if at_summary {
                let mut summary = Stack::tight();
                for (i, label) in parts.labels.iter().enumerate() {
                    let verdict = parts.verdicts.get(i).copied().flatten();
                    let ink = match verdict {
                        Some(Verdict::Kept) => t.success,
                        Some(Verdict::Skipped) => t.text_muted,
                        None => t.text_tertiary,
                    };
                    let row = Inline::spaced(Apart::Small)
                        .key(format!("{key}.sum.{i}"))
                        .child(words(
                            format!("{}. {label}", i + 1),
                            Type::Body,
                            t.text_primary,
                        ))
                        .child(tinted_pill(
                            format!("{key}.v.{i}"),
                            steps::word(verdict).to_owned(),
                            ink,
                            &t,
                        ))
                        .on_press(moves(Move::To(i)));
                    summary = summary.child(row);
                }
                Card::new(format!("{key}.summary")).push(summary).build(&t)
            } else {
                children.into_iter().nth(idx).unwrap_or_else(rune::el)
            };

            let mut back_btn = Button::new("Back".to_owned()).look(Look::Quiet);
            if idx > 0 && !inert {
                back_btn = back_btn.on_press(moves(Move::Back));
            }
            let footer = if at_summary {
                let submit_label = props.text("submit").unwrap_or("Send answers").to_owned();
                let submit_on = parts.on_submit.clone();
                let mut send_btn = Button::new(submit_label).look(Look::Primary);
                if !inert {
                    send_btn = send_btn
                        .on_press(move |s: &mut S, tx: &mut Tx| submit_on(s, tx, Vec::new()));
                }
                let back_el: El = back_btn.build(&t).into();
                let send_el: El = send_btn.build(&t).into();
                Inline::spaced(Apart::Small)
                    .child(back_el.key(format!("{key}.back")))
                    .child(send_el.key(format!("{key}.send")))
            } else {
                let mut skip_btn = Button::new("Skip".to_owned()).look(Look::Quiet);
                let mut next_btn = Button::new(
                    if idx + 1 == total {
                        "Review & send"
                    } else {
                        "Keep & next"
                    }
                    .to_owned(),
                )
                .look(Look::Primary);
                if !inert {
                    skip_btn = skip_btn.on_press(moves(Move::Decide(Verdict::Skipped)));
                    next_btn = next_btn.on_press(moves(Move::Decide(Verdict::Kept)));
                }
                let back_el: El = back_btn.build(&t).into();
                let skip_el: El = skip_btn.build(&t).into();
                let next_el: El = next_btn.build(&t).into();
                Inline::spaced(Apart::Small)
                    .child(back_el.key(format!("{key}.back")))
                    .child(skip_el.key(format!("{key}.skip")))
                    .child(next_el.key(format!("{key}.next")))
            };

            let on_key = parts.on_key;
            Stack::spaced(Apart::Normal)
                .key(key)
                .child(header)
                .child(body)
                .child(footer)
                .focusable(true)
                .on_key(move |s: &mut S, k: &KeyEvent, tx: &mut Tx| on_key(s, k, tx))
        }
        "facts" => {
            let mut stack = Stack::tight().key(key);
            for (i, row) in props.rows("rows").into_iter().enumerate() {
                let label = row.first().cloned().unwrap_or_default();
                let value = row.get(1).cloned().unwrap_or_default();
                stack = stack.child(
                    Inline::spaced(Apart::Normal)
                        .key(format!("fact.{i}"))
                        .child(words(label, Type::Small, t.text_tertiary).min_w(110.0))
                        .child(
                            words(value, Type::Body, t.text_primary)
                                .wrap()
                                .min_w(0.0)
                                .shrink(),
                        ),
                );
            }
            stack
        }
        "items" => {
            let list = List::new(
                key.clone(),
                props.text("label").unwrap_or_default().to_owned(),
            )
            .card();
            let rows = props.rows("rows").into_iter().enumerate();
            rows.fold(list, |list, (i, row)| {
                let key = format!("{key}.item.{i}");
                let said = row[..row.len().min(2)].join(" · ");
                let mut row = row.into_iter();
                let title = row.next().unwrap_or_default();
                let detail = row.next().map(|detail| {
                    let words = words(detail, Type::Small, t.text_tertiary).wrap();
                    Block::custom(format!("{key}.detail"), words.a11y_hidden())
                });
                let item = ListRow::new(key, said).still().wrap().title(title);
                list.row_with(item, detail.into_iter().collect())
            })
            .el(&t)
        }
        "table" => {
            let mut stack = Stack::tight().key(key.clone());
            if let Some(caption) = props.text("caption").filter(|c| !c.is_empty()) {
                stack = stack.child(words(caption.to_owned(), Type::Label, t.text_secondary));
            }
            let head = props.list("head");
            if !head.is_empty() {
                let mut hrow =
                    Inline::spaced(Apart::Normal).border_sides([0.0, 0.0, 1.0, 0.0], t.border);
                for cell in &head {
                    hrow = hrow.child(
                        words(cell.clone(), Type::Label, t.text_secondary)
                            .grow(1.0)
                            .flex_basis(0.0)
                            .min_w(0.0),
                    );
                }
                stack = stack.child(hrow);
            }
            let cols = head.len();
            for (r, row) in props.rows("rows").into_iter().enumerate() {
                let mut drow = Inline::spaced(Apart::Normal)
                    .key(format!("{key}.r.{r}"))
                    .border_sides([0.0, 0.0, 1.0, 0.0], t.border_subtle);
                let count = cols.max(row.len());
                for c in 0..count {
                    let cell = row.get(c).cloned().unwrap_or_default();
                    drow = drow.child(
                        words(cell, Type::Body, t.text_primary)
                            .wrap()
                            .grow(1.0)
                            .flex_basis(0.0)
                            .min_w(0.0),
                    );
                }
                stack = stack.child(drow);
            }
            stack
        }
        "media" => {
            let src = props.text("src").unwrap_or_default();
            let alt = props.text("alt").filter(|a| !a.is_empty()).unwrap_or(src);
            let is_audio = is_audio_src(src);
            let main: El = if is_audio {
                Card::new(format!("{key}.audio"))
                    .push(
                        Inline::spaced(Apart::Small)
                            .child(tinted_pill(
                                format!("{key}.kind"),
                                "Audio".to_owned(),
                                t.accent,
                                &t,
                            ))
                            .child(words(alt.to_owned(), Type::Body, t.text_primary).wrap()),
                    )
                    .build(&t)
            } else {
                let frame = rounded(
                    rune::el()
                        .w(MEDIA_WIDTH)
                        .h(200.0)
                        .role("image")
                        .label(alt.to_owned()),
                    Radius::Control,
                );
                match media {
                    Some(MediaShown::Image(image)) => {
                        frame.pixels_fit(image.pixels(), rune::SurfaceFit::Fit)
                    }
                    Some(MediaShown::Coming) => frame.fill(t.bg_tile).center().child(words(
                        "Loading…".to_owned(),
                        Type::Small,
                        t.text_muted,
                    )),
                    _ => frame.fill(t.bg_tile).center().child(words(
                        alt.to_owned(),
                        Type::Small,
                        t.text_muted,
                    )),
                }
            };
            match props.text("caption").filter(|c| !c.is_empty()) {
                Some(caption) => Stack::tight()
                    .key(key)
                    .child(main)
                    .child(words(caption.to_owned(), Type::Small, t.text_tertiary).wrap()),
                None => main.key(key),
            }
        }
        other => return Err(format!("no kind \"{other}\"")),
    };
    let el = if busy {
        el.opacity(0.6).on_press(|_: &mut S, _: &mut Tx| {})
    } else if held && matches!(kind, "check" | "choice") {
        el.opacity(0.6)
    } else {
        el
    };
    Ok(match said {
        Some(said) => Stack::tight()
            .child(el)
            .child(words(said, Type::Small, t.error).wrap()),
        None => el,
    })
}

/// A node that takes the keyboard when pressed or tabbed to, and runs the action each of its
/// bound keys names, with the key's name.
pub(crate) fn keyed<S: 'static>(el: El, on_key: KeyAction<S>) -> El {
    el.focusable(true)
        .on_key(move |s: &mut S, k: &KeyEvent, tx: &mut Tx| on_key(s, k, tx))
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

/// `on`, hearing as `values` what each of a form's `inputs` holds when it runs.
fn with_values<S: 'static>(
    on: On<S>,
    inputs: Rc<Vec<Input>>,
    doors: SharedDoors,
    screen: Rc<Screen>,
) -> On<S> {
    Rc::new(move |s: &mut S, tx: &mut Tx, mut fields| {
        let values = form::values(&inputs, &doors.borrow().fields, &screen.picks());
        fields.push(("values", values));
        on(s, tx, fields);
    })
}

/// Picks `option` in `choice` on `screen`: the pick stays, then the script's `onChange` hears it.
fn pick<S: 'static>(
    choice: &Choice,
    option: String,
    (screen, doors): (&Screen, &SharedDoors),
    s: &mut S,
    tx: &mut Tx,
) {
    let picked = choice::after(screen.picks().of(choice), option, choice.multiple);
    screen.pick(&choice.key, picked.clone());
    let change = doors.borrow().changes.get(&choice.key).cloned();
    if let Some(change) = change {
        change.run(s, tx, choice::change(picked, choice.multiple));
    }
}

/// `choice` as the person's picks on `screen` have it.
fn picking<S: 'static>(choice: Choice, screen: &Rc<Screen>, doors: &SharedDoors) -> ChoiceParts<S> {
    let picked = screen.picks().of(&choice);
    let options = choice.options.clone();
    let on_pick: Pick<S> = {
        let (screen, doors) = (screen.clone(), doors.clone());
        Rc::new(move |s: &mut S, tx: &mut Tx, option| {
            pick(&choice, option, (&screen, &doors), s, tx);
        })
    };
    let pick = on_pick.clone();
    ChoiceParts {
        picked,
        on_pick,
        on_key: Rc::new(move |s: &mut S, k: &KeyEvent, tx: &mut Tx| {
            let option = choice::by_digit(&options, k);
            option.map(|option| pick(s, tx, option)).is_some()
        }),
    }
}

/// A child of a script's `ui.steps`: the key the script gave it, what the summary calls it, the
/// inputs in it, and those among them that a key reaches.
struct Item {
    label: String,
    inputs: Vec<Input>,
    field: Option<String>,
    choice: Option<Choice>,
}

/// The `children` of a script's `ui.steps`, and the key of each, which `lead` leads on its element.
fn items(children: &[El], lead: &str) -> Result<(Vec<String>, Vec<Item>), String> {
    let mut keys: Vec<String> = Vec::with_capacity(children.len());
    let mut items = Vec::with_capacity(children.len());
    for child in children {
        let key = (child.key_ref()).ok_or("each child needs a key of its own")?;
        let key = key.strip_prefix(lead).unwrap_or(key).to_owned();
        if keys.contains(&key) {
            return Err(format!("two children have the key {key:?}"));
        }
        let drawn = form::drawn(child);
        items.push(Item {
            label: child.label_ref().unwrap_or(&key).to_owned(),
            inputs: form::inputs(std::iter::once(child)),
            field: drawn.iter().find_map(|input| match input {
                Input::Field { key } => Some(key.clone()),
                _ => None,
            }),
            choice: drawn.iter().find_map(|input| match input {
                Input::Choice(choice) => Some(choice.clone()),
                _ => None,
            }),
        });
        keys.push(key);
    }
    Ok((keys, items))
}

/// The `ui.steps` keyed `key` as the person went through its `items` on `screen`.
fn stepping<S: 'static>(
    key: String,
    (keys, items): (Vec<String>, Vec<Item>),
    submit: Option<On<S>>,
    screen: &Rc<Screen>,
    doors: &SharedDoors,
) -> StepsParts<S> {
    let progress = screen.progress(&key, &keys);
    let labels = items.iter().map(|item| item.label.clone()).collect();
    let (keys, items) = (Rc::new(keys), Rc::new(items));
    let on_move: Step<S> = {
        let (screen, key, keys) = (screen.clone(), key.clone(), keys.clone());
        Rc::new(move |_: &mut S, _: &mut Tx, to| screen.step(&key, to, &keys))
    };
    let on_submit: On<S> = {
        let (screen, doors) = (screen.clone(), doors.clone());
        let (key, keys, items) = (key.clone(), keys.clone(), items.clone());
        Rc::new(move |s: &mut S, tx: &mut Tx, _| {
            let Some(submit) = &submit else { return };
            let holds =
                |inputs: &[Input]| form::values(inputs, &doors.borrow().fields, &screen.picks());
            let under = |key: &str| {
                let item = keys.iter().position(|one| one == key);
                holds(item.map_or(&[], |at| &items[at].inputs))
            };
            let answers = screen.progress(&key, &keys).answers(&keys, under);
            let inputs: Vec<Input> = (items.iter())
                .flat_map(|item| item.inputs.iter().cloned())
                .collect();
            submit(s, tx, vec![("items", answers), ("values", holds(&inputs))]);
        })
    };
    let on_key: KeyAction<S> = {
        let (screen, doors, keys) = (screen.clone(), doors.clone(), keys.clone());
        let (moves, submits) = (on_move.clone(), on_submit.clone());
        Rc::new(move |s: &mut S, k: &KeyEvent, tx: &mut Tx| {
            let at = screen.progress(&key, &keys).index(&keys);
            let item = items.get(at);
            match steps::act(k, item.is_none()) {
                None => return false,
                Some(Act::Go(to)) => moves(s, tx, to),
                Some(Act::Submit) => submits(s, tx, Vec::new()),
                Some(Act::Edit) => {
                    let Some(field) = item.and_then(|item| item.field.as_ref()) else {
                        return false;
                    };
                    let field = doors.borrow().part(field);
                    (doors.borrow_mut()).ask_keyboard(
                        field,
                        false,
                        rune_luau::input_tag::current().is_some(),
                    );
                    crate::host::flush_doors_focus(&doors, &screen, tx);
                }
                Some(Act::Pick) => {
                    let choice = item.and_then(|item| item.choice.as_ref());
                    let Some((choice, option)) = choice
                        .and_then(|choice| Some((choice, choice::by_digit(&choice.options, k)?)))
                    else {
                        return false;
                    };
                    pick(choice, option, (&screen, &doors), s, tx);
                }
            }
            true
        })
    };
    StepsParts {
        index: progress.index(&keys),
        labels,
        verdicts: keys.iter().map(|key| progress.verdict(key)).collect(),
        on_move,
        on_submit,
        on_key,
    }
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
pub(crate) fn nodes<S: 'static>(doors: &SharedDoors, screen: &Rc<Screen>) -> Vec<HostNode> {
    catalog::KINDS
        .iter()
        .filter(|spec| !spec.rune)
        .map(|spec| {
            let (doors, screen) = (doors.clone(), screen.clone());
            HostNode::new(spec.name, move |args| {
                let children = std::mem::take(&mut args.children);
                let args = &*args;
                let key = args.string("key").unwrap_or(spec.name).to_owned();
                let submits = (spec.name == "form").then(|| Rc::new(form::inputs(children.iter())));
                let on = |event: &str| {
                    let on = luau_on::<S>(args, event)?;
                    Some(match &submits {
                        Some(inputs) if event == "submit" => {
                            with_values(on, inputs.clone(), doors.clone(), screen.clone())
                        }
                        _ => on,
                    })
                };
                let media = (args.string("src"))
                    .filter(|_| spec.name == "media")
                    .and_then(|src| media_shown(&screen, src));
                let steps = match spec.name {
                    "steps" => {
                        let gone_through = items(&children, &doors.borrow().lead)?;
                        let steps =
                            stepping(key.clone(), gone_through, on("submit"), &screen, &doors);
                        let shown = steps.index;
                        let hidden = (children.iter().enumerate()).filter(|(at, _)| *at != shown);
                        let hidden: Vec<&El> = hidden.map(|(_, child)| child).collect();
                        let undrawn = form::undrawn(&hidden);
                        doors.borrow_mut().leave_out(&hidden);
                        Some((steps, undrawn))
                    }
                    _ => None,
                };
                let choice = (spec.name == "choice").then(|| {
                    let props = Props::Luau(args);
                    Choice {
                        key: key.clone(),
                        options: props.list("options"),
                        multiple: props.flag("multiple"),
                        value: props.text("value").map(str::to_owned),
                    }
                });
                if let Some(choice) = &choice {
                    let change = args.press_later("onChange");
                    doors.borrow_mut().hear_changes(&choice.key, change);
                }
                let drawn_as = match &choice {
                    None if steps.is_none() => key,
                    _ => doors.borrow_mut().own_keys(&key),
                };
                let (steps, undrawn) = steps.unzip();
                let el = build::<S>(
                    spec.name,
                    Node {
                        key: drawn_as,
                        props: Props::Luau(args),
                        children,
                        t: doors.borrow().tokens(args.dark()),
                        on: &on,
                        busy: false,
                        held: false,
                        said: None,
                        field: None,
                        choice: (choice.clone()).map(|choice| picking(choice, &screen, &doors)),
                        steps,
                        media,
                        doors: &doors,
                    },
                )?;
                if let Some(undrawn) = undrawn {
                    return Ok(undrawn.mark(el));
                }
                Ok(match (choice, args.string("key")) {
                    (Some(choice), _) => Input::Choice(choice).mark(el),
                    (None, Some(key)) if spec.name == "check" => Input::Check {
                        key: key.to_owned(),
                        checked: args.flag("checked"),
                    }
                    .mark(el),
                    _ => el,
                })
            })
            .props(known(spec))
        })
        .collect()
}

pub(crate) const MEDIA_WIDTH: f32 = 320.0;

/// What a media node shows for the picture `src`, which the drawing running now records that it
/// shows. `None` for a sound, which draws as a label.
pub(crate) fn media_shown(screen: &Screen, src: &str) -> Option<MediaShown> {
    let picture = !src.is_empty() && !is_audio_src(src);
    picture.then(|| screen.picture(src, MEDIA_WIDTH))
}

fn is_audio_src(src: &str) -> bool {
    let lower = src.to_ascii_lowercase();
    [".mp3", ".wav", ".ogg", ".flac", ".m4a", ".aac"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}
