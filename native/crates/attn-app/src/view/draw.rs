//! Each part's draw function. A draw function reads its part and its doors, and nothing else.

use attn_protocol::{ViewCommandCall, ViewPart, ViewPartEach, ViewProblem, ViewTemplatePiece};
use attn_ui::Tokens;
use attn_ui::blocks::{
    Audio, Block, Card, Chart, DataTable, Facts, Inline, Notice, Playing, Reader, Standing,
};
use attn_ui::system::{
    Button, Check, Choice, DotShape, DotSize, FieldState, GroupHead, IconButton, IconSize, ListRow,
    Look, Reveal, Size, Tone, Type, answers, area_box, checks, count_chip, dot, glyph, icon_button,
    keys_hint, line_box, tag, words,
};
use rune::{El, Key, KeyEvent, Tx, col, row};
use rune_kit::TextArea;
use serde_json::Value;

use super::commands::{Commands, Phase};
use super::values::Scope;
use super::{Doors, not_yet, parts};

/// The problem a part has, in its place.
pub(crate) fn problem(key: &str, problem: &ViewProblem, t: &Tokens) -> Block {
    Notice::error(
        format!("{key}.problem"),
        match problem.line {
            0 => format!("{} {}", problem.text, problem.fix),
            line => format!("Line {line}: {} {}", problem.text, problem.fix),
        },
    )
    .build(t)
}

pub(crate) fn notice(key: &str, said: &str, t: &Tokens) -> Block {
    Notice::warn(format!("{key}.notice"), said.to_owned()).build(t)
}

/// A heading the view wrote: its level, one for `#`, and its words.
#[derive(Clone)]
pub(crate) struct Heading {
    pub(crate) level: usize,
    pub(crate) words: String,
}

fn heading(line: &str) -> Option<Heading> {
    let words = line.trim_start_matches('#');
    (line.starts_with('#') && words.starts_with(' ')).then(|| Heading {
        level: line.len() - words.len(),
        words: words.trim().to_owned(),
    })
}

/// `text` without its last line, and that line's heading, when the last line is a heading.
pub(crate) fn last_heading(text: &str) -> Option<(String, Heading)> {
    let trimmed = text.trim_end();
    let (above, last) = trimmed.rsplit_once('\n').unwrap_or(("", trimmed));
    heading(last).map(|heading| (above.to_owned(), heading))
}

/// An item of a `foldable` each that opens with a heading: the heading, the key the item's fold
/// is kept under, and the item's blocks with the heading taken out of its first prose.
pub(crate) struct Folding {
    pub(crate) heading: Heading,
    pub(crate) key: String,
    pub(crate) blocks: Vec<ViewPart>,
}

/// The fold of the item of `each`, keyed `each_key`, whose values are `scope` and whose row is
/// `row`: keyed by its row, so it stays with the item when the items change order.
pub(crate) fn folding(
    each: &ViewPartEach,
    each_key: &str,
    scope: &Scope<'_>,
    row: &str,
) -> Option<Folding> {
    if each.foldable != Some(true) {
        return None;
    }
    let (first, rest) = each.blocks.split_first()?;
    let prose = first
        .markdown
        .as_ref()
        .filter(|_| first.problem.is_none())?;
    let text = scope.text(&prose.text);
    let trimmed = text.trim_start();
    let (line, under) = trimmed.split_once('\n').unwrap_or((trimmed, ""));
    let heading = heading(line.trim_end())?;
    let mut opening = first.clone();
    let under = under.trim();
    opening.markdown = Some(attn_protocol::ViewPartMarkdown {
        text: (!under.is_empty())
            .then(|| ViewTemplatePiece {
                text: Some(under.to_owned()),
                ..ViewTemplatePiece::default()
            })
            .into_iter()
            .collect(),
    });
    Some(Folding {
        heading,
        key: format!("{each_key}.item.{row}"),
        blocks: std::iter::once(opening)
            .chain(rest.iter().cloned())
            .collect(),
    })
}

/// The head `heading` draws as above what it heads: a section's up to level two, a group's
/// below that.
fn head(key: &str, heading: &Heading, t: &Tokens) -> GroupHead {
    let head = GroupHead::new(key.to_owned(), heading.words.clone());
    match heading.level {
        ..=2 => head.section(heading.words.clone()).heading(),
        _ => head.name_el(words(heading.words.clone(), Type::Name, t.text_primary)),
    }
}

/// Markdown `text`, read as the view's document reads it.
pub(crate) fn prose(text: &str, doors: &Doors<'_>) -> Block {
    Block::custom(doors.room.key.clone(), reading(text, doors))
}

/// The side of a picture drawn as a heading's mark, as Home draws attn's logo.
const MARK_SIDE: f32 = 64.0;

/// The picture `file` as the mark of the heading that opens `text`, beside it and what
/// follows it.
pub(crate) fn marked(label: &str, file: &str, text: &str, doors: &Doors<'_>) -> Block {
    let room = &doors.room;
    let shown =
        (room.document.picture(file)).and_then(|path| room.pictures.get(&path).cloned().flatten());
    let mark = rune::el()
        .key(format!("{}.mark", room.key))
        .role("image")
        .label(label.to_owned())
        .size(MARK_SIDE, MARK_SIDE);
    let mark = match shown {
        Some(image) => mark.pixels(image.pixels()),
        None => mark,
    };
    Block::custom(
        room.key.clone(),
        Inline::loose()
            .w_full()
            .items_center()
            .child(mark)
            .child(reading(text, doors).grow(1.0).min_w(0.0)),
    )
}

