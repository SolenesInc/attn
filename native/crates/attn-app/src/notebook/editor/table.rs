//! Detects the line range of a GFM table so the editor collapses it through `rune_kit::Markdown`
//! while the selection is outside it.

use std::ops::Range;

/// The cells of a table line: its text between pipes, trimmed, the outer pipes optional. A
/// pipe right after a backslash is text in its cell, as pulldown-cmark reads it.
fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut start = 0;
    for (i, _) in line.match_indices('|') {
        if !line[..i].ends_with('\\') {
            cells.push(line[start..i].trim().to_owned());
            start = i + 1;
        }
    }
    let last = line[start..].trim();
    if cells.is_empty() || !last.is_empty() {
        cells.push(last.to_owned());
    }
    cells
}

fn delimiter_count(line: &str) -> Option<usize> {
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
        .then_some(parsed.len())
}

/// The line range of the table starting at line `at`: a line with a pipe, then a delimiter row
/// with as many cells, then every following line with a pipe.
pub(crate) fn table_at(lines: &[String], at: usize) -> Option<Range<usize>> {
    let head = lines.get(at).filter(|l| l.contains('|'))?;
    let header_len = cells(head).len();
    if delimiter_count(lines.get(at + 1)?)? != header_len {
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
    }
}
