use rune::{Block, Mark, TextEdit};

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
        Block::Paragraph | Block::Code | Block::Rule => false,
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
        let inner = edit.text[inner_start..inner_end].to_owned();
        if inner.trim().is_empty() {
            return false;
        }
        let inner_len = inner.len();
        edit.set_selection(abs_open, focus);
        edit.insert(&inner);
        edit.set_selection(abs_open, abs_open + inner_len);
        edit.set_mark(mark.clone());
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

pub(super) fn to_markdown(edit: &TextEdit) -> String {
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

        let inline = render_inline(&edit.text, p.range.clone(), marks);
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

fn render_inline(text: &str, range: std::ops::Range<usize>, marks: &[rune::MarkRange]) -> String {
    if range.is_empty() {
        return String::new();
    }
    let relevant: Vec<&rune::MarkRange> = marks
        .iter()
        .filter(|m| m.end > range.start && m.start < range.end)
        .collect();
    if relevant.is_empty() {
        return text[range].to_owned();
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
        let slice = &text[a..b];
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
            wrap_inline_code(slice)
        } else {
            slice.to_owned()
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