fn reading(text: &str, doors: &Doors<'_>) -> El {
    let room = &doors.room;
    let reading = crate::markdown::reader(
        text,
        crate::markdown::Document {
            view: room.key.clone(),
            ..room.document.clone()
        },
        room.pictures.clone(),
        Default::default(),
        None,
        attn_ui::system::laid_out(
            crate::markdown::look(room.t),
            Some(crate::markdown::PROSE_MEASURE),
            None,
        ),
        room.t,
    );
    col()
        .key(format!("{}.prose", room.key))
        .w_full()
        .max_w(crate::markdown::PROSE_MEASURE)
        .child(reading)
}

pub(crate) fn markdown(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let text = part
        .markdown
        .as_ref()
        .map_or_else(String::new, |p| doors.values.text(&p.text));
    prose(&text, doors)
}

/// Whether `file` is a sound, which a view plays rather than shows.
pub(super) fn sounds(file: &str) -> bool {
    let ext = file.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "wav" | "mp3" | "m4a" | "aac" | "aif" | "aiff" | "flac" | "ogg" | "opus"
    )
}

fn picture(label: &[ViewTemplatePiece], file: &[ViewTemplatePiece], doors: &Doors<'_>) -> Block {
    let (label, file) = (doors.values.text(label), doors.values.text(file));
    if sounds(&file) {
        return audio(label, &file, doors);
    }
    prose(&format!("![{label}]({file})"), doors)
}

/// A clip's player, which plays it from its file, wherever the view's file is.
fn audio(label: String, file: &str, doors: &Doors<'_>) -> Block {
    let room = &doors.room;
    let label = match label.trim() {
        "" => file.rsplit('/').next().unwrap_or(file).to_owned(),
        _ => label,
    };
    let player = Audio::new(room.key.clone(), label).highlighted(doors.tile.highlighted(&room.key));
    let player = match room.heard.clip(&room.document.path, file) {
        Some(clip) => {
            let (playing, at, length) = room.heard.of(&clip);
            player
                .playing(playing)
                .time(at, length)
                .on_toggle(room.heard.toggle(clip))
        }
        None => player.playing(Playing::Unplayable(format!("{file} is not a file"))),
    };
    player.build(room.t)
}

pub(crate) fn media(part: &ViewPart, doors: &Doors<'_>) -> Block {
    match &part.media {
        Some(media) => picture(&media.label, &media.file, doors),
        None => Block::custom(doors.room.key.clone(), col()),
    }
}

pub(crate) fn tasks(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let lines: Vec<String> = (part.tasks.iter().flat_map(|p| &p.tasks))
        .map(|task| {
            format!(
                "- [{}] {}",
                if task.checked { "x" } else { " " },
                doors.values.text(&task.text)
            )
        })
        .collect();
    prose(&lines.join("\n"), doors)
}

/// A question's text field: its key under the question's.
pub(crate) fn field_key(question: &str) -> String {
    format!("{question}.text")
}

pub(crate) fn question(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let (key, t) = (&doors.room.key, doors.room.t);
    let (name, asked, many) = match (
        &part.question,
        &part.question_multi,
        &part.question_text,
        &part.question_file,
    ) {
        (Some(q), ..) => (&q.name, &q.question, false),
        (_, Some(q), ..) => (&q.name, &q.question, true),
        (_, _, Some(q), _) => (&q.name, &q.question, false),
        (.., Some(q)) => (&q.name, &q.question, false),
        _ => return Block::custom(key.clone(), col()),
    };
    let prompt = doors.values.text(&[attn_protocol::ViewTemplatePiece {
        text: Some(asked.prompt.clone()),
        ..Default::default()
    }]);
    let shown = match (&part.question_text, &part.question_file) {
        (Some(text), _) => written(name, &prompt, text.value.as_ref(), doors),
        (_, Some(_)) => chosen_file(name, doors),
        _ => choices(name, &prompt, asked, many, doors),
    };
    let heading = words(prompt.clone(), Type::Name, t.text_primary).key(format!("{key}.prompt"));
    Block::custom(
        format!("{key}.slot"),
        col()
            .key(key.clone())
            .role("group")
            .label(prompt)
            .w_full()
            .child(
                attn_ui::blocks::Stack::tight()
                    .w_full()
                    .child(heading)
                    .child(shown),
            ),
    )
}

