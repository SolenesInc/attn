use std::fmt::Write as _;
use std::ops::Range;

use attn_ui::system::{TABLE_CELL_PAD_X, table_cell_font};
use rune::TextEdit;

/// Minimum content width (excluding padding) for an all-empty column in edit mode,
/// matching `rune_kit::TableColumn::min` (48 pt) so newly added columns can be typed into.
const EMPTY_COL_MIN_CONTENT: f32 = 48.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Align {
    None,
    Left,
    Center,
    Right,
}

impl Align {
    fn parse(delimiter: &str) -> Self {
        let left = delimiter.starts_with(':');
        let right = delimiter.ends_with(':');
        match (left, right) {
            (true, true) => Self::Center,
            (false, true) => Self::Right,
            (true, false) => Self::Left,
            (false, false) => Self::None,
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::None | Self::Left => Self::Center,
            Self::Center => Self::Right,
            Self::Right => Self::Left,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::None | Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
        }
    }

    pub(crate) fn rune_align(self) -> rune::Align {
        match self {
            Self::None | Self::Left => rune::Align::Start,
            Self::Center => rune::Align::Center,
            Self::Right => rune::Align::End,
        }
    }

    fn write_delimiter(self, out: &mut String, width: usize) {
        let width = width.max(3);
        match self {
            Self::None => push_repeat(out, '-', width),
            Self::Left => {
                out.push(':');
                push_repeat(out, '-', width.saturating_sub(1).max(2));
            }
            Self::Center => {
                out.push(':');
                push_repeat(out, '-', width.saturating_sub(2).max(1));
                out.push(':');
            }
            Self::Right => {
                push_repeat(out, '-', width.saturating_sub(1).max(2));
                out.push(':');
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableModel {
    pub(crate) align: Vec<Align>,
    pub(crate) rows: Vec<Vec<String>>,
}

impl TableModel {
    pub(crate) fn parse(lines: &[String]) -> Option<Self> {
        if lines.iter().any(|l| l.starts_with([' ', '\t'])) {
            return None;
        }
        let head = lines.first().filter(|l| l.contains('|'))?;
        let delim = lines.get(1)?;
        let header = cells(head);
        let delim_cells = parse_delimiters(delim)?;
        let cols = header.len();
        if cols == 0 || delim_cells.len() != cols {
            return None;
        }
        let align = delim_cells.iter().map(|c| Align::parse(c)).collect();
        let mut rows = Vec::with_capacity(lines.len().saturating_sub(1));
        rows.push(header.into_iter().map(|c| unescape_cell(&c)).collect());
        for line in &lines[2..] {
            let raw = cells(line);
            if raw.len() > cols {
                return None;
            }
            let mut row: Vec<String> = raw.into_iter().map(|c| unescape_cell(&c)).collect();
            row.resize(cols, String::new());
            rows.push(row);
        }
        Some(Self { align, rows })
    }

    pub(crate) fn cols(&self) -> usize {
        self.align.len()
    }

    pub(crate) fn serialize(&self) -> String {
        let cols = self.cols();
        let mut widths = vec![3usize; cols];
        for row in &self.rows {
            for (c, w) in widths.iter_mut().enumerate() {
                let raw = row.get(c).map_or("", String::as_str);
                *w = (*w).max(escaped_char_len(raw));
            }
        }
        let row_est: usize = widths.iter().map(|w| w + 3).sum::<usize>() + 2;
        let mut out = String::with_capacity(row_est * (self.rows.len() + 1));
        write_row(&mut out, &self.rows[0], &widths, &self.align);
        out.push_str("\n|");
        for (c, align) in self.align.iter().enumerate() {
            out.push(' ');
            align.write_delimiter(&mut out, widths[c]);
            out.push_str(" |");
        }
        for row in &self.rows[1..] {
            out.push('\n');
            write_row(&mut out, row, &widths, &self.align);
        }
        out
    }

    fn add_row(&mut self, at: usize) -> usize {
        let index = at.clamp(1, self.rows.len());
        self.rows.insert(index, vec![String::new(); self.cols()]);
        index
    }

    fn remove_row(&mut self, row: usize) -> bool {
        if row == 0 || row >= self.rows.len() {
            return false;
        }
        self.rows.remove(row);
        true
    }

    fn add_col(&mut self, at: usize) -> usize {
        let index = at.min(self.cols());
        self.align.insert(index, Align::None);
        for row in &mut self.rows {
            row.insert(index, String::new());
        }
        index
    }

    fn remove_col(&mut self, col: usize) -> bool {
        if self.cols() <= 1 || col >= self.cols() {
            return false;
        }
        self.align.remove(col);
        for row in &mut self.rows {
            if col < row.len() {
                row.remove(col);
            }
        }
        true
    }

    fn cycle_align(&mut self, col: usize) -> bool {
        let Some(slot) = self.align.get_mut(col) else {
            return false;
        };
        *slot = slot.next();
        true
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TableEdit {
    pub(crate) block_id: u64,
    pub(crate) model: TableModel,
    pub(crate) row: usize,
    pub(crate) col: usize,
    pub(crate) cell: TextEdit,
    pub(crate) open_rev: u64,
    pub(crate) structure_rev: u64,
    pub(crate) synced_rev: u64,
    pub(crate) cell_edited: bool,
    pub(crate) dirty: bool,
    pub(crate) row_revs: Vec<u64>,
    pub(crate) col_rev: u64,
    row_widths: Vec<Vec<(f32, f32)>>,
    active_raw_fit: f32,
    pub(crate) col_widths: Vec<f32>,
    pub(crate) layout_width: f32,
}

impl TableEdit {
    pub(crate) fn new(
        block_id: u64,
        model: TableModel,
        row: usize,
        col: usize,
        synced_rev: u64,
        avail_width: f32,
    ) -> Self {
        let row_revs = vec![0; model.rows.len()];
        let row = row.min(model.rows.len().saturating_sub(1));
        let col = col.min(model.cols().saturating_sub(1));
        let cell = text_edit_at_end(&model.rows[row][col]);
        let row_widths = measure_table(&model);
        let active_raw_fit = measure_raw_fit(&cell.text, row == 0);
        let mut edit = Self {
            block_id,
            model,
            row,
            col,
            cell,
            open_rev: synced_rev,
            structure_rev: 0,
            synced_rev,
            cell_edited: false,
            dirty: false,
            row_revs,
            col_rev: 0,
            row_widths,
            active_raw_fit,
            col_widths: Vec::new(),
            layout_width: avail_width,
        };
        edit.col_widths = edit.layout_columns(avail_width);
        edit
    }

    pub(crate) fn layout_columns(&self, avail: f32) -> Vec<f32> {
        let cols = self.model.cols();
        if cols == 0 {
            return Vec::new();
        }
        let avail = if avail.is_finite() {
            avail.max(0.0)
        } else {
            0.0
        };
        let pad = 2.0 * TABLE_CELL_PAD_X;
        let mut natural = vec![0.0f32; cols];
        let mut fit = vec![0.0f32; cols];
        for row in &self.row_widths {
            for (c, &(n, f)) in row.iter().take(cols).enumerate() {
                natural[c] = natural[c].max(n);
                fit[c] = fit[c].max(f);
            }
        }
        for c in 0..cols {
            if natural[c] == 0.0 {
                natural[c] = EMPTY_COL_MIN_CONTENT;
                fit[c] = EMPTY_COL_MIN_CONTENT;
            }
            if c == self.col && self.active_raw_fit > fit[c] {
                fit[c] = self.active_raw_fit;
                natural[c] = natural[c].max(self.active_raw_fit);
            }
            natural[c] += pad;
            fit[c] += pad;
        }
        auto_layout(&natural, &fit, avail)
    }

    fn apply_widths(&mut self, avail_width: f32) {
        let next = self.layout_columns(avail_width);
        let changed = self.col_widths.len() != next.len()
            || self
                .col_widths
                .iter()
                .zip(&next)
                .any(|(a, b)| (a - b).abs() > 0.01);
        self.layout_width = avail_width;
        if changed {
            self.col_widths = next;
            self.col_rev = self.col_rev.wrapping_add(1);
        }
    }

    pub(crate) fn relayout_widths(&mut self, avail_width: f32) {
        if (self.layout_width - avail_width).abs() <= 0.5 {
            return;
        }
        self.apply_widths(avail_width);
    }

    pub(crate) fn sync_active_raw_fit(&mut self, avail_width: f32) {
        self.active_raw_fit = measure_raw_fit(&self.cell.text, self.row == 0);
        self.apply_widths(avail_width);
    }

    pub(crate) fn remeasure_active_cell(&mut self) {
        if let Some(value) = self.model.rows.get(self.row).and_then(|r| r.get(self.col))
            && let Some(slot) = self
                .row_widths
                .get_mut(self.row)
                .and_then(|r| r.get_mut(self.col))
        {
            *slot = measure_cell(value, self.row == 0);
        }
    }

    pub(crate) fn add_row(&mut self, at: usize) -> usize {
        let index = self.model.add_row(at);
        self.row_widths
            .insert(index, vec![(0.0, 0.0); self.model.cols()]);
        index
    }

    pub(crate) fn remove_row(&mut self, row: usize) -> bool {
        if !self.model.remove_row(row) {
            return false;
        }
        if row < self.row_widths.len() {
            self.row_widths.remove(row);
        }
        true
    }

    pub(crate) fn add_col(&mut self, at: usize) -> usize {
        let index = self.model.add_col(at);
        for row in &mut self.row_widths {
            row.insert(index.min(row.len()), (0.0, 0.0));
        }
        index
    }

    pub(crate) fn remove_col(&mut self, col: usize) -> bool {
        if !self.model.remove_col(col) {
            return false;
        }
        for row in &mut self.row_widths {
            if col < row.len() {
                row.remove(col);
            }
        }
        true
    }

    pub(crate) fn cycle_align(&mut self) -> bool {
        self.model.cycle_align(self.col)
    }

    pub(crate) fn select_cell(&mut self, row: usize, col: usize, avail_width: f32) {
        let trimmed = self.trim_active_cell();
        if self.cell_edited || trimmed {
            self.remeasure_active_cell();
        }
        let prev_row = self.row;
        self.row = row.min(self.model.rows.len().saturating_sub(1));
        self.col = col.min(self.model.cols().saturating_sub(1));
        self.bump_row(prev_row);
        self.bump_row(self.row);
        self.cell = text_edit_at_end(&self.model.rows[self.row][self.col]);
        self.cell_edited = false;
        self.active_raw_fit = measure_raw_fit(&self.cell.text, self.row == 0);
        self.apply_widths(avail_width);
    }

    pub(crate) fn trim_active_cell(&mut self) -> bool {
        if let Some(slot) = self
            .model
            .rows
            .get_mut(self.row)
            .and_then(|r| r.get_mut(self.col))
        {
            let trimmed = slot.trim();
            if trimmed.len() != slot.len() {
                *slot = trimmed.to_owned();
                self.bump_row(self.row);
                return true;
            }
        }
        false
    }

    pub(crate) fn bump_row(&mut self, row: usize) {
        if let Some(rev) = self.row_revs.get_mut(row) {
            *rev = rev.wrapping_add(1);
        }
    }

    pub(crate) fn bump_structure(&mut self) {
        self.row_revs.resize(self.model.rows.len(), 0);
        for rev in &mut self.row_revs {
            *rev = rev.wrapping_add(1);
        }
        self.structure_rev = self.structure_rev.wrapping_add(1);
    }

    pub(crate) fn matches_model(&self, other: &TableModel) -> bool {
        if self.model.align != other.align || self.model.rows.len() != other.rows.len() {
            return false;
        }
        for (r, (ours, theirs)) in self.model.rows.iter().zip(&other.rows).enumerate() {
            if ours.len() != theirs.len() {
                return false;
            }
            for (c, (a, b)) in ours.iter().zip(theirs).enumerate() {
                let left = if r == self.row && c == self.col {
                    a.trim()
                } else {
                    a.as_str()
                };
                if left != b.as_str() {
                    return false;
                }
            }
        }
        true
    }
}

fn text_edit_at_end(value: &str) -> TextEdit {
    let mut edit = TextEdit::new(value);
    let end = edit.text.len();
    edit.anchor = end;
    edit.focus = end;
    edit
}

fn measure_cell(raw: &str, header: bool) -> (f32, f32) {
    if raw.is_empty() {
        return (0.0, 0.0);
    }
    let font = table_cell_font(header);
    let shown = super::markdown::shown_inline(raw);
    let spans = super::view::spans(&shown, false, None);
    let (min, max) = rune::text::content_widths(&shown.text, &spans, font);
    (max + 0.01, min + 0.01)
}

fn measure_raw_fit(raw: &str, header: bool) -> f32 {
    if raw.is_empty() {
        return 0.0;
    }
    rune::text::content_widths(raw, &[], table_cell_font(header)).0 + 0.01
}

fn measure_table(model: &TableModel) -> Vec<Vec<(f32, f32)>> {
    let cols = model.cols();
    model
        .rows
        .iter()
        .enumerate()
        .map(|(r, row)| {
            row.iter()
                .take(cols)
                .map(|value| measure_cell(value, r == 0))
                .collect()
        })
        .collect()
}

fn auto_layout(natural: &[f32], fit: &[f32], avail: f32) -> Vec<f32> {
    let widest: f32 = natural.iter().sum();
    let narrowest: f32 = fit.iter().sum();
    if widest <= avail {
        let k = if widest > 0.0 { avail / widest } else { 1.0 };
        return natural.iter().map(|w| w * k).collect();
    }
    if narrowest >= avail || widest <= narrowest {
        return fit.to_vec();
    }
    let k = (avail - narrowest) / (widest - narrowest);
    natural
        .iter()
        .zip(fit)
        .map(|(w, f)| f + (w - f).max(0.0) * k)
        .collect()
}

fn br_tag_len(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.len() < 4
        || bytes[0] != b'<'
        || !bytes[1].eq_ignore_ascii_case(&b'b')
        || !bytes[2].eq_ignore_ascii_case(&b'r')
    {
        return None;
    }
    if !matches!(bytes[3], b'>' | b'/' | b' ' | b'\t') {
        return None;
    }
    let mut i = 3;
    while i < bytes.len() {
        if bytes[i] == b'>' {
            return Some(i + 1);
        }
        if bytes[i] == b'<' {
            return None;
        }
        i += 1;
    }
    None
}

fn has_closing_backticks(rest: &str, ticks: usize) -> bool {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            if run == ticks {
                return true;
            }
            i += run;
        } else {
            i += 1;
        }
    }
    false
}

fn unescape_cell(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    let mut code_ticks = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'|') {
            out.push('|');
            i += 2;
            continue;
        }
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            if code_ticks == 0 {
                if has_closing_backticks(&raw[i + run..], run) {
                    code_ticks = run;
                }
            } else if run == code_ticks {
                code_ticks = 0;
            }
            out.push_str(&raw[i..i + run]);
            i += run;
            continue;
        }
        if code_ticks == 0
            && let Some(len) = br_tag_len(&raw[i..])
        {
            out.push('\n');
            i += len;
            continue;
        }
        let ch = raw[i..].chars().next().expect("valid utf-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub(crate) fn escape_cell(value: &str) -> String {
    let trimmed = value.trim();
    let mut out = String::with_capacity(trimmed.len());
    write_escaped(&mut out, trimmed);
    out
}

fn write_escaped(out: &mut String, trimmed: &str) {
    let mut chars = trimmed.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                chars.next_if_eq(&'\n');
                let _ = out.write_str("<br>");
            }
            '\n' => {
                let _ = out.write_str("<br>");
            }
            '|' => {
                let _ = out.write_str(r"\|");
            }
            other => out.push(other),
        }
    }
}

