#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Piece {
    Seed,
    Role,
    Host,
    Routing,
    Usage,
    Provenance,
    Id,
    Settling,
    Verdict,
    Ask,
    Settle,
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
    fn at(&self, level: Level) -> Option<f32> {
        match level {
            Level::Full => Some(self.full),
            Level::Short => self.short,
            Level::Icon => self.icon,
            Level::Hidden => None,
        }
    }
}

/// The order a headline gives up room in: the settling chip turns to its mark, then the
/// supervisor's chip, then Settle, then the ask chip cuts its subject and turns to its mark, or
/// the track of the agent's asks closes up. None hides.
pub(super) const HEADLINE_RANK: &[(Piece, Level)] = &[
    (Piece::Settling, Level::Icon),
    (Piece::Verdict, Level::Icon),
    (Piece::Settle, Level::Icon),
    (Piece::Ask, Level::Short),
    (Piece::Ask, Level::Icon),
];

/// The width a headline keeps for its title before its chips give up room.
pub(super) const TITLE_MINIMUM: f32 = 120.0;

/// The order a subline gives up room in: each step shrinks or hides one piece, until the row
/// fits.
pub(super) const SUBLINE_RANK: &[(Piece, Level)] = &[
    (Piece::Usage, Level::Hidden),
    (Piece::Id, Level::Hidden),
    (Piece::Provenance, Level::Icon),
    (Piece::Role, Level::Icon),
    (Piece::Routing, Level::Hidden),
    (Piece::Host, Level::Hidden),
    (Piece::Seed, Level::Icon),
    (Piece::Provenance, Level::Hidden),
    (Piece::Role, Level::Hidden),
    (Piece::Seed, Level::Hidden),
];

