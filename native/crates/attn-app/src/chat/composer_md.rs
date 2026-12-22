use rune::{Block, Mark, MarkRange, TextEdit};

pub(super) fn new_draft() -> TextEdit {
    TextEdit::new("")
        .rich()
        .allow_marks([
            Mark::Bold,
            Mark::Italic,
            Mark::Strike,
            Mark::Code,
            Mark::Link(String::new()),
        ])
        .allow_blocks([
            Block::Paragraph,
            Block::Heading(1),
            Block::Heading(2),
            Block::Heading(3),
            Block::Bullet(0),
            Block::Numbered(0),
            Block::Quote,
            Block::Code,
        ])
}

pub(super) fn picture_label(number: usize) -> String {
    format!("Picture {number}")
}

pub(super) fn insert_picture(edit: &mut TextEdit, id: &str, number: usize) {
    edit.clear_extra_carets();
    edit.undo_group(|edit| {
        if edit.active_block() == Block::Code {
            open_line_below_code(edit);
        }
        let (start, _) = edit.range();
        if (edit.text[..start].chars().next_back()).is_some_and(|c| !c.is_whitespace()) {
            edit.insert(" ");
        }
        edit.insert_pill(id, &picture_label(number));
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

pub(super) fn remove_picture(edit: &mut TextEdit, id: &str) {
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

/// Leaves the label of a picture this draft does not hold as plain words: a chip pasted from
/// another chat, or one an undo brings back after its picture failed to upload.
pub(super) fn keep_pictures(edit: &mut TextEdit, held: impl Fn(&str) -> bool) {
    if edit.pills().all(|(_, id)| held(id)) {
        return;
    }
    let marks = (edit.marks().iter())
        .filter(|m| !matches!(&m.mark, Mark::Pill(id) if !held(id)))
        .cloned()
        .collect();
    edit.set_marks(marks);
}

pub(super) fn holds_only_pictures(edit: &TextEdit) -> bool {
    let mut from = 0;
    for (range, _) in edit.pills() {
        if !edit.text[from..range.start].trim().is_empty() {
            return false;
        }
        from = range.end;
    }
    edit.text[from..].trim().is_empty()
}

/// A draft's text and chips, put together from messages.
#[derive(Default)]
pub(super) struct Rebuilt {
    text: String,
    marks: Vec<MarkRange>,
}

impl Rebuilt {
    /// Adds a message's words, with a chip where they name one of its pictures, given as
    /// their ids and the numbers they take in the draft. A picture the words do not name goes
    /// after them.
    pub(super) fn add(&mut self, said: &str, pictures: &[(String, usize)]) {
        if !self.text.is_empty() {
            self.text.push_str("\n\n");
        }
        let mut unnamed: Vec<_> = pictures.iter().collect();
        let mut rest = said;
        while let Some((at, index)) = next_named(rest, pictures.len()) {
            self.text.push_str(&rest[..at.start]);
            self.put(&pictures[index]);
            unnamed.retain(|(id, _)| *id != pictures[index].0);
            rest = &rest[at.end..];
        }
        self.text.push_str(rest);
        for picture in unnamed {
            if (self.text.chars().next_back()).is_some_and(|c| !c.is_whitespace()) {
                self.text.push(' ');
            }
            self.put(picture);
        }
    }

    fn put(&mut self, (id, number): &(String, usize)) {
        let start = self.text.len();
        self.text.push_str(&picture_label(*number));
        self.marks.push(MarkRange {
            start,
            end: self.text.len(),
            mark: Mark::Pill(id.clone()),
        });
    }

    pub(super) fn into_draft(self, edit: &mut TextEdit) {
        edit.replace_text(self.text);
        edit.set_marks(self.marks);
    }
}

fn named(number: usize) -> String {
    format!("[{}]", picture_label(number))
}

fn next_named(text: &str, count: usize) -> Option<(std::ops::Range<usize>, usize)> {
    (0..count)
        .filter_map(|index| {
            let name = named(index + 1);
            let start = text.find(&name)?;
            Some((start..start + name.len(), index))
        })
        .min_by_key(|(at, _)| at.start)
}

pub(super) fn words_alone(text: &str, pictures: usize) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((at, _)) = next_named(rest, pictures) {
        out.push_str(&rest[..at.start]);
        rest = &rest[at.end..];
        if out.is_empty() || out.ends_with(char::is_whitespace) {
            rest = rest.strip_prefix(' ').unwrap_or(rest);
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

pub(super) fn enter_code_fence(edit: &mut TextEdit) -> bool {
    if edit.anchor != edit.focus || edit.is_composing() {
        return false;
    }
    let line_idx = edit.line_of_byte(edit.focus);
    if edit.active_block() != Block::Paragraph {
        return false;
    }
    let range = edit.line_range(line_idx);
    if edit.focus != range.end || &edit.text[range.clone()] != "```" {
        return false;
    }
    edit.set_selection(range.start, range.end);
    edit.insert("");
    edit.set_block(Block::Code);
    true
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
            edit.insert("\n");
            true
        }
        Block::Code | Block::Rule => false,
    }
}

pub(super) fn apply_live_markdown(edit: &mut TextEdit) -> bool {
    if edit.anchor != edit.focus || edit.is_composing() {
        return false;
    }
    let focus = edit.focus;
    let line_idx = edit.line_of_byte(focus);
    let range = edit.line_range(line_idx);
    let block = edit.active_block();

    if block == Block::Paragraph && focus == range.end {
        let line = &edit.text[range.clone()];
        let target = match line {
            "- " | "* " => Some(Block::Bullet(0)),
            "1. " => Some(Block::Numbered(0)),
            "> " => Some(Block::Quote),
            "# " => Some(Block::Heading(1)),
            "## " => Some(Block::Heading(2)),
            "### " => Some(Block::Heading(3)),
            "``` " => Some(Block::Code),
            _ => None,
        };
        if let Some(next_block) = target {
            edit.set_selection(range.start, range.end);
            edit.insert("");
            edit.set_block(next_block);
            return true;
        }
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
        if edit.text[inner_start..inner_end].trim().is_empty() {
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

/// The draft as Markdown, with each chip as the name of its picture: `[Picture 1]` for the
/// first of `pictures`, the ids in the order they are sent.
pub(super) fn to_markdown(edit: &TextEdit, pictures: &[String]) -> String {
    if edit.text.trim().is_empty() {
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

        let inline = render_inline(&edit.text, p.range.clone(), marks, pictures);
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
    pictures: &[String],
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
        return with_pictures_named(text, range, marks, pictures);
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
        let slice = with_pictures_named(text, a..b, marks, pictures);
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

fn with_pictures_named(
    text: &str,
    range: std::ops::Range<usize>,
    marks: &[MarkRange],
    pictures: &[String],
) -> String {
    let mut out = String::new();
    let mut from = range.start;
    for m in marks {
        let index = (m.mark.pill_id()).and_then(|id| pictures.iter().position(|p| p == id));
        if let Some(index) = index
            && m.start >= from
            && m.end <= range.end
        {
            out.push_str(&text[from..m.start]);
            out.push_str(&named(index + 1));
            from = m.end;
        }
    }
    out.push_str(&text[from..range.end]);
    out
}

fn wrap_inline_code(slice: &str) -> String {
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