fn escaped_char_len(value: &str) -> usize {
    let mut chars = value.trim().chars().peekable();
    let mut count = 0;
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                chars.next_if_eq(&'\n');
                count += 4;
            }
            '\n' => count += 4,
            '|' => count += 2,
            _ => count += 1,
        }
    }
    count
}

fn push_repeat(out: &mut String, ch: char, count: usize) {
    for _ in 0..count {
        out.push(ch);
    }
}

fn write_row(out: &mut String, row: &[String], widths: &[usize], align: &[Align]) {
    out.push('|');
    for (c, (&width, &col_align)) in widths.iter().zip(align).enumerate() {
        let trimmed = row.get(c).map_or("", String::as_str).trim();
        let len = escaped_char_len(trimmed);
        let pad = width.saturating_sub(len);
        out.push(' ');
        match col_align {
            Align::None | Align::Left => {
                write_escaped(out, trimmed);
                push_repeat(out, ' ', pad);
            }
            Align::Right => {
                push_repeat(out, ' ', pad);
                write_escaped(out, trimmed);
            }
            Align::Center => {
                let left = pad / 2;
                push_repeat(out, ' ', left);
                write_escaped(out, trimmed);
                push_repeat(out, ' ', pad - left);
            }
        }
        out.push_str(" |");
    }
}

