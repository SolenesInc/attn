use pulldown_cmark::{Event, Parser, Tag};
use rune::{Block, InputCause, Mark, MarkRange, TextEdit};

pub(super) fn new_draft() -> TextEdit {
    TextEdit::new("").rich().allow_marks([
        Mark::Bold,
        Mark::Italic,
        Mark::Strike,
        Mark::Code,
        Mark::Link(String::new()),
    ])
}

pub(super) fn picture_label(number: usize) -> String {
    format!("Picture {number}")
}

pub(super) struct Chip {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) named: String,
}

impl Chip {
    pub(super) fn picture(id: &str, sent: usize, number: usize) -> Chip {
        Chip {
            id: id.to_owned(),
            label: picture_label(number),
            named: picture_named(sent),
        }
    }

    pub(super) fn file(id: &str, name: &str) -> Chip {
        Chip {
            id: id.to_owned(),
            label: name.to_owned(),
            named: file_named(id),
        }
    }
}

pub(super) fn file_named(id: &str) -> String {
    format!("[file:{id}]")
}

pub(super) fn insert_chip(edit: &mut TextEdit, id: &str, label: &str) {
    edit.clear_extra_carets();
    edit.undo_group(|edit| {
        if edit.active_block() == Block::Code {
            open_line_below_code(edit);
        }
        let (start, _) = edit.range();
        if (edit.text[..start].chars().next_back()).is_some_and(|c| !c.is_whitespace()) {
            edit.insert(" ");
        }
        edit.insert_pill(id, label);
        if !edit.text[edit.focus..].starts_with(' ') {
            edit.insert(" ");
        }
    });
}

fn open_line_below_code(edit: &mut TextEdit) {
    let from = edit.line_of_byte(edit.focus);
    let end = (edit.paragraphs().into_iter().skip(from))
        .take_while(|line| line.block == Block::Code)
        .last()
        .map_or(edit.text.len(), |line| line.range.end);
    edit.set_caret(end);
    edit.insert("\n");
    edit.set_block(Block::Paragraph);
}

pub(super) fn remove_chip(edit: &mut TextEdit, id: &str) {
    let mut places: Vec<_> = (edit.pills())
        .filter(|(_, pill)| *pill == id)
        .map(|(range, _)| range)
        .collect();
    places.reverse();
    edit.undo_group(|edit| {
        for place in places {
            let end = place.end + usize::from(edit.text[place.end..].starts_with(' '));
            cut(edit, place.start..end);
        }
    });
}

fn cut(edit: &mut TextEdit, range: std::ops::Range<usize>) {
    let caret = match edit.focus {
        at if at >= range.end => at - range.len(),
        at => at.min(range.start),
    };
    edit.set_selection(range.start, range.end);
    edit.insert("");
    edit.set_caret(caret);
}

/// Leaves the label of a chip this draft does not hold as plain words: one pasted from another
/// chat, or one an undo brings back after its picture or file failed to arrive.
pub(super) fn keep_chips(edit: &mut TextEdit, held: impl Fn(&str) -> bool) {
    if edit.pills().all(|(_, id)| held(id)) {
        return;
    }
    let marks = (edit.marks().iter())
        .filter(|m| !matches!(&m.mark, Mark::Pill(id) if !held(id)))
        .cloned()
        .collect();
    edit.set_marks(marks);
}

pub(super) fn has_message(edit: &TextEdit) -> bool {
    !edit.text.trim().is_empty() || edit.blocks().contains(&Block::Rule)
}

pub(super) fn holds_only_pictures(edit: &TextEdit, picture: impl Fn(&str) -> bool) -> bool {
    let mut from = 0;
    for (range, id) in edit.pills() {
        if !picture(id) || !edit.text[from..range.start].trim().is_empty() {
            return false;
        }
        from = range.end;
    }
    edit.text[from..].trim().is_empty() && !edit.blocks().contains(&Block::Rule)
}

/// A draft's text and chips, put together from messages.
#[derive(Default)]
pub(super) struct Rebuilt {
    text: String,
    marks: Vec<MarkRange>,
}