fn choices(
    name: &str,
    prompt: &str,
    asked: &attn_protocol::AskQuestion,
    many: bool,
    doors: &Doors<'_>,
) -> El {
    let (key, t) = (&doors.room.key, doors.room.t);
    let active = doors.tile.reaches(key);
    let picked = doors.answers.picked(name);
    let n = asked.choices.len();
    let options = asked.choices.iter().enumerate().map(|(i, choice)| {
        let mut shown = Choice::new(format!("{key}.choice.{i}"), choice.label.clone())
            .many(many)
            .chosen(picked.contains(&choice.label))
            .selectable(true);
        if let Some(note) = choice.description.as_deref().filter(|d| !d.is_empty()) {
            shown = shown.note(note.to_owned());
        }
        if i < 9 {
            let cap = attn_ui::keycap::Keys::ledged(&[(i + 1).to_string()])
                .build(t)
                .a11y_hidden();
            shown = shown.trailing(if active { cap } else { cap.opacity(0.0) });
        }
        El::from(shown.build((i, n), t, doors.answers.pick(name, &choice.label, many)))
    });
    let group = if many {
        checks(format!("{key}.choices"), prompt)
    } else {
        answers(format!("{key}.choices"), prompt)
    };
    group.children(options)
}

fn written(
    name: &str,
    prompt: &str,
    value: Option<&Vec<ViewTemplatePiece>>,
    doors: &Doors<'_>,
) -> El {
    let (key, t) = (&doors.room.key, doors.room.t);
    let value = value.map(|v| doors.values.text(v));
    let starting = value.clone().unwrap_or_default();
    let edit = doors
        .answers
        .written(name)
        .unwrap_or_else(|| rune::TextEdit::new(&starting));
    let field = field_key(key);
    let area = TextArea::new(&edit)
        .key(field.clone())
        .label(prompt.to_owned())
        .placeholder("Your answer…".to_owned())
        .auto_grow(2, 12)
        .on_edit(doors.answers.writes(name, &field, &edit.text, value))
        .on_blur(doors.answers.wrote(name))
        .on_key(question_field_key);
    area_box(area, FieldState::Ready, t).into()
}

/// A question-file's button, which chooses the file, and the file the home keeps or the one
/// still uploading.
fn chosen_file(name: &str, doors: &Doors<'_>) -> El {
    let (key, t) = (&doors.room.key, doors.room.t);
    let kept = doors.answers.files(name);
    let (said, tone) = match doors.answers.choosing(name) {
        Some(chosen) => match &chosen.failed {
            Some(why) => (format!("Cannot attach {}: {why}", chosen.name), t.warning),
            None => (format!("Uploading {}…", chosen.name), t.text_secondary),
        },
        None if kept.is_empty() => ("No file chosen".to_owned(), t.text_secondary),
        None => {
            let names: Vec<&str> = kept.iter().map(|f| f.name.as_str()).collect();
            (names.join(", "), t.text_primary)
        }
    };
    let label = if kept.is_empty() {
        "Choose a file…"
    } else {
        "Choose another file…"
    };
    let button = Button::new(label)
        .size(Size::Compact)
        .on_press_tx(doors.answers.choose(name))
        .build(t);
    let removable = !kept.is_empty() || doors.answers.choosing(name).is_some();
    let remove = removable.then(|| {
        let button = Button::new("Remove")
            .look(Look::Quiet)
            .size(Size::Compact)
            .on_press_tx(doors.answers.remove(name))
            .build(t);
        El::from(button).key(format!("{key}.remove"))
    });
    let active = doors.tile.reaches(key);
    let choose_key = if doors.tile.highlighted(key) {
        "↩"
    } else {
        "f"
    };
    let hint = active.then(|| match removable {
        true => keys_hint([choose_key, "⌫"], "choose · remove", t),
        false => keys_hint([choose_key], "chooses", t),
    });
    Inline::loose()
        .w_full()
        .child(El::from(button).key(format!("{key}.choose")))
        .children(hint)
        .child(
            words(said, Type::Small, tone)
                .key(format!("{key}.file"))
                .grow(1.0),
        )
        .children(remove)
}

/// Escape leaves a view's text field, which keeps what was written.
fn leave_field(_: &mut crate::State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key != Key::Escape {
        return false;
    }
    tx.blur();
    true
}

/// Escape leaves a question-text field keeping what was written, and ⌘↩ / Ctrl+↩ sends the
/// view's answers.
fn question_field_key(state: &mut crate::State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Escape => {
            tx.blur();
            true
        }
        Key::Enter if ev.mods.cmd || ev.mods.ctrl => super::send_key(state, tx),
        _ => false,
    }
}

/// Send, at the end of a view that asks something, and what the last send did.
pub(crate) fn sending(key: &str, send_key: Option<&str>, doors: &Doors<'_>) -> Block {
    let t = doors.room.t;
    let sent = doors.answers.sent();
    let place = doors.answers.place.clone();
    let button = Button::new(if sent.is_some() { "Send again" } else { "Send" })
        .look(Look::Primary)
        .size(Size::Compact)
        .on_press_tx(move |state: &mut crate::State, tx: &mut Tx| {
            super::answers::send(state, &place, tx)
        })
        .build(t);
    let button = El::from(button).key(format!("{key}.button"));
    let said = match sent {
        None => "Sends your answers to the agent that opened this view.".to_owned(),
        Some(sent) if sent.told => {
            format!("Sent. The agent has your answers in {}.", sent.responses)
        }
        Some(sent) => format!(
            "Sent, but the agent that opened this view is gone, so no agent was told. Your answers are in {}.",
            sent.responses
        ),
    };
    let tone = match sent {
        Some(sent) if !sent.told => t.warning,
        _ => t.text_secondary,
    };
    Block::custom(
        format!("{key}.slot"),
        Inline::loose()
            .key(key.to_owned())
            .w_full()
            .child(button)
            .children(send_key.map(|k| keys_hint([k], "sends", t)))
            .child(
                words(said, Type::Small, tone)
                    .key(format!("{key}.said"))
                    .grow(1.0),
            ),
    )
}