pub(crate) fn cell_key(editor_key: &str, block_id: u64, row: usize, col: usize) -> String {
    format!("{editor_key}.table.{block_id}.cell.{row}.{col}")
}

pub(crate) fn cell_spans(line: &str) -> Vec<Range<usize>> {
    let leading = line.len() - line.trim_start().len();
    let trimmed_end = line.trim_end().len();
    let mut start = leading.min(trimmed_end);
    if line.get(start..start + 1) == Some("|") {
        start += 1;
    }
    let body = &line[..trimmed_end];
    let mut spans = Vec::new();
    let mut i = start;
    while i < body.len() {
        let Some(rel) = body[i..].find('|') else {
            break;
        };
        let pipe = i + rel;
        if !body[..pipe].ends_with('\\') {
            spans.push(trim_span(body, start..pipe));
            start = pipe + 1;
        }
        i = pipe + 1;
    }
    let last = trim_span(body, start..trimmed_end);
    if spans.is_empty() || !last.is_empty() {
        spans.push(last);
    }
    spans
}

fn trim_span(line: &str, range: Range<usize>) -> Range<usize> {
    let slice = &line[range.clone()];
    let lead = slice.len() - slice.trim_start().len();
    let trail = slice.len() - slice.trim_end().len();
    let start = (range.start + lead).min(range.end);
    let end = range.end.saturating_sub(trail).max(start);
    start..end
}

