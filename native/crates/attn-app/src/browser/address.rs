//! What Enter does with the text in a browser tile's address field. It opens an address and
//! searches for anything else, telling them apart as Chrome does
//! (`components/omnibox/browser/autocomplete_input.cc`).

use std::net::{Ipv4Addr, Ipv6Addr};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use super::validate_web_url;

const SEARCH: &str = "https://www.google.com/search?q=";
const QUERY: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');
/// Schemes whose addresses no tile opens. What follows them is an address or a script, so it never
/// goes to the search engine.
const NOT_WEB: [&str; 8] = [
    "about",
    "blob",
    "chrome",
    "data",
    "file",
    "javascript",
    "mailto",
    "view-source",
];
/// Endings that only a private network answers for.
const PRIVATE_ENDINGS: [&str; 3] = ["internal", "local", "test"];
/// The ending that stands for any site in documentation.
const EXAMPLE: &str = "example";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entered {
    Open(String),
    Search(String),
    Refused(String),
}

pub fn entered(typed: &str) -> Entered {
    let typed = typed.trim();
    if let Some(words) = typed.strip_prefix('?') {
        return search(words);
    }
    if typed.starts_with('/') || typed.starts_with("~/") {
        return open("file", typed);
    }
    let Some((scheme, rest)) = scheme_of(typed) else {
        return without_scheme(typed);
    };
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        let rest = rest.trim_start_matches('/');
        let reads = Parts::of(rest).is_some_and(|parts| parts.host.is_some());
        return if rest.is_empty() || reads {
            open(scheme, rest)
        } else {
            search(typed)
        };
    }
    let known = NOT_WEB.iter().any(|name| scheme.eq_ignore_ascii_case(name));
    if rest.starts_with("//") || (known && rest.starts_with(|c: char| !c.is_whitespace())) {
        return open(scheme, rest.trim_start_matches('/'));
    }
    match Parts::of(typed) {
        Some(parts) if !parts.password.is_empty() => without_scheme(typed),
        _ => search(typed),
    }
}

fn open(scheme: &str, rest: &str) -> Entered {
    let url = format!("{scheme}://{}", rest.replace(' ', "%20"));
    validate_web_url(&url).map_or_else(Entered::Refused, Entered::Open)
}

/// Searches for `typed` also when it is an address.
pub(super) fn search_for(typed: &str) -> Entered {
    let typed = typed.trim();
    search(typed.strip_prefix('?').unwrap_or(typed))
}

fn search(words: &str) -> Entered {
    if words.split_whitespace().any(holds_password) {
        return Entered::Refused("it holds a password, so attn does not search for it".into());
    }
    Entered::Search(format!("{SEARCH}{}", encoded(words)))
}

pub(super) fn encoded(words: &str) -> impl std::fmt::Display + '_ {
    utf8_percent_encode(words.trim(), QUERY)
}

/// Whether `word` holds a sign-in, such as `https://user:pass@host` or `https://token@host`,
/// however broken the rest is.
fn holds_password(word: &str) -> bool {
    let (has_scheme, login) = strip_scheme(word);
    let (authority, rest) = login.split_once('/').unwrap_or((login, ""));
    if let Some((userinfo, _)) = authority.rsplit_once('@') {
        return if has_scheme {
            userinfo.chars().any(|c| c != ':')
        } else {
            userinfo
                .split_once(':')
                .is_some_and(|(user, password)| !user.is_empty() || !password.is_empty())
        };
    }
    !authority.starts_with('[')
        && authority
            .split_once(':')
            .is_some_and(|(_, port)| port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()))
        && rest.contains('@')
        && (has_scheme || (!rest.starts_with('@') && !rest.contains("/@")))
}

fn strip_scheme(word: &str) -> (bool, &str) {
    if let Some((_, after)) = word.split_once("://") {
        return (true, after.trim_start_matches('/'));
    }
    if let Some((scheme, rest)) = scheme_of(word)
        && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
    {
        return (true, rest.trim_start_matches('/'));
    }
    (false, word)
}

/// The scheme `typed` starts with and what follows its colon. A host and its port have none.
fn scheme_of(typed: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = typed.split_once(':')?;
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && (scheme.chars()).all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-'));
    let port = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    (named && (web || rest.starts_with('/') || !port.chars().all(|c| c.is_ascii_digit())))
        .then_some((scheme, rest))
}