pub(crate) fn compare(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let shown = (part.compare.iter().flat_map(|c| &c.media))
        .enumerate()
        .map(|(i, media)| {
            let inner = doors.inner(i, doors.values.clone(), None);
            Reader::new()
                .push(picture(&media.label, &media.file, &inner))
                .bare(doors.room.t)
                .min_w(0.0)
        });
    let pair = Inline::top()
        .key(doors.room.key.clone())
        .w_full()
        .equal_columns(2)
        .children(shown);
    Block::custom(format!("{}.slot", doors.room.key), pair)
}

/// Where a part's values come from. A source that is not ready says why in the part's place.
pub(crate) fn data(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let Some(data) = &part.data else {
        return Block::custom(doors.room.key.clone(), col());
    };
    let named = [
        ("file", &data.file),
        ("run", &data.run),
        ("attn", &data.attn),
        ("store", &data.store),
    ];
    let Some((kind, id)) = named
        .into_iter()
        .find_map(|(kind, id)| id.as_ref().map(|id| (kind, id)))
    else {
        return Block::custom(doors.room.key.clone(), col());
    };
    match doors.values.source(kind, id) {
        Some(("unavailable", _)) => {
            not_yet(&doors.room.key, &format!("{kind}=\"{id}\""), doors.room.t)
        }
        Some(("failed", said)) => notice(&doors.room.key, &said, doors.room.t),
        _ => Block::custom(doors.room.key.clone(), col().key(doors.room.key.clone())),
    }
}

const CHECK_MARK: &str = "✓";

/// The tone a state's word reads in.
fn tone_of(word: &str) -> Tone {
    match word.to_ascii_lowercase().as_str() {
        CHECK_MARK | "ok" | "success" | "passed" | "pass" | "green" | "done" | "merged"
        | "ready" => Tone::Good,
        "failed" | "failure" | "error" | "red" | "broken" | "cancelled" => Tone::Bad,
        "running" | "working" | "pending" | "queued" | "waiting" | "in_progress" | "stale" => {
            Tone::Warn
        }
        _ => Tone::Neutral,
    }
}

fn mark(word: &str, t: &Tokens) -> El {
    let ink = match tone_of(word) {
        Tone::Good => t.success,
        Tone::Bad => t.error,
        Tone::Warn => t.warning,
        _ => t.text_muted,
    };
    let shown = match word {
        CHECK_MARK => glyph(attn_ui::glyph::CHECK, IconSize::Small, ink),
        _ => dot(ink, DotShape::Filled, DotSize::Small),
    };
    row().child(shown).role("status").label(word.to_owned())
}

/// What a row's aside shows: its words, each state word as its mark.
fn aside(said: &str, t: &Tokens) -> El {
    let mut pieces = Vec::new();
    let mut plain: Vec<&str> = Vec::new();
    for word in said.split_whitespace() {
        if tone_of(word) == Tone::Neutral {
            plain.push(word);
            continue;
        }
        if !plain.is_empty() {
            pieces.push(words(plain.join(" "), Type::Mono, t.text_tertiary));
            plain.clear();
        }
        pieces.push(mark(word, t));
    }
    if !plain.is_empty() {
        pieces.push(words(plain.join(" "), Type::Mono, t.text_tertiary));
    }
    Inline::tight()
        .children(pieces)
        .a11y_value(said.split_whitespace().collect::<Vec<_>>().join(" "))
}

pub(crate) fn status(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let word = part
        .status
        .as_ref()
        .and_then(|s| doors.values.get(&s.field))
        .map_or_else(String::new, super::values::said);
    let key = doors.room.key.clone();
    let shown = tag(
        format!("{key}.state"),
        word.clone(),
        tone_of(&word),
        doors.room.t,
    );
    Block::control(key, El::from(shown).label(word))
}

pub(crate) fn facts(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let key = &doors.room.key;
    (part.facts.iter().flat_map(|f| &f.facts))
        .enumerate()
        .fold(Facts::new(key.clone()), |facts, (i, fact)| {
            let (key, said) = (format!("{key}.{i}"), doors.values.text(&fact.value));
            match said.contains('`') {
                true => facts.item(key, fact.label.clone(), with_code(&said, doors.room.t)),
                false => facts.fact(key, fact.label.clone(), said),
            }
        })
        .build(doors.room.t)
}

fn control_key(key: &str, call: &ViewCommandCall) -> String {
    if call.args.is_empty() {
        format!("{key}.{}", call.command)
    } else {
        format!("{key}.{}.{}", call.command, call.args.join("."))
    }
}