impl Rebuilt {
    /// Adds a message's words, with a chip where they name one of `chips`. A chip the words do
    /// not name goes after them.
    pub(super) fn add(&mut self, said: &str, chips: &[Chip]) {
        if !self.text.is_empty() {
            self.text.push_str("\n\n");
        }
        let names: Vec<&str> = chips.iter().map(|chip| chip.named.as_str()).collect();
        let mut unnamed: Vec<_> = chips.iter().collect();
        let mut rest = said;
        while let Some((at, index)) = next_named(rest, &names) {
            self.text.push_str(&rest[..at.start]);
            self.put(&chips[index]);
            unnamed.retain(|chip| chip.id != chips[index].id);
            rest = &rest[at.end..];
        }
        self.text.push_str(rest);
        for chip in unnamed {
            if (self.text.chars().next_back()).is_some_and(|c| !c.is_whitespace()) {
                self.text.push(' ');
            }
            self.put(chip);
        }
    }

    fn put(&mut self, chip: &Chip) {
        let start = self.text.len();
        self.text.push_str(&chip.label);
        self.marks.push(MarkRange {
            start,
            end: self.text.len(),
            mark: Mark::Pill(chip.id.clone()),
        });
    }

    /// The text, and where each chip is in it with the id it stands for.
    pub(super) fn into_line(self) -> (String, Vec<(std::ops::Range<usize>, String)>) {
        let chips = (self.marks.into_iter())
            .filter_map(|at| Some((at.start..at.end, at.mark.pill_id()?.to_owned())))
            .collect();
        (self.text, chips)
    }

    pub(super) fn into_draft(self, edit: &mut TextEdit) {
        edit.replace_text(self.text);
        edit.set_marks(self.marks);
    }
}

pub(super) fn picture_named(number: usize) -> String {
    format!("[{}]", picture_label(number))
}

pub(super) fn picture_names(count: usize) -> Vec<String> {
    (1..=count).map(picture_named).collect()
}

/// `text` with a link to `href` of each picture's index where it names one of `count` pictures.
/// A name in code or in a link of the text's own stays as it is.
pub(super) fn link_pictures(text: &str, count: usize, href: impl Fn(usize) -> String) -> String {
    let names = picture_names(count);
    if next_named(text, &names).is_none() {
        return text.to_owned();
    }
    let kept: Vec<_> = (Parser::new(text).into_offset_iter())
        .filter(|(event, _)| {
            matches!(
                event,
                Event::Code(_)
                    | Event::Html(_)
                    | Event::InlineHtml(_)
                    | Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. })
            )
        })
        .map(|(_, at)| at)
        .collect();
    let mut out = String::new();
    let mut from = 0;
    while let Some((at, index)) = next_named(&text[from..], &names) {
        let at = from + at.start..from + at.end;
        out.push_str(&text[from..at.end]);
        let inside = |kept: &std::ops::Range<usize>| {
            *kept != at && kept.start <= at.start && at.end <= kept.end
        };
        if !kept.iter().any(inside) {
            out.push_str(&format!("({})", href(index)));
        }
        from = at.end;
    }
    out.push_str(&text[from..]);
    out
}

/// `text` for a place that draws no chips, with each of its `count` pictures' names bare.
pub(super) fn by_label(text: &str, count: usize) -> String {
    (1..=count).fold(text.to_owned(), |text, number| {
        text.replace(&picture_named(number), &picture_label(number))
    })
}

fn next_named(text: &str, names: &[impl AsRef<str>]) -> Option<(std::ops::Range<usize>, usize)> {
    (names.iter().enumerate())
        .filter_map(|(index, name)| {
            let name = name.as_ref();
            let start = text.find(name)?;
            Some((start..start + name.len(), index))
        })
        .min_by_key(|(at, _)| at.start)
}

