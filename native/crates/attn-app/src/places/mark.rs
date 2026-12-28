use serde::{Deserialize, Serialize};

const NEAR: usize = 4;

/// A paragraph of a document, told from the others by hashes of it and of the paragraphs around it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Mark {
    at: usize,
    here: u32,
    before: Vec<u32>,
    after: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    Same(usize),
    Near(usize),
}

impl Found {
    pub(crate) fn at(self) -> usize {
        match self {
            Found::Same(at) | Found::Near(at) => at,
        }
    }
}

pub(crate) fn hash(paragraph: &str) -> Option<u32> {
    let paragraph = paragraph.trim();
    if paragraph.is_empty() {
        return None;
    }
    let hashed = paragraph.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    Some(hashed)
}

impl Mark {
    pub(crate) fn of(paragraphs: &[Option<u32>], at: usize) -> Option<Mark> {
        Some(Mark {
            at,
            here: (*paragraphs.get(at)?)?,
            before: before(paragraphs, at),
            after: after(paragraphs, at),
        })
    }

    pub(crate) fn within(mut self, first: usize) -> Mark {
        self.at += first;
        self
    }

    pub(crate) fn holds(&self, paragraphs: &[Option<u32>]) -> bool {
        paragraphs.get(self.at) == Some(&Some(self.here))
    }

    pub(crate) fn find(&self, paragraphs: &[Option<u32>]) -> Option<Found> {
        if let Some(at) = self.closest(paragraphs, self.here, 0) {
            return Some(Found::Same(at));
        }
        for away in 0..NEAR {
            let step = isize::try_from(away).ok()? + 1;
            let next = self.after.get(away).map(|hash| (*hash, step));
            let previous = self.before.get(away).map(|hash| (*hash, -step));
            for (hash, step) in next.into_iter().chain(previous) {
                if let Some(at) = self.closest(paragraphs, hash, step) {
                    return Some(Found::Near(at));
                }
            }
        }
        let last = paragraphs.iter().rposition(Option::is_some)?;
        let at = self.at.min(last);
        let at = at + paragraphs[at..].iter().position(Option::is_some)?;
        Some(Found::Near(at))
    }

    fn closest(&self, paragraphs: &[Option<u32>], hash: u32, step: isize) -> Option<usize> {
        let around: Vec<(isize, u32)> = (1..)
            .zip(&self.after)
            .map(|(away, hash)| (away, *hash))
            .chain((1..).zip(&self.before).map(|(away, hash)| (-away, *hash)))
            .chain([(0, self.here)])
            .collect();
        let alike = |at: usize| {
            let near: Vec<(isize, u32)> = (1..)
                .zip(after(paragraphs, at))
                .chain(
                    (1..)
                        .zip(before(paragraphs, at))
                        .map(|(away, h)| (-away, h)),
                )
                .map(|(away, hash): (isize, u32)| (away + step, hash))
                .collect();
            near.iter().filter(|seen| around.contains(seen)).count()
        };
        (0..paragraphs.len())
            .filter(|at| paragraphs[*at] == Some(hash))
            .max_by_key(|at| (alike(*at), std::cmp::Reverse(at.abs_diff(self.at))))
    }
}

fn before(paragraphs: &[Option<u32>], at: usize) -> Vec<u32> {
    let above = paragraphs[..at].iter().rev();
    above.flatten().take(NEAR).copied().collect()
}

fn after(paragraphs: &[Option<u32>], at: usize) -> Vec<u32> {
    let below = paragraphs[at + 1..].iter();
    below.flatten().take(NEAR).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<Option<u32>> {
        text.split('\n').map(hash).collect()
    }

    fn found(was: &str, at: usize, now: &str) -> Option<Found> {
        Mark::of(&read(was), at).unwrap().find(&read(now))
    }

    #[test]
    fn a_paragraph_is_found_where_edits_moved_it_or_near_where_it_was() {
        let was = "one\n\ntwo\n\nsame\n\nthree\n\nsame\n\nfour";
        for (case, at, now, want) in [
            ("nothing changed", 6, was, Found::Same(6)),
            (
                "text above grew",
                6,
                "new\n\none\n\ntwo\n\nsame\n\nthree\n\nsame\n\nfour",
                Found::Same(8),
            ),
            (
                "the first of two alike",
                4,
                "new\n\nnew\n\none\n\ntwo\n\nsame\n\nthree\n\nsame\n\nfour",
                Found::Same(8),
            ),
            (
                "the second of two alike",
                8,
                "three\n\nsame\n\nfour",
                Found::Same(2),
            ),
            (
                "the paragraph is gone",
                6,
                "one\n\ntwo\n\nsame\n\nsame\n\nfour",
                Found::Near(6),
            ),
            ("everything is new", 8, "a\n\nb\n\n", Found::Near(2)),
        ] {
            assert_eq!(found(was, at, now), Some(want), "{case}");
        }
        assert_eq!(found(was, 6, "\n\n"), None, "an empty document");
    }
}