/// A command a part offers, drawn as a button that shows how its last run here stands, and
/// stays off until its command can run.
fn control(
    key: &str,
    call: &ViewCommandCall,
    (commands, scope): (&Commands<'_>, &Scope<'_>),
    t: &Tokens,
) -> El {
    let name = super::commands::named(&call.command);
    let key = control_key(key, call);
    if let Some(on) = commands.on(call) {
        let press = commands.press(call, scope, Some(&key));
        return El::from(
            Check::new(key, name)
                .checked(on)
                .build(t, move |state: &mut crate::State, tx: &mut Tx| {
                    press(state, None, tx)
                }),
        );
    }
    let button = match commands.phase(call) {
        Phase::Unavailable(why) => Button::new(name).disabled(true).help(why),
        Phase::Busy => Button::new(format!("{name}…"))
            .disabled(true)
            .help(format!("{name} is running")),
        Phase::Done => Button::new(name.clone())
            .leading(glyph(attn_ui::glyph::CHECK, IconSize::Small, t.success))
            .help(format!("{name} finished")),
        Phase::Failed(why) => Button::new(format!("{name} failed"))
            .look(Look::Danger)
            .help(why.to_owned()),
        Phase::Ready => Button::new(name),
    };
    let button = match commands.phase(call) {
        Phase::Failed(_) => button,
        _ => button.look(Look::Quiet),
    };
    let button = match commands.letter(&call.command) {
        Some(letter) => {
            let cap = letter.to_ascii_uppercase().to_string();
            button
                .shortcut(cap.clone())
                .trailing(attn_ui::system::keycaps([cap], t).a11y_hidden())
        }
        None => button,
    };
    let press = commands.press(call, scope, Some(&key));
    let button = button
        .size(Size::Compact)
        .on_press_tx(move |state: &mut crate::State, tx: &mut Tx| press(state, None, tx))
        .build(t);
    El::from(button).key(key)
}

/// One of attn's commands whose control draws as a glyph, drawn as an icon button that shows
/// how its last run here stands; none for a command drawn in words.
fn icon_control(
    key: &str,
    call: &ViewCommandCall,
    (commands, scope): (&Commands<'_>, &Scope<'_>),
    t: &Tokens,
) -> Option<IconButton> {
    let attn = attn_protocol::attn_command(&call.command)?;
    let mark = super::commands::glyph(attn.glyph?)?;
    let name = super::commands::named(&call.command);
    let key = control_key(key, call);
    let (mark, ink, help, busy, disabled) = match commands.phase(call) {
        Phase::Unavailable(why) => (mark, None, why, false, true),
        Phase::Busy => (mark, None, format!("{name} is running"), true, false),
        Phase::Done => (
            attn_ui::glyph::CHECK.into(),
            Some(t.success),
            format!("{name} finished"),
            false,
            false,
        ),
        Phase::Failed(why) => (mark, Some(t.error), why.to_owned(), false, false),
        Phase::Ready => (mark, None, name.clone(), false, false),
    };
    let letter = commands.letter(&call.command);
    let help = match letter {
        Some(letter) => format!("{help}  {}", letter.to_ascii_uppercase()),
        None => help,
    };
    let press = commands.press(call, scope, Some(&key));
    let mut button = icon_button(key, name, mark, IconSize::Regular)
        .help(help)
        .busy(busy)
        .disabled(disabled)
        .on_press_tx(move |state: &mut crate::State, tx: &mut Tx| press(state, None, tx));
    if let Some(ink) = ink {
        button = button.ink(ink);
    }
    if let Some(said) = attn.said.map(|said| super::commands::filled(said, scope)) {
        button = button.said(said);
    }
    Some(button)
}

fn controls_of<'a>(
    key: &'a str,
    calls: &'a [ViewCommandCall],
    (commands, scope): (&'a Commands<'_>, &'a Scope<'_>),
    t: &'a Tokens,
) -> impl Iterator<Item = El> + 'a {
    calls
        .iter()
        .filter(move |call| commands.applies(call, scope))
        .map(move |call| control(key, call, (commands, scope), t))
}

/// `text` in words, its `code` spans set in Mono.
fn with_code(text: &str, t: &Tokens) -> El {
    let pieces = (text.split('`').enumerate())
        .filter(|(_, piece)| !piece.trim().is_empty())
        .map(|(i, piece)| {
            let kind = if i % 2 == 1 { Type::Mono } else { Type::Body };
            words(piece.trim().to_owned(), kind, t.text_primary)
        });
    Inline::tight()
        .flex_wrap()
        .children(pieces)
        .a11y_value(text.replace('`', ""))
}

/// What a row's lead shows: an agent's state or a state's mark for a word, the words otherwise.
fn lead(said: &str, t: &Tokens) -> El {
    let agent = crate::sidebar::model::AgentState::parse(said);
    if agent.wire() == said {
        let ink = crate::sidebar::state_color(agent, t);
        return dot(ink, DotShape::Filled, DotSize::Small).label(said.to_owned());
    }
    match tone_of(said) {
        Tone::Neutral => words(said.to_owned(), Type::Small, t.text_tertiary).single_line(),
        _ => mark(said, t),
    }
}