fn without_scheme(typed: &str) -> Entered {
    let Some(parts) = Parts::of(typed) else {
        return search(typed);
    };
    let Some(host) = &parts.host else {
        return search(typed);
    };
    if !parts.opens(host) {
        return search(typed);
    }
    let scheme = match host {
        Host::Public => "https",
        Host::Ip | Host::Private | Host::Unknown | Host::Number => "http",
    };
    open(scheme, typed)
}

/// What the name in an address says about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Host {
    /// An IPv6 address, or an IPv4 one with its four numbers.
    Ip,
    /// Fewer numbers, such as `1.2`, which are more likely a sum or a version.
    Number,
    /// A name whose ending is on the Public Suffix List.
    Public,
    /// `localhost`, or a name with an ending that only a private network answers for.
    Private,
    /// A name that may be a word.
    Unknown,
}

impl Host {
    fn of(name: &str) -> Option<Host> {
        if let Some(inside) = name.strip_prefix('[') {
            let inside = inside.strip_suffix(']')?;
            return inside.parse::<Ipv6Addr>().ok().map(|_| Host::Ip);
        }
        let name = name.strip_suffix('.').unwrap_or(name).to_lowercase();
        let labels: Vec<&str> = name.split('.').collect();
        let last = *labels.last()?;
        let compliant = (labels.iter()).all(|label| {
            !label.is_empty() && (label.chars()).all(|c| in_word(c) || matches!(c, '-' | '_'))
        }) && last.starts_with(in_word);
        if !compliant || (last == "invalid" && labels.len() > 1) {
            return None;
        }
        if last.chars().all(|c| c.is_ascii_digit()) {
            return if labels.len() < 4 {
                Some(Host::Number)
            } else {
                let address: Ipv4Addr = name.parse().ok()?;
                (address.octets()[0] != 0 || address.is_unspecified()).then_some(Host::Ip)
            };
        }
        if last == "localhost" || (labels.len() > 1 && PRIVATE_ENDINGS.contains(&last)) {
            return Some(Host::Private);
        }
        Some(
            if has_known_ending(&name) || (last == EXAMPLE && labels.len() > 1) {
                Host::Public
            } else {
                Host::Unknown
            },
        )
    }
}

/// Whether a host's name may hold `c`. Marks that only join letters, as in Hindi and Thai, count.
fn in_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || !(c.is_ascii() || c.is_whitespace() || c.is_control())
}

/// Whether `name` stands below an ending that a registry runs. A company's ending, such as
/// `github.io`, is itself such a name.
fn has_known_ending(name: &str) -> bool {
    psl::suffix(name.as_bytes()).is_some_and(|ending| {
        ending.is_known()
            && (ending.as_bytes().len() < name.len() || ending.typ() == Some(psl::Type::Private))
    })
}

struct Parts<'a> {
    username: &'a str,
    password: &'a str,
    /// None when it cannot name a host.
    host: Option<Host>,
    port: &'a str,
    path: &'a str,
    query: &'a str,
    fragment: &'a str,
}

impl<'a> Parts<'a> {
    /// The parts of an address after its scheme. None when its port is not one.
    fn of(address: &'a str) -> Option<Parts<'a>> {
        let (address, fragment) = address.split_once('#').unwrap_or((address, ""));
        let (address, query) = address.split_once('?').unwrap_or((address, ""));
        let (authority, path) = address.split_at(address.find('/').unwrap_or(address.len()));
        let (login, at) = authority.rsplit_once('@').unwrap_or(("", authority));
        let (username, password) = login.split_once(':').unwrap_or((login, ""));
        let (name, port) = match at.rsplit_once(':') {
            Some((name, port)) if !port.contains(']') => (name, port),
            _ => (at, ""),
        };
        if !port.is_empty() && (port.starts_with('+') || port.parse::<u16>().is_err()) {
            return None;
        }
        Some(Parts {
            username,
            password,
            host: Host::of(name),
            port,
            path,
            query,
            fragment,
        })
    }

    /// Whether it reads as an address though no scheme says so.
    fn opens(&self, host: &Host) -> bool {
        let login = [self.username, self.password];
        if login.iter().any(|part| part.contains(char::is_whitespace)) {
            return false;
        }
        let after = [self.port, self.path, self.query, self.fragment];
        let parts = (login.iter().chain(&after))
            .filter(|part| !part.is_empty())
            .count();
        match host {
            Host::Ip => true,
            Host::Number => false,
            _ if self.path.ends_with('/') || parts > 1 => true,
            _ if !self.username.is_empty() => false,
            Host::Public | Host::Private => true,
            Host::Unknown => !self.port.is_empty(),
        }
    }
}
