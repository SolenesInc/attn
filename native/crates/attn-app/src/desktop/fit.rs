#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Piece {
    Plot,
    Role,
    Host,
    Routing,
    Usage,
    Provenance,
    Settling,
    Verdict,
    Ask,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Level {
    Full,
    Short,
    Icon,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Widths {
    pub full: f32,
    pub short: Option<f32>,
    pub icon: Option<f32>,
}

impl Widths {
    pub(super) fn at(&self, level: Level) -> Option<f32> {
        match level {
            Level::Full => Some(self.full),
            Level::Short => self.short,
            Level::Icon => self.icon,
            Level::Hidden => None,
        }
    }
}

/// The order an agent's headline gives up room in: each step shrinks or hides one piece, until
/// the line fits. No step hides a signal: settling, the supervisor's verdict and the ask end as
/// their marks.
pub(super) const HEADLINE_RANK: &[(Piece, Level)] = &[
    (Piece::Routing, Level::Hidden),
    (Piece::Settling, Level::Icon),
    (Piece::Host, Level::Short),
    (Piece::Role, Level::Icon),
    (Piece::Host, Level::Hidden),
    (Piece::Ask, Level::Short),
    (Piece::Verdict, Level::Icon),
    (Piece::Ask, Level::Icon),
    (Piece::Role, Level::Hidden),
];

/// The order the line under it gives up room in.
pub(super) const SUBLINE_RANK: &[(Piece, Level)] = &[
    (Piece::Usage, Level::Hidden),
    (Piece::Provenance, Level::Short),
    (Piece::Plot, Level::Short),
    (Piece::Host, Level::Short),
    (Piece::Provenance, Level::Icon),
    (Piece::Plot, Level::Hidden),
    (Piece::Provenance, Level::Hidden),
];

pub(super) struct Row<'a> {
    pub available: f32,
    pub gap: f32,
    pub fixed: &'a [f32],
    pub pieces: &'a [(Piece, Widths)],
    pub rank: &'a [(Piece, Level)],
    pub keep: &'a [Piece],
}

/// The level of each piece that fits the line. Once it fits, pieces that gave up room take back
/// what is left, the last to give up first.
pub(super) fn fit(row: &Row) -> Vec<(Piece, Level)> {
    let mut levels: Vec<(Piece, Level)> =
        row.pieces.iter().map(|(p, _)| (*p, Level::Full)).collect();
    let used = |levels: &[(Piece, Level)]| {
        let shown: Vec<f32> = row
            .pieces
            .iter()
            .zip(levels)
            .filter_map(|((_, widths), (_, level))| widths.at(*level))
            .collect();
        let items = row.fixed.len() + shown.len();
        row.fixed.iter().sum::<f32>()
            + shown.iter().sum::<f32>()
            + row.gap * items.saturating_sub(1) as f32
    };
    let mut given_up: Vec<(usize, Level)> = Vec::new();
    for &(piece, level) in row.rank {
        if used(&levels) <= row.available {
            break;
        }
        let Some(i) = row.pieces.iter().position(|(p, _)| *p == piece) else {
            continue;
        };
        let allowed = match level {
            Level::Hidden => !row.keep.contains(&piece),
            _ => row.pieces[i].1.at(level).is_some(),
        };
        if allowed {
            given_up.push((i, levels[i].1));
            levels[i].1 = level;
        }
    }
    if used(&levels) <= row.available {
        for (i, before) in given_up.into_iter().rev() {
            let after = levels[i].1;
            levels[i].1 = before;
            if used(&levels) > row.available {
                levels[i].1 = after;
            }
        }
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::*;
    use Level::*;

    const GAP: f32 = 10.0;
    const NAME: f32 = 100.0;

    const fn wide(full: f32, short: Option<f32>, icon: Option<f32>) -> Widths {
        Widths { full, short, icon }
    }

    const HEADLINE: [(Piece, Widths); 6] = [
        (Piece::Role, wide(80.0, None, Some(20.0))),
        (Piece::Routing, wide(90.0, None, None)),
        (Piece::Host, wide(70.0, Some(50.0), None)),
        (Piece::Settling, wide(150.0, None, Some(20.0))),
        (Piece::Verdict, wide(120.0, None, Some(20.0))),
        (Piece::Ask, wide(200.0, Some(140.0), Some(20.0))),
    ];

    const SUBLINE: [(Piece, Widths); 3] = [
        (Piece::Plot, wide(80.0, Some(20.0), None)),
        (Piece::Provenance, wide(150.0, Some(60.0), Some(20.0))),
        (Piece::Usage, wide(40.0, None, None)),
    ];

    fn levels(
        available: f32,
        pieces: &[(Piece, Widths)],
        rank: &[(Piece, Level)],
        keep: &[Piece],
    ) -> Vec<Level> {
        let levels = fit(&Row {
            available,
            gap: GAP,
            fixed: &[NAME],
            pieces,
            rank,
            keep,
        });
        levels.into_iter().map(|(_, level)| level).collect()
    }

    #[test]
    fn a_headline_gives_up_routing_first_and_ends_with_every_signal_as_its_mark() {
        let cases = [
            (870.0, [Full, Full, Full, Full, Full, Full]),
            (869.0, [Full, Hidden, Full, Full, Full, Full]),
            (769.0, [Full, Full, Full, Icon, Full, Full]),
            (639.0, [Full, Hidden, Short, Icon, Full, Full]),
            (599.0, [Icon, Hidden, Full, Icon, Full, Full]),
            (200.0, [Hidden, Hidden, Hidden, Icon, Icon, Icon]),
            (0.0, [Hidden, Hidden, Hidden, Icon, Icon, Icon]),
        ];
        for (available, expected) in cases {
            assert_eq!(
                levels(available, &HEADLINE, HEADLINE_RANK, &[]),
                expected,
                "{available} points"
            );
        }
    }

    #[test]
    fn a_subline_gives_up_usage_first_and_then_words_before_marks() {
        let cases = [
            (400.0, [Full, Full, Full]),
            (399.0, [Full, Full, Hidden]),
            (349.0, [Full, Short, Full]),
            (269.0, [Full, Short, Hidden]),
            (259.0, [Short, Short, Full]),
            (209.0, [Short, Short, Hidden]),
            (169.0, [Short, Icon, Hidden]),
            (159.0, [Hidden, Icon, Hidden]),
            (129.0, [Hidden, Hidden, Hidden]),
        ];
        for (available, expected) in cases {
            assert_eq!(
                levels(available, &SUBLINE, SUBLINE_RANK, &[]),
                expected,
                "{available} points"
            );
        }
    }

    #[test]
    fn a_kept_piece_shrinks_but_never_goes() {
        assert_eq!(
            levels(0.0, &HEADLINE, HEADLINE_RANK, &[Piece::Host, Piece::Role]),
            [Icon, Hidden, Short, Icon, Icon, Icon]
        );
        assert_eq!(
            levels(0.0, &SUBLINE, SUBLINE_RANK, &[Piece::Usage]),
            [Hidden, Hidden, Full]
        );
    }
}
