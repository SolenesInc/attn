//! The pages a browser tile's address field suggests while the person types, all from this Mac.

use std::collections::HashSet;

use super::address::{self, Entered};
use super::visits::Visited;

/// The most pages the list shows, above its search row.
const MOST_ROWS: usize = 6;
/// What a favorite or a pinned tab is worth beside its visits.
const STARRED_WORTH: f64 = 3.0;
/// How many visits a site needs before the field fills it in, so one stray visit never takes a
/// word the person means to search for.
const CLEAR_VISITS: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Visited,
    /// The front page of a site the person visits, though never that page itself.
    Site,
    Favorite,
    Pinned,
    Search,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Suggestion {
    pub(crate) kind: Kind,
    pub(crate) url: String,
    pub(crate) title: String,
}

/// A favorite or a pinned tab.
pub(crate) struct Starred {
    pub(crate) kind: Kind,
    pub(crate) url: String,
    pub(crate) title: String,
    /// What the person renamed it to; empty when they did not.
    pub(crate) name: String,
}

impl Starred {
    fn shown<'a>(&'a self, title: &'a str) -> &'a str {
        match self.name.as_str() {
            "" => title,
            name => name,
        }
    }

    fn fit(&self, typed: &[&str]) -> Option<f64> {
        fit(
            &words(&self.url, &format!("{}\n{}", self.name, self.title)),
            typed,
        )
    }
}

#[derive(Debug, Default)]
pub(crate) struct Suggested {
    pub(crate) rows: Vec<Suggestion>,
    /// Whether the first row is the address the person began to type.
    pub(crate) leads: bool,
    /// The rest of that address, to fill in behind what they typed.
    pub(crate) rest: String,
}

struct Candidate<'a> {
    kind: Kind,
    url: &'a str,
    title: &'a str,
    bare: &'a str,
    visits: u32,
    score: f64,
}

/// An address as people say it: without its scheme, `www.` and a lone `/` at its end.
pub(crate) fn bare(url: &str) -> &str {
    let after = url.split_once("://").map_or(url, |(_, after)| after);
    let after = after.strip_prefix("www.").unwrap_or(after);
    match after.strip_suffix('/') {
        Some(host) if !host.contains('/') => host,
        _ => after,
    }
}

pub(super) fn words(url: &str, title: &str) -> String {
    format!("{}\n{title}", bare(url)).to_lowercase()
}

/// How well `text` holds every word of `typed`: best at its start, then at the start of a word.
fn fit(text: &str, typed: &[&str]) -> Option<f64> {
    let mut fit: f64 = 4.0;
    for word in typed {
        let starts = |at: usize| !text[..at].ends_with(char::is_alphanumeric);
        fit = fit.min(if text.starts_with(word) {
            4.0
        } else if text.match_indices(word).any(|(at, _)| starts(at)) {
            2.0
        } else if text.contains(word) {
            1.0
        } else {
            return None;
        });
    }
    Some(fit)
}

pub(crate) fn suggest(
    typed: &str,
    visited: &[Visited],
    starred: &[Starred],
    now: f64,
) -> Suggested {
    let typed = typed.trim_start();
    let lower = typed.trim_end().to_lowercase();
    if lower.is_empty() {
        return Suggested::default();
    }
    let sought = if lower.contains("://") {
        bare(&lower)
    } else {
        lower.strip_prefix("www.").unwrap_or(&lower)
    };
    let typed_words: Vec<&str> = sought.split_whitespace().collect();
    let mut found: Vec<Candidate> = Vec::new();
    if !typed.starts_with('?') && !typed_words.is_empty() {
        for page in visited {
            let star = starred.iter().find(|star| star.url == page.url);
            let named = star.filter(|star| !star.name.is_empty());
            let fits = [
                fit(&page.words, &typed_words),
                named.and_then(|star| star.fit(&typed_words)),
            ];
            if let Some(fit) = fits.into_iter().flatten().reduce(f64::max) {
                let worth = page.worth(now) + star.map_or(0.0, |_| STARRED_WORTH);
                found.push(Candidate {
                    kind: star.map_or(Kind::Visited, |star| star.kind),
                    url: &page.url,
                    title: star.map_or(&page.title, |star| star.shown(&page.title)),
                    bare: bare(&page.url),
                    visits: page.visits,
                    score: fit * worth,
                });
            }
        }
        for star in starred {
            if !found.iter().any(|page| page.url == star.url)
                && let Some(fit) = star.fit(&typed_words)
            {
                found.push(Candidate {
                    kind: star.kind,
                    url: &star.url,
                    title: star.shown(&star.title),
                    bare: bare(&star.url),
                    visits: 0,
                    score: fit * STARRED_WORTH,
                });
            }
        }
    }
    found.sort_by(|a, b| b.score.total_cmp(&a.score));

    let lead = lead(typed, &found);
    let leads = lead.is_some();
    let (first, rest) = lead.unzip();
    let mut shown = HashSet::new();
    let pages = found.iter().map(|page| Suggestion {
        kind: page.kind,
        url: page.url.to_owned(),
        title: page.title.to_owned(),
    });
    let mut rows: Vec<Suggestion> = (first.into_iter().chain(pages))
        .filter(|row| shown.insert(bare(&row.url).to_owned()))
        .take(MOST_ROWS)
        .collect();
    if !matches!(address::entered(typed), Entered::Refused(_))
        && let Entered::Search(url) = address::search_for(typed)
    {
        rows.push(Suggestion {
            kind: Kind::Search,
            url,
            title: typed.trim().trim_start_matches('?').trim().to_owned(),
        });
    }
    Suggested {
        rows,
        leads,
        rest: rest.unwrap_or_default(),
    }
}

