//! Module code's time for each change to stored data in real use: applying the change, placing the
//! items it touched over as many turns as that takes, and building the rows that moved. Times
//! fall into buckets one percent apart, so a day of changes keeps the same few kilobytes.

/// The shortest time a bucket holds, in milliseconds; shorter times count in the first bucket.
const LOW_MS: f64 = 1e-4;
const STEP: f64 = 1.01;
/// Buckets up to ten seconds, past any change a turn's slice allows.
const BUCKETS: usize = 1_852;

#[derive(Clone, Copy, Debug, Default)]
struct Open {
    ms: f64,
    changes: u64,
    settled: bool,
}

pub(crate) struct ChangeTimes {
    counts: Vec<u64>,
    samples: u64,
    changes: u64,
    worst_ms: f64,
    open: Option<Open>,
}

impl Default for ChangeTimes {
    fn default() -> ChangeTimes {
        ChangeTimes {
            counts: vec![0; BUCKETS],
            samples: 0,
            changes: 0,
            worst_ms: 0.0,
            open: None,
        }
    }
}

/// The time module code spent per change since the window started, in milliseconds. A change
/// that arrived before the one before it was placed counts with it, so `changes` can pass
/// `samples`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChangeSummary {
    pub samples: u64,
    pub changes: u64,
    pub median_ms: f64,
    pub p99_ms: f64,
    pub worst_ms: f64,
}

impl ChangeTimes {
    /// A change arrived and took `ms` to apply; a change before it that was placed ends there.
    pub(crate) fn changed(&mut self, ms: f64) {
        if self.open.is_some_and(|open| open.settled) {
            self.close();
        }
        let open = self.open.get_or_insert_with(Open::default);
        open.ms += ms;
        open.changes += 1;
        open.settled = false;
    }

    /// A turn placed items for `ms`; `waiting` says whether items still wait.
    pub(crate) fn placed(&mut self, ms: f64, waiting: bool) {
        if let Some(open) = self.open.as_mut() {
            open.ms += ms;
            open.settled = !waiting;
        }
    }

    /// Rows were built for `ms` since the last turn; a change whose items were all placed ends
    /// with them.
    pub(crate) fn built(&mut self, ms: f64) {
        if let Some(open) = self.open.as_mut() {
            open.ms += ms;
            if open.settled {
                self.close();
            }
        }
    }

    fn close(&mut self) {
        let Some(open) = self.open.take() else { return };
        self.samples += 1;
        self.changes += open.changes;
        self.worst_ms = self.worst_ms.max(open.ms);
        self.counts[bucket(open.ms)] += 1;
    }

    pub(crate) fn summary(&self) -> ChangeSummary {
        let at = |share: f64| -> f64 {
            if self.samples == 0 {
                return 0.0;
            }
            let rank = ((self.samples as f64 * share).ceil() as u64).max(1);
            let mut seen = 0;
            for (i, count) in self.counts.iter().enumerate() {
                seen += count;
                if seen >= rank {
                    return middle(i).min(self.worst_ms);
                }
            }
            self.worst_ms
        };
        ChangeSummary {
            samples: self.samples,
            changes: self.changes,
            median_ms: at(0.5),
            p99_ms: at(0.99),
            worst_ms: self.worst_ms,
        }
    }
}

fn bucket(ms: f64) -> usize {
    if ms <= LOW_MS {
        return 0;
    }
    ((ms / LOW_MS).ln() / STEP.ln())
        .floor()
        .min((BUCKETS - 1) as f64) as usize
}

