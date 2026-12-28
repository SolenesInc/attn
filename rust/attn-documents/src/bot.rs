mod unread;

use std::fmt;
use std::io::ErrorKind;

use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, equal_fold, is_digit, is_letter, to_lower};
use attn_rt::golang::{filepath, quote};
use attn_rt::random;
use serde::Serialize;
pub use unread::{Unread, unread_change};

use crate::attndoc::{self, PlainLink};

pub const FOLDERS_DIR: &str = "bots";

pub const DESCRIPTION: &str = "description";
pub const INSTRUCTIONS: &str = "instructions";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bot {
    pub id: String,
    pub profile_id: String,
    pub name: String,
    pub description: String,
    pub description_version: i64,
    pub instructions: String,
    pub instructions_version: i64,
    pub folder: String,
    pub session_id: String,
    pub last_line: Line,
    /// Empty without a last line.
    pub last_line_at: String,
    pub unread: i64,
}

/// One plain line with the seeds, agents and bots it names, in the line's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub mentions: Vec<Mention>,
}

/// A thing that a line names by words starting at byte `at` of its text. The kind is seed, session or bot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Mention {
    pub at: i64,
    pub kind: String,
    pub id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maker {
    Bot,
    User,
    Agent,
}

impl Maker {
    /// None for a version from before attn kept its maker.
    pub fn read(text: &str) -> Option<Maker> {
        [Maker::Bot, Maker::User, Maker::Agent]
            .into_iter()
            .find(|maker| maker.as_str() == text)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Maker::Bot => "bot",
            Maker::User => "user",
            Maker::Agent => "agent",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    pub what: String,
    pub version: i64,
    pub title: String,
    pub text: String,
    pub restored_from: Option<i64>,
    pub saved_at: String,
    pub made_by: Option<Maker>,
}

pub fn change_title(what: &str, before: &str, after: &str) -> String {
    let done = if after.trim().is_empty() {
        "Cleared"
    } else if !before.trim().is_empty() {
        "Updated"
    } else if what == DESCRIPTION {
        "Set"
    } else {
        "Wrote"
    };
    format!("{done} {what}")
}

pub fn revert_title(what: &str) -> String {
    format!("Reverted {what}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadName(String);

impl fmt::Display for BadName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bad bot name: {}", self.0)
    }
}

impl std::error::Error for BadName {}

fn is_id_shaped(name: &str) -> bool {
    let is_id = |rest: &str| {
        rest.len() == 6
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    };
    name.strip_prefix("b-").is_some_and(is_id)
}

pub fn new_id() -> String {
    const ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let random = random::bytes(6).into_iter();
    let letters = random.map(|b| char::from(ALPHABET[usize::from(b) % ALPHABET.len()]));
    "b-".chars().chain(letters).collect()
}

pub fn parse_name(raw: &str) -> Result<&str, BadName> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(BadName("a bot needs a name".to_owned()));
    }
    if name.contains(['\r', '\n']) {
        return Err(BadName(format!("{} is more than one line", quote(name))));
    }
    if is_id_shaped(&to_lower(name)) {
        return Err(BadName(format!(
            "{} looks like a bot id; choose a name that does not",
            quote(name)
        )));
    }
    Ok(name)
}

pub fn resolve<'a>(reference: &str, bots: &'a [Bot]) -> Option<&'a Bot> {
    let reference = reference.trim();
    bots.iter()
        .find(|bot| bot.id == reference || equal_fold(&bot.name, reference))
}

pub fn folder_name(name: &str) -> String {
    let lower = to_lower(name);
    let words: Vec<&str> = lower
        .split(|c| !is_letter(c) && !is_digit(c))
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        return "bot".to_owned();
    }
    words.join("-")
}

pub fn reserve_folder(fs: &Fs, parent: &str, name: &str) -> Result<String, PathError> {
    filepath::mkdir_all(fs, parent, 0o755)?;
    let base = filepath::join(&[parent, &folder_name(name)]);
    let mut candidate = base.clone();
    let mut n = 2;
    loop {
        match fs.create_dir(&candidate, 0o755) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                candidate = format!("{base}-{n}");
                n += 1;
            }
            Err(err) => return Err(PathError::new("mkdir", &candidate, err)),
        }
    }
}

/// The first line that says something.
pub fn first_line(message: &str) -> Line {
    message
        .split('\n')
        .map(|line| attndoc::plain_text_links(&attndoc::import_markdown(line)))
        .find(|(text, _)| !text.is_empty())
        .map(|(text, links)| Line {
            text,
            mentions: links.iter().filter_map(named).collect(),
        })
        .unwrap_or_default()
}

fn named(link: &PlainLink) -> Option<Mention> {
    let (kind, id) = link.href.strip_prefix("attn://")?.split_once('/')?;
    let is_id = !id.is_empty() && id.bytes().all(|b| b == b'-' || b.is_ascii_alphanumeric());
    (matches!(kind, "seed" | "session" | "bot") && is_id).then(|| Mention {
        at: link.at as i64,
        kind: kind.to_owned(),
        id: id.to_owned(),
    })
}