pub(crate) fn cell_selection_in_line(
    line: &str,
    col: usize,
    unescaped: Range<usize>,
) -> Option<Range<usize>> {
    if unescaped.start >= unescaped.end {
        return None;
    }
    let span = cell_spans(line).into_iter().nth(col)?;
    let raw = &line[span.clone()];
    let mut u_pos = 0usize;
    let mut r_pos = 0usize;
    let mut mapped_start = None;
    let mut mapped_end = None;
    let bytes = raw.as_bytes();
    let mut code_ticks = 0usize;
    while r_pos < raw.len() {
        if mapped_start.is_none() && u_pos >= unescaped.start {
            mapped_start = Some(span.start + r_pos);
        }
        let (r_step, u_step) = if bytes[r_pos] == b'\\' && bytes.get(r_pos + 1) == Some(&b'|') {
            (2, 1)
        } else if bytes[r_pos] == b'`' {
            let run = bytes[r_pos..].iter().take_while(|&&b| b == b'`').count();
            if code_ticks == 0 {
                if has_closing_backticks(&raw[r_pos + run..], run) {
                    code_ticks = run;
                }
            } else if run == code_ticks {
                code_ticks = 0;
            }
            (run, run)
        } else if code_ticks == 0
            && let Some(br_len) = br_tag_len(&raw[r_pos..])
        {
            (br_len, 1)
        } else {
            let ch_len = raw[r_pos..].chars().next()?.len_utf8();
            (ch_len, ch_len)
        };
        r_pos += r_step;
        u_pos += u_step;
        if mapped_end.is_none() && u_pos >= unescaped.end {
            mapped_end = Some(span.start + r_pos);
            break;
        }
    }
    let start = mapped_start?;
    let end = mapped_end.unwrap_or(span.end);
    (start < end).then_some(start..end)
}