fn middle(bucket: usize) -> f64 {
    LOW_MS * STEP.powf(bucket as f64 + 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Case {
        name: &'static str,
        steps: &'static [Step],
        samples: u64,
        changes: u64,
        worst_ms: f64,
    }

    enum Step {
        Changed(f64),
        Placed(f64, bool),
        Built(f64),
    }
    use Step::*;

    #[test]
    fn a_change_ends_once_its_items_are_placed_and_its_rows_built() {
        let cases = [
            Case {
                name: "nothing changed",
                steps: &[Placed(0.1, false), Built(0.1)],
                samples: 0,
                changes: 0,
                worst_ms: 0.0,
            },
            Case {
                name: "placed and built in one turn",
                steps: &[Changed(0.01), Placed(0.02, false), Built(0.03)],
                samples: 1,
                changes: 1,
                worst_ms: 0.06,
            },
            Case {
                name: "placing takes two turns",
                steps: &[
                    Changed(0.01),
                    Placed(0.02, true),
                    Built(0.5),
                    Placed(0.03, false),
                    Built(0.0),
                ],
                samples: 1,
                changes: 1,
                worst_ms: 0.56,
            },
            Case {
                name: "a change before the first is placed counts with it",
                steps: &[
                    Changed(0.01),
                    Changed(0.01),
                    Placed(0.02, false),
                    Built(0.0),
                ],
                samples: 1,
                changes: 2,
                worst_ms: 0.04,
            },
            Case {
                name: "a change after the first is placed, before its rows are built, starts its own",
                steps: &[
                    Changed(0.01),
                    Placed(0.0, false),
                    Changed(0.2),
                    Placed(0.0, false),
                    Built(0.0),
                ],
                samples: 2,
                changes: 2,
                worst_ms: 0.2,
            },
            Case {
                name: "a change still placing is not counted",
                steps: &[Changed(0.01), Placed(0.02, true), Built(0.1)],
                samples: 0,
                changes: 0,
                worst_ms: 0.0,
            },
        ];
        for case in cases {
            let mut times = ChangeTimes::default();
            for step in case.steps {
                match *step {
                    Changed(ms) => times.changed(ms),
                    Placed(ms, waiting) => times.placed(ms, waiting),
                    Built(ms) => times.built(ms),
                }
            }
            let summary = times.summary();
            let name = case.name;
            assert_eq!(
                (summary.samples, summary.changes),
                (case.samples, case.changes),
                "{name}"
            );
            assert!(
                (summary.worst_ms - case.worst_ms).abs() < 1e-9,
                "{name}: {summary:?}"
            );
        }
    }

    #[test]
    fn percentiles_land_within_a_bucket_of_the_nearest_rank_ones() {
        let uniform: Vec<f64> = (1..=1_000).map(|i| f64::from(i) * 0.001).collect();
        let heavy_tail: Vec<f64> = (1..=5_000)
            .map(|i| 0.02 + (f64::from(i) / 5_000.0).powi(40) * 300.0)
            .collect();
        let cases: &[(&str, Vec<f64>)] = &[
            ("one change", vec![0.7]),
            ("two changes", vec![0.01, 3.0]),
            ("all the same", vec![0.25; 300]),
            ("uniform", uniform),
            ("heavy tail", heavy_tail),
            ("under the first bucket", vec![1e-6, 2e-6, 0.0]),
        ];
        for (name, samples) in cases {
            let mut times = ChangeTimes::default();
            for &ms in samples {
                times.changed(ms);
                times.placed(0.0, false);
                times.built(0.0);
            }
            let mut sorted = samples.clone();
            sorted.sort_by(f64::total_cmp);
            let rank =
                |share: f64| sorted[((sorted.len() as f64 * share).ceil() as usize).max(1) - 1];
            let near = |got: f64, want: f64| {
                got <= LOW_MS * STEP && want <= LOW_MS * STEP || (got / want - 1.0).abs() < 0.011
            };
            let summary = times.summary();
            assert_eq!(summary.samples, sorted.len() as u64, "{name}");
            assert!(near(summary.median_ms, rank(0.5)), "{name}: {summary:?}");
            assert!(near(summary.p99_ms, rank(0.99)), "{name}: {summary:?}");
            assert_eq!(summary.worst_ms, *sorted.last().unwrap(), "{name}");
        }
    }
}