pub(super) fn words_alone(text: &str, names: &[String]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((at, _)) = next_named(rest, names) {
        out.push_str(&rest[..at.start]);
        rest = &rest[at.end..];
        if out.is_empty() || out.ends_with(char::is_whitespace) {
            rest = rest.strip_prefix(' ').unwrap_or(rest);
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

fn standalone_block(marker: &str) -> Option<Block> {
    match marker {
        "```" => Some(Block::Code),
        "---" | "***" | "___" => Some(Block::Rule),
        _ => None,
    }
}

fn typed_block(
    edit: &TextEdit,
    line: std::ops::Range<usize>,
) -> Option<(std::ops::Range<usize>, Block)> {
    let from = (edit.last_edit()?.at as usize).max(line.start);
    let space = from + edit.text.get(from..edit.focus)?.find(' ')?;
    let marker = &edit.text[line.start..space];
    let block = match marker {
        "-" | "*" | "+" => Block::Bullet(0),
        "1." | "1)" => Block::Numbered(0),
        ">" => Block::Quote,
        "#" => Block::Heading(1),
        "##" => Block::Heading(2),
        "###" => Block::Heading(3),
        "####" => Block::Heading(4),
        "#####" => Block::Heading(5),
        "######" => Block::Heading(6),
        _ if space + 1 == line.end => standalone_block(marker)?,
        _ => return None,
    };
    Some((line.start..space + 1, block))
}

fn inside_code_fence(text: &str, line: usize) -> bool {
    let before = &text[..line];
    if !before.contains("```") && !before.contains("~~~") {
        return false;
    }
    Parser::new(text).into_offset_iter().any(|(event, span)| {
        matches!(event, Event::Start(Tag::CodeBlock(_))) && span.start < line && line < span.end
    })
}

fn replace_marker(edit: &mut TextEdit, marker: std::ops::Range<usize>, block: Block) -> bool {
    if inside_code_fence(&edit.text, marker.start) {
        return false;
    }
    if block == Block::Rule {
        edit.set_selection(marker.start, marker.end);
        edit.insert_rule();
    } else {
        edit.undo_group(|edit| {
            cut(edit, marker);
            edit.set_block(block);
        });
    }
    true
}

pub(super) fn enter_block(edit: &mut TextEdit) -> bool {
    if edit.anchor != edit.focus || edit.is_composing() || edit.active_block() != Block::Paragraph {
        return false;
    }
    let range = edit.line_range(edit.line_of_byte(edit.focus));
    if edit.focus != range.end {
        return false;
    }
    let Some(block) = standalone_block(&edit.text[range.clone()]) else {
        return false;
    };
    replace_marker(edit, range, block)
}

pub(super) fn handle_shift_enter(edit: &mut TextEdit) -> bool {
    if edit.is_composing() {
        return false;
    }
    let (a, b) = edit.range();
    let line_idx = edit.line_of_byte(a);
    let blk = edit.active_block();
    let line_range = edit.line_range(line_idx);
    match blk {
        Block::Bullet(_) | Block::Numbered(_) | Block::Quote => {
            if a == b && line_range.is_empty() {
                edit.set_block(Block::Paragraph);
            } else {
                edit.insert("\n");
                edit.set_block(blk);
            }
            true
        }
        Block::Heading(_) => {
            if a == b && line_range.is_empty() {
                edit.set_block(Block::Paragraph);
            } else {
                edit.insert("\n");
                edit.set_block(Block::Paragraph);
            }
            true
        }
        Block::Paragraph => {
            if a == b
                && a == line_range.end
                && standalone_block(&edit.text[line_range.clone()]) == Some(Block::Rule)
                && replace_marker(edit, line_range, Block::Rule)
            {
                return true;
            }
            edit.insert("\n");
            true
        }
        Block::Code | Block::Rule => false,
    }
}

pub(super) fn apply_live_markdown(edit: &mut TextEdit, cause: Option<InputCause>) -> bool {
    if edit.anchor != edit.focus || edit.is_composing() {
        return false;
    }
    if edit.text.is_empty() && edit.active_block() == Block::Rule {
        edit.set_blocks(Vec::new());
        return true;
    }
    let focus = edit.focus;
    let line_idx = edit.line_of_byte(focus);
    let range = edit.line_range(line_idx);
    let block = edit.active_block();

    if block == Block::Paragraph
        && matches!(cause, Some(InputCause::Typed | InputCause::ImeCommit))
        && let Some((marker, target)) = typed_block(edit, range.clone())
    {
        return replace_marker(edit, marker, target);
    }

    if block == Block::Code || focus <= range.start {
        return false;
    }

    apply_inline_delimiter(edit, range.start, focus)
}

fn apply_inline_delimiter(edit: &mut TextEdit, line_start: usize, focus: usize) -> bool {
    let before = &edit.text[line_start..focus];
    if let Some((rel_open, delim_len, mark)) = match_inline_closing(before) {
        let abs_open = line_start + rel_open;
        let inner_start = abs_open + delim_len;
        let inner_end = focus - delim_len;
        if inner_start >= inner_end {
            return false;
        }
        if edit.text[inner_start..inner_end].trim().is_empty()
            || inside_code_fence(&edit.text, line_start)
        {
            return false;
        }
        let inner_len = inner_end - inner_start;
        edit.set_selection(abs_open, focus);
        edit.undo_group(|edit| {
            cut(edit, inner_end..focus);
            cut(edit, abs_open..inner_start);
            edit.set_selection(abs_open, abs_open + inner_len);
            edit.set_mark(mark.clone());
        });
        edit.set_caret(abs_open + inner_len);
        edit.remove_mark(&mark);
        return true;
    }
    false
}

fn match_inline_closing(before: &str) -> Option<(usize, usize, Mark)> {
    if let Some(stem) = before.strip_suffix('`')
        && !stem.ends_with('`')
        && let Some(open) = stem.rfind('`')
        && (open == 0 || !stem.as_bytes()[open - 1].eq(&b'`'))
    {
        return Some((open, 1, Mark::Code));
    }
    if let Some(stem) = before.strip_suffix("**")
        && let Some(open) = stem.rfind("**")
        && !stem[open + 2..].starts_with(char::is_whitespace)
        && !stem[open + 2..].ends_with(char::is_whitespace)
    {
        return Some((open, 2, Mark::Bold));
    }
    if let Some(stem) = before.strip_suffix("~~")
        && let Some(open) = stem.rfind("~~")
        && !stem[open + 2..].starts_with(char::is_whitespace)
        && !stem[open + 2..].ends_with(char::is_whitespace)
    {
        return Some((open, 2, Mark::Strike));
    }
    if let Some(stem) = before.strip_suffix('*')
        && !stem.ends_with('*')
        && !stem.ends_with(char::is_whitespace)
    {
        let bytes = stem.as_bytes();
        let mut i = stem.len();
        while i > 0 {
            i -= 1;
            if bytes[i] == b'*' {
                let prev_star = i > 0 && bytes[i - 1] == b'*';
                let next_star = i + 1 < bytes.len() && bytes[i + 1] == b'*';
                if !prev_star && !next_star {
                    let inner = &stem[i + 1..];
                    if !inner.is_empty() && !inner.starts_with(char::is_whitespace) {
                        return Some((i, 1, Mark::Italic));
                    }
                    break;
                }
            }
        }
    }
    None
}

/// The draft as Markdown, with each of `chips` as the name a message gives it.
pub(super) fn to_markdown(edit: &TextEdit, chips: &[Chip]) -> String {
    if !has_message(edit) {
        return String::new();
    }
    if edit.is_plain() {
        return edit.text.trim().to_owned();
    }
    let paragraphs = edit.paragraphs();
    let marks = edit.marks();
    let mut out = Vec::new();
    let mut ordered_counts = [0usize; 8];
    let mut i = 0;

    while i < paragraphs.len() {
        let p = &paragraphs[i];
        if p.block == Block::Code {
            ordered_counts.fill(0);
            let mut code_lines = Vec::new();
            while i < paragraphs.len() && paragraphs[i].block == Block::Code {
                code_lines.push(&edit.text[paragraphs[i].range.clone()]);
                i += 1;
            }
            let fence = code_fence_for(&code_lines);
            out.push(fence.clone());
            for line in code_lines {
                out.push(line.to_owned());
            }
            out.push(fence);
            continue;
        }

        let inline = render_inline(&edit.text, p.range.clone(), marks, chips);
        let formatted = match p.block {
            Block::Paragraph => {
                ordered_counts.fill(0);
                inline
            }
            Block::Heading(level) => {
                ordered_counts.fill(0);
                if inline.is_empty() {
                    String::new()
                } else {
                    let hashes = "#".repeat((level as usize).clamp(1, 6));
                    format!("{hashes} {inline}")
                }
            }
            Block::Bullet(level) => {
                ordered_counts.fill(0);
                if inline.is_empty() {
                    String::new()
                } else {
                    let indent = "  ".repeat(level as usize);
                    if p.soft_break {
                        format!("{indent}  {inline}")
                    } else {
                        format!("{indent}- {inline}")
                    }
                }
            }
            Block::Numbered(level) => {
                if inline.is_empty() {
                    String::new()
                } else {
                    let lvl = (level as usize).min(ordered_counts.len() - 1);
                    for slot in &mut ordered_counts[lvl + 1..] {
                        *slot = 0;
                    }
                    let indent = "  ".repeat(lvl);
                    if p.soft_break {
                        format!("{indent}   {inline}")
                    } else {
                        ordered_counts[lvl] += 1;
                        format!("{indent}{}. {inline}", ordered_counts[lvl])
                    }
                }
            }
            Block::Quote => {
                ordered_counts.fill(0);
                if inline.is_empty() {
                    String::new()
                } else {
                    format!("> {inline}")
                }
            }
            Block::Rule => {
                ordered_counts.fill(0);
                if out.last().is_some_and(|line| !line.is_empty()) {
                    out.push(String::new());
                }
                "---".to_owned()
            }
            Block::Code => unreachable!(),
        };
        out.push(formatted);
        i += 1;
    }

    out.join("\n").trim().to_owned()
}

fn code_fence_for(lines: &[&str]) -> String {
    let mut max_run = 0usize;
    for line in lines {
        let mut run = 0usize;
        for b in line.bytes() {
            if b == b'`' {
                run += 1;
                max_run = max_run.max(run);
            } else {
                run = 0;
            }
        }
    }
    "`".repeat((max_run + 1).max(3))
}

fn render_inline(
    text: &str,
    range: std::ops::Range<usize>,
    marks: &[MarkRange],
    chips: &[Chip],
) -> String {
    if range.is_empty() {
        return String::new();
    }
    let relevant: Vec<&MarkRange> = marks
        .iter()
        .filter(|m| m.end > range.start && m.start < range.end)
        .filter(|m| m.mark.pill_id().is_none())
        .collect();
    if relevant.is_empty() {
        return with_chips_named(text, range, marks, chips);
    }

    let mut cuts = vec![range.start, range.end];
    for m in &relevant {
        cuts.push(m.start.max(range.start));
        cuts.push(m.end.min(range.end));
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut out = String::new();
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a >= b {
            continue;
        }
        let slice = with_chips_named(text, a..b, marks, chips);
        let mut bold = false;
        let mut italic = false;
        let mut strike = false;
        let mut code = false;
        let mut link: Option<&str> = None;
        for m in &relevant {
            if m.start <= a && m.end >= b {
                match &m.mark {
                    Mark::Bold => bold = true,
                    Mark::Italic => italic = true,
                    Mark::Strike => strike = true,
                    Mark::Code => code = true,
                    Mark::Link(url) => link = Some(url.as_str()),
                    _ => {}
                }
            }
        }
        let mut piece = if code {
            wrap_inline_code(&slice)
        } else {
            slice
        };
        if strike {
            piece = format!("~~{piece}~~");
        }
        if italic {
            piece = format!("*{piece}*");
        }
        if bold {
            piece = format!("**{piece}**");
        }
        if let Some(url) = link {
            piece = format!("[{piece}]({url})");
        }
        out.push_str(&piece);
    }
    out
}

fn with_chips_named(
    text: &str,
    range: std::ops::Range<usize>,
    marks: &[MarkRange],
    chips: &[Chip],
) -> String {
    let mut out = String::new();
    let mut from = range.start;
    for m in marks {
        let chip = (m.mark.pill_id()).and_then(|id| chips.iter().find(|chip| chip.id == id));
        if let Some(chip) = chip
            && m.start >= from
            && m.end <= range.end
        {
            out.push_str(&text[from..m.start]);
            out.push_str(&chip.named);
            from = m.end;
        }
    }
    out.push_str(&text[from..range.end]);
    out
}

pub(super) fn wrap_inline_code(slice: &str) -> String {
    let mut max_run = 0usize;
    let mut run = 0usize;
    for b in slice.bytes() {
        if b == b'`' {
            run += 1;
            max_run = max_run.max(run);
        } else {
            run = 0;
        }
    }
    let delim = "`".repeat(max_run + 1);
    if slice.starts_with('`') || slice.ends_with('`') {
        format!("{delim} {slice} {delim}")
    } else {
        format!("{delim}{slice}{delim}")
    }
}