pub(crate) fn list(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let Some(list) = &part.list else {
        return Block::custom(doors.room.key.clone(), col());
    };
    let (key, t) = (&doors.room.key, doors.room.t);
    if let Some(failed) = items_failed(&list.items, doors) {
        return failed;
    }
    let items = doors.values.items(&list.items);
    let slots = &list.slots;
    if items.is_empty() && slots.empty.is_none() {
        return Block::custom(key.clone(), col().key(key.clone()));
    }
    let head_key = format!("{key}.head");
    let foldable = list.foldable == Some(true);
    let folded = foldable && doors.tile.folded(key);
    let head = doors.room.heading.as_ref().map(|heading| {
        let mut head = head(&head_key, heading, t).current(doors.tile.highlighted(&head_key));
        if list.count == Some(true) {
            head = head.aside(words(items.len().to_string(), Type::Mono, t.text_tertiary));
        }
        if let Some(aside) = &slots.group_aside {
            head = head.aside(count_chip(doors.values.text(aside), t));
        }
        let mut beside = Vec::new();
        if let Some(calls) = &slots.group_controls {
            let scope = (&doors.commands, &doors.values);
            let mut words = Vec::new();
            for call in calls
                .iter()
                .filter(|call| doors.commands.applies(call, &doors.values))
            {
                match icon_control(&head_key, call, scope, t) {
                    Some(icon) if doors.commands.always(call) => {
                        beside.push(El::from(icon.size(Size::Small).edged().build(t)));
                    }
                    Some(icon) => head = head.controls([icon]),
                    None => words.push(call.clone()),
                }
            }
            if !words.is_empty() {
                head = head.aside(
                    Inline::tight()
                        .children(controls_of(&head_key, &words, scope, t).collect::<Vec<_>>()),
                );
            }
        }
        let head = if foldable { head.open(!folded) } else { head };
        let head = head.build(t);
        let head = if foldable {
            head.on_press(doors.tile.fold(key))
        } else {
            head
        };
        match beside.is_empty() {
            true => head,
            false => row()
                .w_full()
                .items_center()
                .child(head.grow(1.0).min_w(0.0))
                .children(beside),
        }
    });
    let rows = (!folded).then(|| {
        items.iter().enumerate().map(|(i, item)| {
            let scope = doors.values.within(item);
            let commands = doors.commands.within(super::values::row_id(item, i));
            let row_key = format!("{key}.row.{i}");
            let title = slots.title.as_ref().map_or_else(String::new, |s| {
                crate::asks::inline::Line::plain(&scope.text(s))
            });
            let mut row = ListRow::new(row_key.clone(), title.clone())
                .title(title)
                .selected(doors.tile.highlighted(&row_key));
            if let Some(s) = &slots.lead {
                row = row.lead(lead(&scope.text(s), t));
            }
            if let Some(sub) = slots.sub.as_ref().map(|s| scope.text(s))
                && !sub.trim().is_empty()
            {
                row = row.subtitle(sub, t);
            }
            if let Some(s) = &slots.aside {
                row = row.aside(aside(&scope.text(s), t));
            }
            if let Some(calls) = &slots.controls {
                let shown = calls.iter().filter(|call| commands.applies(call, &scope));
                let mut words = Vec::new();
                let (mut always, mut hover) = (Vec::new(), Vec::new());
                for call in shown {
                    match icon_control(&row_key, call, (&commands, &scope), t) {
                        Some(icon) if commands.always(call) => always.push(El::from(icon.build(t))),
                        Some(icon) => hover.push(icon),
                        None => words.push(call.clone()),
                    }
                }
                if !always.is_empty() {
                    row = row.controls(always, Reveal::Always);
                }
                if !hover.is_empty() {
                    row = row.hover_controls(hover);
                }
                if !words.is_empty() {
                    row = row.controls(
                        controls_of(&row_key, &words, (&commands, &scope), t).collect::<Vec<_>>(),
                        Reveal::Quiet,
                    );
                }
            }
            if let Some(call) = &slots.press {
                let press = commands.press(call, &scope, Some(&row_key));
                row = row.disabled(!commands.runs(call, &scope)).on_press_tx(
                    move |state: &mut crate::State, tx: &mut Tx| press(state, None, tx),
                );
            }
            row.build(t)
        })
    });
    let empty = (items.is_empty() && !folded)
        .then(|| slots.empty.clone())
        .flatten()
        .map(|said| words(said, Type::Small, t.text_tertiary).key(format!("{key}.empty")));
    let shown = col()
        .key(key.clone())
        .role("list")
        .label((doors.room.heading.as_ref()).map_or_else(|| "List".to_owned(), |h| h.words.clone()))
        .w_full()
        .children(head)
        .children(rows.into_iter().flatten())
        .children(empty);
    Block::custom(format!("{key}.slot"), shown)
}

/// The notice of a part whose items come from a file that could not be read.
fn items_failed(items: &attn_protocol::ViewItems, doors: &Doors<'_>) -> Option<Block> {
    let file = items.file.as_ref()?;
    match doors.values.source("file", file)? {
        ("failed", said) => Some(notice(&doors.room.key, &said, doors.room.t)),
        _ => None,
    }
}

