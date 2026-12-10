//! Detects, parses, mutates, and serializes GFM pipe tables for both collapsed markdown display
//! and the inline WYSIWYG grid editor.

use std::fmt::Write as _;
use std::ops::Range;

use rune::TextEdit;

/// Column alignment encoded in a GFM table's delimiter row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Align {
    /// A delimiter cell with no colon, which a renderer draws unaligned.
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

/// Parsed GFM pipe table stored as column alignments plus unescaped cells (`rows[0]` is the header).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableModel {
    pub(crate) align: Vec<Align>,
    pub(crate) rows: Vec<Vec<String>>,
}

impl TableModel {
    /// Parses an unindented GFM table whose rows do not exceed the header's column count.
    /// Returns `None` for indented or excess-column rows so editing falls back to raw markdown
    /// without dropping content or indentation.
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

    pub(crate) fn add_row(&mut self, at: usize) -> usize {
        let index = at.clamp(1, self.rows.len());
        self.rows.insert(index, vec![String::new(); self.cols()]);
        index
    }

    pub(crate) fn remove_row(&mut self, row: usize) -> bool {
        if row == 0 || row >= self.rows.len() {
            return false;
        }
        self.rows.remove(row);
        true
    }

    pub(crate) fn add_col(&mut self, at: usize) -> usize {
        let index = at.min(self.cols());
        self.align.insert(index, Align::None);
        for row in &mut self.rows {
            row.insert(index, String::new());
        }
        index
    }

    pub(crate) fn remove_col(&mut self, col: usize) -> bool {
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

    pub(crate) fn cycle_align(&mut self, col: usize) -> bool {
        let Some(slot) = self.align.get_mut(col) else {
            return false;
        };
        *slot = slot.next();
        true
    }
}

/// Active inline grid editing state for the table anchored at `block_id`.
#[derive(Clone, Debug)]
pub(crate) struct TableEdit {
    pub(crate) block_id: u64,
    pub(crate) model: TableModel,
    pub(crate) row: usize,
    pub(crate) col: usize,
    pub(crate) cell: TextEdit,
    pub(crate) synced_rev: u64,
    pub(crate) cell_edited: bool,
    pub(crate) dirty: bool,
    pub(crate) row_revs: Vec<u64>,
    pub(crate) col_rev: u64,
}

impl TableEdit {
    pub(crate) fn new(
        block_id: u64,
        model: TableModel,
        row: usize,
        col: usize,
        synced_rev: u64,
    ) -> Self {
        let row_revs = vec![0; model.rows.len()];
        let row = row.min(model.rows.len().saturating_sub(1));
        let col = col.min(model.cols().saturating_sub(1));
        let cell = text_edit_at_end(&model.rows[row][col]);
        Self {
            block_id,
            model,
            row,
            col,
            cell,
            synced_rev,
            cell_edited: false,
            dirty: false,
            row_revs,
            col_rev: 0,
        }
    }

    pub(crate) fn select_cell(&mut self, row: usize, col: usize) {
        self.trim_active_cell();
        let prev_row = self.row;
        self.row = row.min(self.model.rows.len().saturating_sub(1));
        self.col = col.min(self.model.cols().saturating_sub(1));
        self.bump_row(prev_row);
        self.bump_row(self.row);
        self.cell = text_edit_at_end(&self.model.rows[self.row][self.col]);
        self.cell_edited = false;
    }

    pub(crate) fn trim_active_cell(&mut self) {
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
            }
        }
    }

    pub(crate) fn bump_row(&mut self, row: usize) {
        if let Some(rev) = self.row_revs.get_mut(row) {
            *rev = rev.wrapping_add(1);
        }
    }

    pub(crate) fn bump_all(&mut self) {
        self.row_revs.resize(self.model.rows.len(), 0);
        for rev in &mut self.row_revs {
            *rev = rev.wrapping_add(1);
        }
        self.col_rev = self.col_rev.wrapping_add(1);
    }

    /// True when `other` represents the same table content (comparing the active cell trimmed to
    /// match markdown serialization) so unrelated remote edits leave typing state undisturbed.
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

fn unescape_cell(raw: &str) -> String {
    raw.replace(r"\|", "|")
}

/// Flattens line breaks, trims outer whitespace, and escapes pipe separators for a GFM table cell.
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
                out.push(' ');
            }
            '\n' => out.push(' '),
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
                count += 1;
            }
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

/// Byte spans of each trimmed cell within `line`, following pulldown-cmark's pipe splitting.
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

/// Maps a UTF-8 byte range in cell `col`'s unescaped text back to its byte range inside `line`.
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
    while r_pos < raw.len() {
        if mapped_start.is_none() && u_pos >= unescaped.start {
            mapped_start = Some(span.start + r_pos);
        }
        let (r_step, u_step) = if bytes[r_pos] == b'\\' && bytes.get(r_pos + 1) == Some(&b'|') {
            (2, 1)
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

/// The cells of a table line: its text between pipes, trimmed, the outer pipes optional. A
/// pipe right after a backslash is text in its cell, as pulldown-cmark reads it.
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

/// The line range of the table starting at line `at`: a line with a pipe, then a delimiter row
/// with as many cells, then every following line with a pipe.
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
}