pub(super) struct Row<'a> {
    pub available: f32,
    pub gap: f32,
    pub fixed: &'a [f32],
    pub pieces: &'a [(Piece, Widths)],
    pub rank: &'a [(Piece, Level)],
    pub keep: &'a [Piece],
    pub gives_back: bool,
}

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
    let title_takes_the_spare = levels.contains(&(Piece::Seed, Level::Full));
    if row.gives_back && !title_takes_the_spare && used(&levels) <= row.available {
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

    const SUBLINE_GAP: f32 = 10.0;
    const SUBLINE: [(Piece, Widths); 6] = [
        (
            Piece::Seed,
            Widths {
                full: 220.0,
                short: None,
                icon: Some(16.0),
            },
        ),
        (
            Piece::Role,
            Widths {
                full: 80.0,
                short: None,
                icon: Some(22.0),
            },
        ),
        (
            Piece::Host,
            Widths {
                full: 70.0,
                short: None,
                icon: None,
            },
        ),
        (
            Piece::Usage,
            Widths {
                full: 40.0,
                short: None,
                icon: None,
            },
        ),
        (
            Piece::Id,
            Widths {
                full: 60.0,
                short: None,
                icon: None,
            },
        ),
        (
            Piece::Provenance,
            Widths {
                full: 160.0,
                short: None,
                icon: Some(14.0),
            },
        ),
    ];

    fn subline(available: f32, keep: &[Piece]) -> Vec<Level> {
        fit(&Row {
            available,
            gap: SUBLINE_GAP,
            fixed: &[],
            pieces: &SUBLINE,
            rank: SUBLINE_RANK,
            keep,
            gives_back: true,
        })
        .into_iter()
        .map(|(_, level)| level)
        .collect()
    }

    fn width(levels: &[Level]) -> f32 {
        let shown: Vec<f32> = SUBLINE
            .iter()
            .zip(levels)
            .filter_map(|((_, w), level)| w.at(*level))
            .collect();
        shown.iter().sum::<f32>() + SUBLINE_GAP * shown.len().saturating_sub(1) as f32
    }

    #[test]
    fn a_subline_gives_up_pieces_in_order_and_gives_some_back_once_the_seed_has_lost_its_title() {
        use Level::*;
        let cases: [(f32, [Level; 6]); 9] = [
            (680.0, [Full, Full, Full, Full, Full, Full]),
            (679.0, [Full, Full, Full, Hidden, Full, Full]),
            (629.0, [Full, Full, Full, Hidden, Hidden, Full]),
            (559.0, [Full, Full, Full, Hidden, Hidden, Icon]),
            (413.0, [Full, Icon, Full, Hidden, Hidden, Icon]),
            (345.0, [Full, Icon, Hidden, Hidden, Hidden, Icon]),
            (265.0, [Icon, Full, Full, Full, Hidden, Icon]),
            (80.0, [Icon, Icon, Hidden, Hidden, Hidden, Icon]),
            (20.0, [Icon, Hidden, Hidden, Hidden, Hidden, Hidden]),
        ];
        for (available, expected) in cases {
            let levels = subline(available, &[]);
            assert_eq!(levels, expected.to_vec(), "{available} points");
            assert!(width(&levels) <= available, "{available} points");
        }
        assert_eq!(subline(0.0, &[]), vec![Hidden; 6]);

        let without_a_seed = fit(&Row {
            available: 100.0,
            gap: SUBLINE_GAP,
            fixed: &[],
            pieces: &SUBLINE[2..4],
            rank: SUBLINE_RANK,
            keep: &[],
            gives_back: true,
        });
        assert_eq!(
            without_a_seed,
            vec![(Piece::Host, Full), (Piece::Usage, Hidden)]
        );
        let narrower = fit(&Row {
            available: 60.0,
            gap: SUBLINE_GAP,
            fixed: &[],
            pieces: &SUBLINE[2..4],
            rank: SUBLINE_RANK,
            keep: &[],
            gives_back: true,
        });
        assert_eq!(
            narrower,
            vec![(Piece::Host, Hidden), (Piece::Usage, Full)],
            "usage takes the room the machine left"
        );
    }

    #[test]
    fn an_offline_sessions_host_stays() {
        use Level::*;
        assert_eq!(
            subline(0.0, &[Piece::Host]),
            vec![Hidden, Hidden, Full, Hidden, Hidden, Hidden]
        );
    }

    const HEADLINE_GAP: f32 = 8.0;
    const HEADLINE_DOT: f32 = 6.0;
    const SETTLING: Widths = Widths {
        full: 150.0,
        short: None,
        icon: Some(24.0),
    };
    const ASK: Widths = Widths {
        full: 200.0,
        short: Some(140.0),
        icon: Some(24.0),
    };
    const TITLE_ROOM: f32 = HEADLINE_DOT + HEADLINE_GAP + TITLE_MINIMUM;

    fn headline(available: f32, pieces: &[(Piece, Widths)]) -> Vec<(Piece, Level)> {
        fit(&Row {
            available,
            gap: HEADLINE_GAP,
            fixed: &[HEADLINE_DOT, TITLE_MINIMUM],
            pieces,
            rank: HEADLINE_RANK,
            keep: &[],
            gives_back: false,
        })
    }

    #[test]
    fn a_headline_turns_settling_to_its_mark_then_cuts_the_ask_then_turns_it_to_its_mark() {
        use Level::*;
        let both = [(Piece::Settling, SETTLING), (Piece::Ask, ASK)];
        let g = HEADLINE_GAP;
        let cases = [
            (
                "everything fits",
                TITLE_ROOM + g + 150.0 + g + 200.0,
                [Full, Full],
            ),
            (
                "settling turns to an icon first",
                TITLE_ROOM + g + 150.0 + g + 199.0,
                [Icon, Full],
            ),
            (
                "then the ask subject is cut",
                TITLE_ROOM + g + 24.0 + g + 199.0,
                [Icon, Short],
            ),
            (
                "then the ask turns to an icon",
                TITLE_ROOM + g + 24.0 + g + 139.0,
                [Icon, Icon],
            ),
            (
                "the title minimum yields to signal icons, which stay",
                TITLE_ROOM,
                [Icon, Icon],
            ),
            (
                "no width at all still shows every signal",
                0.0,
                [Icon, Icon],
            ),
        ];
        for (name, available, [settling, ask]) in cases {
            assert_eq!(
                headline(available, &both),
                vec![(Piece::Settling, settling), (Piece::Ask, ask)],
                "{name}"
            );
        }
    }
}
