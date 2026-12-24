use attn_livedoc::textdiff;
use attn_protocol::ReviewRow;
use attn_rt::golang::tolerant_text;

/// Bounds the search steps of one diff. Measured on 2026-11-10 on the user's Mac: a 5,000-line file rewritten whole takes
/// 20M steps (46 ms), a 50,000-line file with a tenth of its lines changed 46M (89 ms); half of that file changed would
/// take seconds. Past the budget the rest of the diff is one replaced block, and the caller says so.
pub(super) const DIFF_BUDGET: usize = 100_000_000;

/// Bytes, so that two texts which differ only in what is not UTF-8 are not the same.
pub(super) type Line<'a> = &'a [u8];

/// Where the lines of one text are in another. Lines count from 1, and 0 is none.
pub(super) struct LineMap {
    kept: Vec<usize>,
    lo: Vec<usize>,
    hi: Vec<usize>,
    length: usize,
    pub(super) complete: bool,
}

impl LineMap {
    pub(super) fn new(from: &[Line], to: &[Line]) -> LineMap {
        let (from_changed, to_changed, complete) = textdiff::changed(from, to, DIFF_BUDGET);
        let mut map = LineMap {
            kept: vec![0; from.len()],
            lo: vec![0; from.len()],
            hi: vec![0; from.len()],
            length: to.len(),
            complete,
        };
        let (mut i, mut j) = (0, 0);
        loop {
            let (i0, j0) = (i, j);
            while i < from.len() && from_changed[i] {
                i += 1;
            }
            while j < to.len() && to_changed[j] {
                j += 1;
            }
            map.lo[i0..i].fill(j0 + 1);
            map.hi[i0..i].fill(j);
            if i >= from.len() || j >= to.len() {
                return map;
            }
            map.kept[i] = j + 1;
            i += 1;
            j += 1;
        }
    }

    /// The lines that show `from..=to`, which are inside the text, in the other text. A range whose lines are all gone
    /// maps to the one line where they were. None when the other text is empty, so no line shows them.
    pub(super) fn span(&self, from: usize, to: usize) -> Option<(usize, usize)> {
        if self.length == 0 {
            return None;
        }
        let (mut start, mut end) = (self.kept[from - 1], self.kept[to - 1]);
        if start == 0 {
            start = self.lo[from - 1];
        }
        if end == 0 {
            end = self.hi[to - 1];
        }
        if end < start {
            start = start.max(1).min(self.length);
            end = start;
        }
        Some((start, end))
    }
}

pub(super) fn shown(line: Line) -> String {
    tolerant_text(line).into_owned()
}

pub(super) fn wire(line: usize) -> i64 {
    line as i64
}

pub(super) fn removed(line: usize, text: Line) -> ReviewRow {
    ReviewRow {
        kind: "-".into(),
        old: Some(wire(line)),
        text: shown(text),
        ..ReviewRow::default()
    }
}

pub(super) fn unchanged(line: usize, text: Line) -> ReviewRow {
    ReviewRow {
        kind: " ".into(),
        now: Some(wire(line)),
        text: shown(text),
        ..ReviewRow::default()
    }
}

/// Gives each row its line at head, where it has one.
pub(super) fn with_heads(
    rows: &mut [ReviewRow],
    base: Option<&[Line]>,
    head: Option<&[Line]>,
    head_to_now: Option<&LineMap>,
) {
    let Some(head) = head else {
        return;
    };
    let mut now_to_head = vec![0; head_to_now.map_or(0, |map| map.length)];
    for (line, &kept) in head_to_now
        .iter()
        .flat_map(|map| map.kept.iter().enumerate())
    {
        if kept > 0 {
            now_to_head[kept - 1] = line + 1;
        }
    }
    let base_to_head = base.map_or_else(Vec::new, |base| LineMap::new(base, head).kept);
    for row in rows {
        let line = match (row.now, row.old) {
            (Some(now), _) => now_to_head.get(now as usize - 1),
            (None, Some(old)) => base_to_head.get(old as usize - 1),
            (None, None) => None,
        };
        row.head = line.filter(|&&line| line > 0).map(|&line| wire(line));
    }
}

/// The lines `from..=to` of now with what was removed among them, and whether the diff kept to its budget.
pub(super) fn rows(base: &[Line], now: &[Line], from: usize, to: usize) -> (Vec<ReviewRow>, bool) {
    let (base_changed, now_changed, complete) = textdiff::changed(base, now, DIFF_BUDGET);
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < base.len() || j < now.len() {
        let line = j + 1;
        let is_shown = line >= from && line <= to;
        if i < base.len() && base_changed[i] {
            if is_shown || line == to + 1 {
                out.push(removed(i + 1, base[i]));
            }
            i += 1;
            continue;
        }
        let is_added = j < now.len() && now_changed[j];
        if is_shown {
            let row = unchanged(line, now[j]);
            out.push(match is_added {
                true => ReviewRow {
                    kind: "+".into(),
                    ..row
                },
                false => ReviewRow {
                    old: Some(wire(i + 1)),
                    ..row
                },
            });
        }
        j += 1;
        if !is_added {
            i += 1;
        }
    }
    (out, complete)
}
