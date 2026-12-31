mod color;
mod handoff;
mod icon;
mod icon_svg;
mod priming;
mod xml;

use std::sync::LazyLock;

use attn_foundation::who::MemberKey;
use attn_protocol::go_values::CREW_KEY_REF_PREFIX;
use attn_protocol::{OnboardingPath, SavedPath, SessionID, SessionKind};
use attn_rt::docstore::{Schema, validate_document_id};
use attn_rt::files::Fs;
use attn_rt::gojson::{self, from_json, is_default, to_json};
use attn_rt::golang::text::{PathError, equal_fold, to_lower};
use attn_rt::golang::{self, filepath, quote};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use handoff::*;
pub use icon::{BUILTIN_ICONS, parse_icon};
pub use icon_svg::{
    HARNESS_LOGO_PNG_SIDE, ICON_PNG_SIDE, IconSvg, parse_icon_svg, rasterize_monochrome_svg,
};
pub use priming::*;

pub const NAMESPACE: &str = "core/crew";
pub const COLLECTION_MEMBERS: &str = "members";

pub const HOMES_DIR_NAME: &str = "crew";
pub const CHARTER_FILE_NAME: &str = "CHARTER.md";
pub const CHIEF_NAME: &str = "Chief";
pub const CHIEF_ALIAS: &str = "chief";

pub const ONBOARDING_FULL: &str = "full";
pub const ONBOARDING_TOUR: &str = "tour";
const SESSION_KIND_TERMINAL: &str = "terminal";

/// A picture's bytes, in JSON as Go writes bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bytes(pub Vec<u8>);

impl Serialize for Bytes {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&BASE64_STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Bytes, D::Error> {
        let mut text = String::deserialize(from)?;
        text.retain(|c| !matches!(c, '\r' | '\n'));
        let bytes = BASE64_STANDARD.decode(text);
        bytes.map(Bytes).map_err(serde::de::Error::custom)
    }
}

from_json! {
    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Member {
        pub id: String,
        #[serde(skip)]
        pub key: Option<MemberKey>,
        #[serde(skip)]
        pub name: String,
        #[serde(skip)]
        pub profile_id: String,
        #[serde(skip)]
        pub retired: bool,
        #[serde(skip)]
        pub chief: bool,
        /// Empty for a member whose home is in the data folder.
        #[serde(skip_serializing_if = "is_default", rename = "home_dir")]
        pub home: String,
        pub cwd: SavedPath,
        pub agent: String,
        #[serde(skip_serializing_if = "is_default")]
        pub kind: SessionKind,
        pub model: String,
        pub effort: String,
        pub awareness_dirs: Vec<String>,
        #[serde(skip_serializing_if = "is_default")]
        pub icon: String,
        #[serde(skip_serializing_if = "is_default")]
        pub icon_svg: String,
        #[serde(skip_serializing_if = "is_default")]
        pub icon_png: Bytes,
        pub binding_session: SessionID,
        pub letter_file: String,
        pub letter_session: SessionID,
        #[serde(skip_serializing_if = "is_default")]
        pub switching_session: SessionID,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub first_day: Option<FirstDay>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct FirstDay {
        #[serde(skip_serializing_if = "is_default")]
        pub onboarding: OnboardingPath,
        #[serde(skip_serializing_if = "is_default")]
        pub previous_chief: SessionID,
    }
}
to_json!(Member, FirstDay);

impl Member {
    pub fn pending_onboarding(&self) -> Option<&'static str> {
        self.first_day
            .as_ref()
            .map(|day| match &day.onboarding[..] {
                ONBOARDING_TOUR => ONBOARDING_TOUR,
                _ => ONBOARDING_FULL,
            })
    }

    pub fn home_dir(&self, data_root: &str) -> String {
        match &self.home[..] {
            "" => filepath::join(&[data_root, HOMES_DIR_NAME, &self.id]),
            home => home.into(),
        }
    }

    pub fn in_data_dir(&self) -> bool {
        self.home.is_empty()
    }

    pub fn charter_path(&self, data_root: &str) -> String {
        filepath::join(&[&self.home_dir(data_root), CHARTER_FILE_NAME])
    }

    pub fn harness(&self) -> String {
        to_lower(&self.agent).trim().into()
    }

    pub fn session_kind(&self) -> &str {
        match &self.kind[..] {
            "" => SESSION_KIND_TERMINAL,
            kind => kind,
        }
    }

    /// The letter that this session filed, if it filed one.
    pub fn filed_letter_for(&self, session_id: &str) -> Option<&str> {
        let filed = !session_id.is_empty()
            && !self.letter_file.is_empty()
            && self.letter_session == session_id;
        filed.then_some(&self.letter_file)
    }

    pub fn encode(&self) -> serde_json::Result<String> {
        golang::json(self)
    }

    pub fn decode(body: &[u8]) -> Result<Member, String> {
        gojson::parse(body)
            .map_err(|err| format!("this member's stored record is not readable: {err}"))
    }
}

pub fn members_schema() -> Schema {
    let fields = [("binding_session", "string")];
    let schema = Schema::declare(NAMESPACE, COLLECTION_MEMBERS, &fields, &[]);
    schema.expect("the crew's schema is valid")
}