pub(crate) fn table(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let Some(table) = &part.table else {
        return Block::custom(doors.room.key.clone(), col());
    };
    if let Some(failed) = items_failed(&table.items, doors) {
        return failed;
    }
    let key = &doors.room.key;
    let columns = table.columns.iter().map(|c| c.header.clone()).collect();
    doors
        .values
        .items(&table.items)
        .iter()
        .enumerate()
        .fold(
            DataTable::new(key.clone(), "Table", columns),
            |shown, (i, item)| {
                let scope = doors.values.within(item);
                let row_key = format!("{key}.row.{i}");
                let cells = table.columns.iter().map(|c| scope.text(&c.cell)).collect();
                let selected = doors.tile.highlighted(&row_key);
                shown.row(row_key, cells, selected)
            },
        )
        .build(doors.room.t)
}

pub(crate) fn chart(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let Some(chart) = &part.chart else {
        return Block::custom(doors.room.key.clone(), col());
    };
    if let Some(failed) = items_failed(&chart.items, doors) {
        return failed;
    }
    let key = &doors.room.key;
    let shown = doors.values.items(&chart.items).iter().fold(
        Chart::new(
            key.clone(),
            format!("{} by {}", chart.y.join("."), chart.x.join(".")),
        ),
        |shown, item| {
            let scope = doors.values.within(item);
            match scope.number(&chart.y) {
                Some(y) => shown.point(
                    scope
                        .get(&chart.x)
                        .map_or_else(String::new, super::values::said),
                    scope
                        .get(&chart.y)
                        .map_or_else(String::new, super::values::said),
                    y,
                ),
                None => shown,
            }
        },
    );
    Block::custom(format!("{key}.slot"), shown.el(doors.room.t))
}

/// The doors of the `n`th of a container's items, `item`, with its answers in its row.
fn item_doors<'a>(item: &'a Value, n: usize, doors: &Doors<'a>) -> Doors<'a> {
    let mut inner = doors.inner(n, doors.values.within(item), None);
    inner.answers = inner.answers.within(super::values::row_id(item, n));
    inner.commands = inner.commands.within(super::values::row_id(item, n));
    inner
}

/// `blocks` drawn once for `item`, as the `n`th of a container's items, its answers in its row.
fn item(blocks: &[ViewPart], item: &Value, n: usize, doors: &Doors<'_>) -> El {
    let inner = item_doors(item, n, doors);
    Reader::new()
        .push_all(parts(blocks, &inner))
        .bare(doors.room.t)
        .key(inner.room.key.clone())
}

/// The `n`th item of `each`, `value`: under its heading, which folds it, when it has one.
fn each_item(each: &ViewPartEach, value: &Value, n: usize, doors: &Doors<'_>) -> El {
    let row = super::values::row_id(value, n);
    let inner = item_doors(value, n, doors);
    let Some(folding) = folding(each, &doors.room.key, &inner.values, &row) else {
        return item(&each.blocks, value, n, doors);
    };
    let t = doors.room.t;
    let head_key = format!("{}.head", folding.key);
    let folded = doors.tile.folded(&folding.key);
    let head = head(&head_key, &folding.heading, t)
        .current(doors.tile.highlighted(&head_key))
        .open(!folded)
        .build(t)
        .on_press(doors.tile.fold(&folding.key));
    let body = (!folded).then(|| {
        Reader::new()
            .push_all(parts(&folding.blocks, &inner))
            .bare(t)
    });
    col()
        .key(inner.room.key.clone())
        .w_full()
        .child(head)
        .children(body)
}

pub(crate) fn each(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let Some(each) = &part.each else {
        return Block::custom(doors.room.key.clone(), col());
    };
    if let Some(failed) = items_failed(&each.items, doors) {
        return failed;
    }
    let items = doors.values.items(&each.items);
    let (key, t) = (&doors.room.key, doors.room.t);
    let heading = (doors.room.heading.as_ref())
        .map(|heading| head(&format!("{key}.head"), heading, t).build(t));
    let shown = (items.iter().enumerate()).map(|(n, value)| each_item(each, value, n, doors));
    Block::custom(
        format!("{key}.slot"),
        attn_ui::blocks::Stack::loose()
            .key(key.clone())
            .w_full()
            .children(heading)
            .children(shown),
    )
}

