//! Versions as golang.org/x/mod/semver orders them, without their "v".

use std::cmp::Ordering;

/// Whether it is a version that Codex releases under.
pub fn released(version: &str) -> bool {
    Release::parse(version).is_some()
}

/// Whether both are versions and the first is the older one.
pub fn older(version: &str, than: &str) -> bool {
    released(version) && released(than) && compare(version, than) == Ordering::Less
}

/// A text that is no version comes before every version.
pub fn compare(a: &str, b: &str) -> Ordering {
    match (Release::parse(a), Release::parse(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (a, b) => a.is_some().cmp(&b.is_some()),
    }
}

struct Release<'a> {
    numbers: [&'a str; 3],
    /// Empty for a release proper.
    before: &'a str,
}

impl<'a> Release<'a> {
    /// The minor and the patch number may be left out, and then nothing follows.
    fn parse(version: &'a str) -> Option<Release<'a>> {
        let mut numbers = ["0"; 3];
        let mut rest = version;
        for at in 0..numbers.len() {
            (numbers[at], rest) = number(rest)?;
            if rest.is_empty() {
                return Some(Release {
                    numbers,
                    before: "",
                });
            }
            if at < 2 {
                rest = rest.strip_prefix('.')?;
            }
        }
        let (rest, build) = match rest.split_once('+') {
            Some((rest, build)) => (rest, Some(build)),
            None => (rest, None),
        };
        let before = match rest {
            "" => "",
            rest => rest
                .strip_prefix('-')
                .filter(|before| parts(before, true))?,
        };
        build
            .is_none_or(|build| parts(build, false))
            .then_some(Release { numbers, before })
    }

    fn cmp(&self, other: &Release<'_>) -> Ordering {
        let numbers = self.numbers.iter().zip(other.numbers);
        let numbers = numbers.map(|(a, b)| by_number(a, b));
        let numbers = numbers.fold(Ordering::Equal, Ordering::then);
        numbers.then_with(|| by_stage(self.before, other.before))
    }
}

fn number(text: &str) -> Option<(&str, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit());
    let (number, rest) = text.split_at(end.unwrap_or(text.len()));
    let led_by_zero = number.len() > 1 && number.starts_with('0');
    (!number.is_empty() && !led_by_zero).then_some((number, rest))
}

fn is_number(text: &str) -> bool {
    text.bytes().all(|c| c.is_ascii_digit())
}

fn parts(text: &str, ordered: bool) -> bool {
    let named = |c: u8| c.is_ascii_alphanumeric() || c == b'-';
    text.split('.').all(|part| {
        let led_by_zero = part.len() > 1 && part.starts_with('0') && is_number(part);
        !part.is_empty() && part.bytes().all(named) && !(ordered && led_by_zero)
    })
}

fn by_number(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn by_stage(a: &str, b: &str) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    let (mut a, mut b) = (a.split('.'), b.split('.'));
    loop {
        let (a, b) = match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a), Some(b)) => (a, b),
        };
        let order = match (is_number(a), is_number(b)) {
            (true, true) => by_number(a, b),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => a.cmp(b),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}