fn cells(line: &str) -> Vec<String> {
    cell_spans(line)
        .into_iter()
        .map(|r| line[r].to_owned())
        .collect()
}

fn parse_delimiters(line: &str) -> Option<Vec<String>> {
    if !line.contains('-') {
        return None;
    }
    let parsed = cells(line);
    parsed
        .iter()
        .all(|c| {
            let dashes = c.trim_matches(':');
            !dashes.is_empty() && dashes.chars().all(|ch| ch == '-')
        })
        .then_some(parsed)
}

pub(crate) fn table_at(lines: &[String], at: usize) -> Option<Range<usize>> {
    let head = lines.get(at).filter(|l| l.contains('|'))?;
    let header_len = cells(head).len();
    if parse_delimiters(lines.get(at + 1)?)?.len() != header_len {
        return None;
    }
    let end = (at + 2..lines.len())
        .find(|&i| !lines[i].contains('|') || lines[i].trim().is_empty())
        .unwrap_or(lines.len());
    Some(at..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(doc: &str) -> Vec<String> {
        doc.split('\n').map(str::to_owned).collect()
    }

    #[test]
    fn a_table_spans_its_header_delimiter_and_rows() {
        assert_eq!(
            table_at(&lines("| a | b |\n| --- | :-: |\n| 1 | 2 |"), 0),
            Some(0..3)
        );
        assert_eq!(
            table_at(
                &lines("| a | b | c | d |\n| --- | :-- | --: | :-: |\n| 1 | 2 | 3 | 4 |"),
                0,
            ),
            Some(0..3)
        );
        assert_eq!(
            table_at(&lines("| a |\n| --- |\n| **x** |\n\nafter"), 0),
            Some(0..3)
        );
    }

    #[test]
    fn a_pipe_after_a_backslash_stays_in_its_cell_as_pulldown_cmark_reads_it() {
        let delimiter = |cols: usize| format!("|{}|", vec![" --- "; cols].join("|"));
        for (row, cols) in [
            (r"| a\|b | important |", 2),
            (r"a\|b | important", 2),
            (r"| x\\|y | z |", 2),
            (r"| `x|y` | z |", 3),
            (r"| a | b\|", 2),
            ("| a | |", 2),
        ] {
            let matched = format!("{row}\n{}", delimiter(cols));
            let mismatched = format!("{row}\n{}", delimiter(cols + 1));
            assert_eq!(table_at(&lines(&matched), 0), Some(0..2), "{row:?}");
            assert_eq!(table_at(&lines(&mismatched), 0), None, "{row:?}");
        }
    }

    #[test]
    fn lines_that_are_not_a_well_formed_table_are_none() {
        for doc in [
            "| a | b |\n| --- |\n| 1 | 2 |",
            "| a |\nno delimiter",
            "plain\n| --- |",
            "| a |",
        ] {
            assert_eq!(table_at(&lines(doc), 0), None, "{doc:?}");
        }
        assert!(cell_spans("   ").len() == 1);
    }

    #[test]
    fn model_round_trips_alignments_escaped_pipes_and_rejects_lossy_shapes() {
        let input =
            "| Name | Score | Expr |\n| :--- | :---: | ---: |\n| Ada | 10 |\n| Lin | 9 | `x\\|y` |";
        let model = TableModel::parse(&lines(input)).expect("valid table");
        assert_eq!(model.align, vec![Align::Left, Align::Center, Align::Right]);
        assert_eq!(
            model.rows,
            vec![
                vec!["Name", "Score", "Expr"],
                vec!["Ada", "10", ""],
                vec!["Lin", "9", "`x|y`"],
            ]
        );
        let serialized = model.serialize();
        let reparsed = TableModel::parse(&lines(&serialized)).expect("reparsed table");
        assert_eq!(reparsed, model);
        assert!(serialized.contains(r"`x\|y`"));
        assert!(serialized.contains(":---:"));
        assert!(serialized.contains("-----:"));

        let mixed = TableModel::parse(&lines("| A | B |\n| :--- | --- |\n| 1 | 2 |")).unwrap();
        assert_eq!(mixed.align, vec![Align::Left, Align::None]);
        let delimiter_row = mixed.serialize().lines().nth(1).unwrap().to_owned();
        assert_eq!(delimiter_row, "| :-- | --- |");
        assert_eq!(
            TableModel::parse(&lines(&mixed.serialize())).unwrap(),
            mixed
        );

        assert_eq!(
            TableModel::parse(&lines("| A | B |\n| --- | --- |\n| 1 | 2 | extra |")),
            None
        );
        assert_eq!(
            TableModel::parse(&lines("  | A | B |\n  | --- | --- |\n  | 1 | 2 |")),
            None
        );
    }

    #[test]
    fn model_mutations_preserve_surviving_cells_and_alignments() {
        let mut model = TableModel::parse(&lines(
            "| A | B | C |\n| :--- | :---: | ---: |\n| r1a | r1b | r1c |\n| r2a | r2b | r2c |",
        ))
        .unwrap();
        assert!(!model.remove_row(0));
        assert!(model.remove_row(1));
        assert_eq!(
            model.rows,
            vec![vec!["A", "B", "C"], vec!["r2a", "r2b", "r2c"]]
        );
        assert_eq!(model.add_row(1), 1);
        model.rows[1][0] = "mid".into();
        assert!(model.remove_col(1));
        assert_eq!(model.align, vec![Align::Left, Align::Right]);
        assert_eq!(
            model.rows,
            vec![vec!["A", "C"], vec!["mid", ""], vec!["r2a", "r2c"]]
        );
        assert!(model.cycle_align(0));
        assert_eq!(model.align[0], Align::Center);
        assert!(model.remove_col(0));
        assert!(!model.remove_col(0));
    }

    #[test]
    fn cell_selection_maps_unescaped_offsets_back_to_escaped_markdown_bytes() {
        let line = r"| café\|ok | `x\|y` value |";
        let cases = [
            (0, 0.."café".len(), Some("café")),
            (0, "café".len().."café|ok".len(), Some(r"\|ok")),
            (0, "caf".len().."café|o".len(), Some(r"é\|o")),
            (1, 0..5, Some(r"`x\|y`")),
            (1, 6..11, Some("value")),
            (1, 3..3, None),
            (2, 0..1, None),
        ];
        for (col, range, want) in cases {
            let got = cell_selection_in_line(line, col, range.clone()).map(|r| &line[r]);
            assert_eq!(got, want, "col={col} range={range:?}");
        }
    }

    #[test]
    fn br_tags_round_trip_outside_inline_code_and_map_cell_selections() {
        let cases = [
            ("a<br>b", "a\nb", "a<br>b"),
            ("a<br/>b<BR />c", "a\nb\nc", "a<br>b<br>c"),
            ("`<br>`", "`<br>`", "`<br>`"),
            (
                "`` `<br>` ``<br>next",
                "`` `<br>` ``\nnext",
                "`` `<br>` ``<br>next",
            ),
            ("it`s<br>ok", "it`s\nok", "it`s<br>ok"),
            (r"a\|b<br>c", "a|b\nc", r"a\|b<br>c"),
        ];
        for (raw, parsed, serialized) in cases {
            let doc = format!("| H |\n| --- |\n| {raw} |");
            let model = TableModel::parse(&lines(&doc)).expect("valid table");
            assert_eq!(model.rows[1][0], parsed, "raw={raw:?}");
            assert_eq!(escape_cell(&model.rows[1][0]), serialized, "raw={raw:?}");
            let reparsed = TableModel::parse(&lines(&model.serialize())).expect("reparsed");
            assert_eq!(reparsed, model, "round-trip raw={raw:?}");
        }

        let line = "| first<br />second | `<br>`<br>tail |";
        assert_eq!(
            cell_selection_in_line(line, 0, "first\n".len().."first\nsecond".len())
                .map(|r| &line[r]),
            Some("second")
        );
        assert_eq!(
            cell_selection_in_line(line, 0, "first".len().."first\ns".len()).map(|r| &line[r]),
            Some("<br />s")
        );
        assert_eq!(
            cell_selection_in_line(line, 1, "`<br>`\n".len().."`<br>`\ntail".len())
                .map(|r| &line[r]),
            Some("tail")
        );
    }
}