pub(crate) fn one_by_one(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let Some(steps) = &part.one_by_one else {
        return Block::custom(doors.room.key.clone(), col());
    };
    if let Some(failed) = items_failed(&steps.items, doors) {
        return failed;
    }
    let (key, t) = (&doors.room.key, doors.room.t);
    let items = doors.values.items(&steps.items);
    let rows: Vec<String> = (items.iter().enumerate())
        .map(|(n, item)| super::values::row_id(item, n))
        .collect();
    let at = super::keys::resting(doors.tile.steps(key).at, &rows, &doors.answers);
    let held = doors.tile.highlighted(key);
    let verdicts: Vec<Option<&str>> = (rows.iter())
        .map(|row| super::keys::verdict(&steps.blocks, &doors.answers, row))
        .collect();
    let counted = |word: &str| verdicts.iter().filter(|v| **v == Some(word)).count();
    let progress = if at < items.len() {
        format!("{} of {}", at + 1, items.len())
    } else {
        let unseen = verdicts.iter().filter(|v| v.is_none()).count();
        let mut said = format!(
            "All {}: {} kept, {} changed, {} skipped",
            items.len(),
            counted("kept"),
            counted("changed"),
            counted("skipped")
        );
        if unseen > 0 {
            said.push_str(&format!(", {unseen} not answered"));
        }
        said
    };
    let verdict = verdicts
        .get(at)
        .copied()
        .flatten()
        .map_or(String::new(), |v| format!(" · {v}"));
    let head = row()
        .key(format!("{key}.progress"))
        .w_full()
        .items_center()
        .child(words(format!("{progress}{verdict}"), Type::Name, t.text_primary).grow(1.0))
        .child(words(
            super::keys::steps_hint(&steps.blocks),
            Type::Small,
            if held {
                t.text_secondary
            } else {
                t.text_dimmed
            },
        ));
    let shown = items
        .get(at)
        .map(|value| item(&steps.blocks, value, at, doors));
    let card = Card::new(key.clone())
        .standing(if held {
            Standing::Picked
        } else {
            Standing::Resting
        })
        .push(head)
        .push_all(shown)
        .build(t)
        .role("group")
        .label(format!("One by one: {progress}"))
        .a11y_value(progress);
    Block::custom(format!("{key}.slot"), card)
}

/// A line to type into; ↩ runs its command with the text, and the line says how the run went.
pub(crate) fn entry(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let (key, t) = (&doors.room.key, doors.room.t);
    let Some(entry) = &part.entry else {
        return Block::custom(key.clone(), col());
    };
    let call = &entry.command;
    let field = field_key(key);
    let empty = rune::TextEdit::new("");
    let edit = doors.commands.typed(&field).unwrap_or(&empty);
    let phase = doors.commands.phase(call);
    let can_submit = !matches!(phase, Phase::Unavailable(_) | Phase::Busy);
    let press = doors.commands.press(call, &doors.values, Some(&field));
    let (typing, submitted) = (field.clone(), field.clone());
    let (typed_at, submitted_at) = (doors.answers.place.clone(), doors.answers.place.clone());
    let input = rune_kit::TextInput::new(edit)
        .key(field.clone())
        .label(super::commands::named(&call.command))
        .placeholder(entry.text.clone().unwrap_or_default())
        .on_edit(move |state: &mut crate::State| {
            state.views.revision += 1;
            (state.views.entries.entry(typed_at.clone()).or_default())
                .entry(typing.clone())
                .or_insert_with(|| rune::TextEdit::new(""))
        })
        .on_submit(move |state: &mut crate::State, tx: &mut Tx| {
            if !can_submit {
                return;
            }
            let text = (state.views.entries.get(&submitted_at))
                .and_then(|typed| typed.get(&submitted))
                .map(|e| e.text.clone())
                .unwrap_or_default();
            if !text.trim().is_empty() {
                press(state, Some(text), tx);
            }
        })
        .on_key(leave_field);
    let input = match doors.commands.letter(&call.command) {
        Some(letter) => input.trailing(
            attn_ui::system::keycaps([letter.to_ascii_uppercase().to_string()], t).a11y_hidden(),
        ),
        None => input,
    };
    let state = match &phase {
        Phase::Unavailable(_) => FieldState::Disabled,
        Phase::Failed(_) => FieldState::Failed,
        _ => FieldState::Ready,
    };
    let said = match phase {
        Phase::Unavailable(why) => Some((why, t.text_tertiary)),
        Phase::Busy => Some((
            format!("{}…", super::commands::named(&call.command)),
            t.text_secondary,
        )),
        Phase::Done => Some(("Done".to_owned(), t.text_tertiary)),
        Phase::Failed(why) => Some((why.to_owned(), t.error)),
        Phase::Ready => None,
    };
    Block::custom(
        format!("{key}.slot"),
        attn_ui::blocks::Stack::tight()
            .key(key.clone())
            .w_full()
            .child(El::from(line_box(input, state, t)))
            .children(
                said.map(|(said, ink)| words(said, Type::Small, ink).key(format!("{key}.said"))),
            ),
    )
}

pub(crate) fn controls(part: &ViewPart, doors: &Doors<'_>) -> Block {
    let key = &doors.room.key;
    let calls = part
        .controls
        .as_ref()
        .map_or(&[][..], |c| c.controls.as_slice());
    let (commands, t) = (&doors.commands, doors.room.t);
    let scope = (commands, &doors.values);
    let buttons = (calls.iter())
        .filter(|call| commands.applies(call, &doors.values))
        .map(|call| {
            let alone = attn_protocol::attn_command(&call.command).is_some_and(|c| c.header_glyph);
            match alone.then(|| icon_control(key, call, scope, t)).flatten() {
                Some(icon) => El::from(icon.build(t)),
                None => control(key, call, scope, t),
            }
        });
    Block::custom(
        format!("{key}.slot"),
        Inline::tight()
            .key(key.clone())
            .w_full()
            .justify_end()
            .items_center()
            .children(buttons),
    )
}

pub(crate) fn commands(_: &ViewPart, doors: &Doors<'_>) -> Block {
    Block::custom(doors.room.key.clone(), col())
}