/// The address that `typed` clearly begins, and its rest. While the person types a site's name,
/// that is the site's front page; past it, the page there that is worth most, or the very page
/// they typed. A scheme or a `www.` they typed is part of the address, not left out.
fn lead(typed: &str, found: &[Candidate]) -> Option<(Suggestion, String)> {
    if typed.contains(char::is_whitespace) {
        return None;
    }
    let host_at = typed.find("://").map_or(0, |at| at + 3);
    let after = &typed[host_at..];
    if after.is_empty() {
        return None;
    }
    let begun: Vec<(&Candidate, &str)> = (found.iter())
        .map(|page| (page, said_like(typed, page)))
        .filter(|(_, address)| begins(address, typed, host_at))
        .collect();
    let row = |page: &Candidate| Suggestion {
        kind: page.kind,
        url: page.url.to_owned(),
        title: page.title.to_owned(),
    };
    if after.contains(['/', '?', '#']) {
        let whole = begun.iter().find(|(_, address)| *address == typed);
        let (page, address) = whole.or_else(|| {
            (begun.iter())
                .find(|(page, _)| page.kind != Kind::Visited || page.visits >= CLEAR_VISITS)
        })?;
        return Some((row(page), address[typed.len()..].to_owned()));
    }
    let site_of = |address: &str| {
        let ends = address[host_at..].find(['/', '?', '#']);
        address[..ends.map_or(address.len(), |at| host_at + at)].to_owned()
    };
    let mut sites: Vec<(String, f64, u32, bool)> = Vec::new();
    for (page, address) in &begun {
        let name = site_of(address);
        let starred = page.kind != Kind::Visited;
        match sites.iter_mut().find(|(site, ..)| *site == name) {
            Some((_, score, visits, star)) => {
                *score += page.score;
                *visits += page.visits;
                *star |= starred;
            }
            None => sites.push((name, page.score, page.visits, starred)),
        }
    }
    let (site, ..) = (sites.into_iter())
        .filter(|(_, _, visits, starred)| *starred || *visits >= CLEAR_VISITS)
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let rest = site[typed.len()..].to_owned();
    if let Some((page, _)) = begun.iter().find(|(_, address)| *address == site) {
        return Some((row(page), rest));
    }
    let (page, _) = begun.iter().find(|(_, address)| site_of(address) == site)?;
    let host = page.url.find("://")? + 3;
    let ends = page.url[host..].find(['/', '?', '#']);
    let origin = &page.url[..ends.map_or(page.url.len(), |at| host + at)];
    let front = Suggestion {
        kind: Kind::Site,
        url: format!("{origin}/"),
        title: String::new(),
    };
    Some((front, rest))
}

/// The page's address with the scheme and the `www.` only when `typed` has them.
fn said_like<'a>(typed: &str, page: &Candidate<'a>) -> &'a str {
    let after = page
        .url
        .split_once("://")
        .map_or(page.url, |(_, after)| after);
    let said = if typed.contains("://") {
        page.url
    } else if starts_like(typed, "www.") {
        after
    } else {
        page.bare
    };
    let path = said.split_once("://").map_or(said, |(_, after)| after);
    match said.strip_suffix('/') {
        Some(front) if path.find('/') == Some(path.len() - 1) => front,
        _ => said,
    }
}

fn starts_like(text: &str, start: &str) -> bool {
    (text.get(..start.len())).is_some_and(|begun| begun.eq_ignore_ascii_case(start))
}

/// Case counts only behind the host.
fn begins(address: &str, typed: &str, host_at: usize) -> bool {
    let host_ends = typed[host_at..].find(['/', '?', '#']);
    let host_ends = host_ends.map_or(typed.len(), |at| host_at + at);
    starts_like(address, &typed[..host_ends])
        && address[host_ends..].starts_with(&typed[host_ends..])
}
