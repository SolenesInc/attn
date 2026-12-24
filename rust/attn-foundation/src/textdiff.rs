//! `Changed` of Go's package is in the crate of live documents, attn-livedoc.

/// A text as one of several writers left it.
#[derive(Clone, Copy)]
pub struct Version<'a> {
    pub text: &'a str,
    /// Marks a version that the reader of standing's lists wrote.
    pub own: bool,
}

/// Tells the reader of the first version, who also wrote the own ones, what others did to the text since: the lines they
/// removed that are still gone from the newest version, and the lines of the newest version that the reader has not seen.
/// A line is in a text or it is not, so one that only moved is in neither list. Blank lines do not count.
pub fn standing<'a>(versions: &[Version<'a>]) -> (Vec<&'a str>, Vec<&'a str>) {
    let Some((first, rest)) = versions.split_first() else {
        return Default::default();
    };
    let mut known = said_lines(first.text);
    let mut previous = known.clone();
    let mut removed = Vec::new();
    for version in rest {
        let text = said_lines(version.text);
        if version.own {
            removed.extend(without(&known, &previous));
            known.clone_from(&text);
        }
        previous = text;
    }
    removed.extend(without(&known, &previous));
    (without(&removed, &previous), without(&previous, &known))
}

fn said_lines(text: &str) -> Vec<&str> {
    let lines = text.split('\n');
    lines.filter(|line| !line.trim().is_empty()).collect()
}

fn without<'a>(lines: &[&'a str], others: &[&str]) -> Vec<&'a str> {
    let mut left = Vec::new();
    for line in lines {
        if !others.contains(line) && !left.contains(line) {
            left.push(*line);
        }
    }
    left
}