pub const MAX_ID_CHARS: usize = 40;

/// The name attn itself moves seeds under.
pub const DAEMON_ID: &str = "attn";

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the pattern is valid")
}

static MEMBER_ID: LazyLock<Regex> = LazyLock::new(|| pattern("^[a-z][a-z0-9-]*$"));
static NAME: LazyLock<Regex> = LazyLock::new(|| pattern("^[A-Za-z][A-Za-z0-9-]*$"));
static ID_SHAPED_NAME: LazyLock<Regex> = LazyLock::new(|| pattern("^[A-Za-z]-[A-Za-z0-9]{6}$"));

pub fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("a member id is required".into());
    }
    if id.len() > MAX_ID_CHARS {
        return Err(format!(
            "{} is {} characters and a member id's limit is {MAX_ID_CHARS} — a member's name is said out loud",
            quote(id),
            id.len()
        ));
    }
    if !MEMBER_ID.is_match(id) {
        return Err(format!(
            "{} is not a member id: lowercase letters, digits and - only, starting with a letter, like `trellis`",
            quote(id)
        ));
    }
    if id == DAEMON_ID {
        return Err(format!(
            "{} is the name attn itself moves seeds under; pick another id for a crew member",
            quote(id)
        ));
    }
    validate_document_id(id).map_err(|err| err.to_string())
}

pub fn display_name(id: &str) -> String {
    let id = id.trim();
    if id == DAEMON_ID {
        return id.into();
    }
    let mut letters = id.chars();
    match letters.next() {
        Some(first) => {
            let mut upper = first.to_uppercase();
            let upper = match (upper.next(), upper.next()) {
                (Some(upper), None) => upper,
                _ => first,
            };
            format!("{upper}{}", letters.as_str())
        }
        None => String::new(),
    }
}

pub const MAX_NAME_CHARS: usize = 40;

pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("a crew member name is required".into());
    }
    if name.len() > MAX_NAME_CHARS {
        return Err(format!(
            "{} is too long: a crew member name's limit is {MAX_NAME_CHARS} characters, asked for {}",
            quote(name),
            name.len()
        ));
    }
    if !NAME.is_match(name) {
        return Err(format!(
            "{} is not a crew member name: letters, digits and - only, starting with a letter",
            quote(name)
        ));
    }
    if [CHIEF_ALIAS, DAEMON_ID, "user", "you"].contains(&&to_lower(name)[..]) {
        return Err(format!(
            "{} is reserved; attn uses it to address someone else",
            quote(name)
        ));
    }
    if ID_SHAPED_NAME.is_match(name) {
        return Err(format!(
            "{} looks like an ID; choose a name that does not",
            quote(name)
        ));
    }
    Ok(())
}

pub fn validate_chief_name(name: &str) -> Result<(), String> {
    if equal_fold(name, CHIEF_NAME) {
        return Ok(());
    }
    validate_name(name)
}

pub fn name_from_key(key: &str) -> String {
    let name = display_name(key);
    match validate_name(&name) {
        Ok(()) => name,
        Err(_) => format!("{key}-crew"),
    }
}

/// The name, or the name with the first number that nobody has.
pub fn unused_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.into();
    }
    let numbered = (2_u64..).map(|number| {
        let suffix = format!("-{number}");
        let room = name.floor_char_boundary(MAX_NAME_CHARS - suffix.len());
        format!("{}{suffix}", &name[..room])
    });
    let mut free = numbered.filter(|candidate| !taken(candidate));
    free.next().expect("the numbers do not end")
}

/// The member that a reference names, by its name or as `member:<key>`, among the members of one profile.
pub fn resolve<'a>(reference: &str, members: &'a [Member]) -> Option<&'a Member> {
    let reference = reference.trim();
    if let Some(key) = reference.strip_prefix(CREW_KEY_REF_PREFIX) {
        return keyed(key, members);
    }
    let mut members = members.iter();
    members.find(|member| !reference.is_empty() && equal_fold(&member.name, reference))
}

pub fn keyed<'a>(key: &str, members: &'a [Member]) -> Option<&'a Member> {
    members.iter().find(|member| equal_fold(&member.id, key))
}

/// The members whose homes are in the folder: those with a charter and an id for a name.
pub fn scan_homes(fs: &Fs, dir: &str, mut warn: impl FnMut(String)) -> Result<Vec<Member>, String> {
    let entries = match fs.read_dir(dir) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        read => read.map_err(|err| {
            let err = PathError::new("open", dir, err);
            format!("reading crew homes at {dir}: {err}")
        })?,
    };
    let mut members = Vec::new();
    for entry in entries {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        if fs.metadata(entry.path().join(CHARTER_FILE_NAME)).is_err() {
            continue;
        }
        if let Err(err) = validate_id(&id) {
            let home = filepath::join(&[dir, &id]);
            warn(format!("crew: skipping home {home}: {err}"));
            continue;
        }
        members.push(Member {
            id,
            ..Member::default()
        });
    }
    Ok(members)
}
