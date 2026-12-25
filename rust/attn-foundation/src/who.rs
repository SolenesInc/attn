use attn_rt::golang::quote;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MemberKey(String);

/// What a stored key may be: lowercase letters, digits and -, starting with a letter, at most 40 characters.
fn is_member_key(text: &str) -> bool {
    let word = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    text.len() <= 40 && text.starts_with(|c: char| c.is_ascii_lowercase()) && text.bytes().all(word)
}

impl MemberKey {
    pub fn parse(stored: &str) -> Result<MemberKey, String> {
        if !is_member_key(stored) {
            return Err(format!(
                "invalid stored member key {}: lowercase letters, digits and -, starting with a letter, at most 40 characters",
                quote(stored)
            ));
        }
        Ok(MemberKey(stored.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for MemberKey {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Ref {
    Session(String),
    Member(MemberKey),
    TenderOf(String),
    Client(String),
    User,
    Attn,
    Supervisor,
}

/// An agent: a session, or a crew member whichever session it runs in. Go's zero value is None of an Option.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Party(Ref);

/// Who did something.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Actor(Ref);

/// Whom something is sent to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Address(Ref);

pub const NOBODY: &str = "who: an empty value is never stored";

fn parse(text: &str) -> Result<Ref, String> {
    let invalid = || format!("invalid who reference {}", quote(text));
    match text {
        "user" => return Ok(Ref::User),
        "attn" => return Ok(Ref::Attn),
        "supervisor" => return Ok(Ref::Supervisor),
        _ => {}
    }
    let (prefix, id) = text.split_once(':').ok_or_else(invalid)?;
    if id.is_empty() || id.contains(char::is_whitespace) {
        return Err(invalid());
    }
    match prefix {
        "session" => Ok(Ref::Session(id.to_string())),
        "member" => Ok(Ref::Member(MemberKey::parse(id)?)),
        "seed" => Ok(Ref::TenderOf(id.to_string())),
        "client" => Ok(Ref::Client(id.to_string())),
        _ => Err(invalid()),
    }
}

impl std::fmt::Display for Ref {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ref::Session(id) => write!(to, "session:{id}"),
            Ref::Member(key) => write!(to, "member:{key}"),
            Ref::TenderOf(id) => write!(to, "seed:{id}"),
            Ref::Client(id) => write!(to, "client:{id}"),
            Ref::User => to.write_str("user"),
            Ref::Attn => to.write_str("attn"),
            Ref::Supervisor => to.write_str("supervisor"),
        }
    }
}

/// A reference made from an id that no reference can be read from is refused where it would be stored.
fn encode(r: &Ref) -> Result<String, String> {
    if matches!(r, Ref::Session(id) | Ref::TenderOf(id) | Ref::Client(id) if id.is_empty()) {
        return Err(NOBODY.into());
    }
    let text = r.to_string();
    parse(&text)?;
    Ok(text)
}

impl Party {
    pub fn parse(text: &str) -> Result<Party, String> {
        match parse(text)? {
            party @ (Ref::Session(_) | Ref::Member(_)) => Ok(Party(party)),
            _ => Err(format!("{} is not a party", quote(text))),
        }
    }

    pub fn member(key: MemberKey) -> Party {
        Party(Ref::Member(key))
    }

    pub fn session(id: impl Into<String>) -> Party {
        Party(Ref::Session(id.into()))
    }

    pub fn actor(self) -> Actor {
        Actor(self.0)
    }

    pub fn address(self) -> Address {
        Address(self.0)
    }

    pub fn as_session(&self) -> Option<&str> {
        as_session(&self.0)
    }

    pub fn as_member(&self) -> Option<&MemberKey> {
        as_member(&self.0)
    }
}

impl Actor {
    pub const USER: Actor = Actor(Ref::User);
    pub const ATTN: Actor = Actor(Ref::Attn);
    pub const SUPERVISOR: Actor = Actor(Ref::Supervisor);

    pub fn parse(text: &str) -> Result<Actor, String> {
        match parse(text)? {
            Ref::TenderOf(_) => Err(format!("{} is not an actor", quote(text))),
            actor => Ok(Actor(actor)),
        }
    }

    pub fn client(id: impl Into<String>) -> Actor {
        Actor(Ref::Client(id.into()))
    }

    pub fn as_client(&self) -> Option<&str> {
        match &self.0 {
            Ref::Client(id) => Some(id),
            _ => None,
        }
    }

    /// Whether it is an agent or a client, which have names of their own.
    pub fn has_own_name(&self) -> bool {
        !matches!(self.0, Ref::User | Ref::Attn | Ref::Supervisor)
    }

    pub fn party(&self) -> Option<Party> {
        let party = matches!(self.0, Ref::Session(_) | Ref::Member(_));
        party.then(|| Party(self.0.clone()))
    }
}

impl Address {
    pub fn parse(text: &str) -> Result<Address, String> {
        match parse(text)? {
            Ref::User | Ref::Attn | Ref::Supervisor | Ref::Client(_) => {
                Err(format!("{} is not an address", quote(text)))
            }
            address => Ok(Address(address)),
        }
    }

    pub fn session(id: impl Into<String>) -> Address {
        Address(Ref::Session(id.into()))
    }

    pub fn tender_of(seed: impl Into<String>) -> Address {
        Address(Ref::TenderOf(seed.into()))
    }

    pub fn as_session(&self) -> Option<&str> {
        as_session(&self.0)
    }

    pub fn as_member(&self) -> Option<&MemberKey> {
        as_member(&self.0)
    }

    pub fn as_tender_of(&self) -> Option<&str> {
        match &self.0 {
            Ref::TenderOf(seed) => Some(seed),
            _ => None,
        }
    }
}

fn as_session(r: &Ref) -> Option<&str> {
    match r {
        Ref::Session(id) => Some(id),
        _ => None,
    }
}

fn as_member(r: &Ref) -> Option<&MemberKey> {
    match r {
        Ref::Member(key) => Some(key),
        _ => None,
    }
}

/// Reads a column or a field that may be empty, which is how Go reads its zero value.
pub fn or_nobody<T>(
    text: Option<&str>,
    parse: impl FnOnce(&str) -> Result<T, String>,
) -> Result<Option<T>, String> {
    match text {
        None | Some("") => Ok(None),
        Some(text) => parse(text).map(Some),
    }
}

macro_rules! stored {
    ($($who:ident)*) => {$(
        impl std::fmt::Display for $who {
            fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(to)
            }
        }

        impl Serialize for $who {
            fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                to.serialize_str(&encode(&self.0).map_err(serde::ser::Error::custom)?)
            }
        }

        impl<'de> Deserialize<'de> for $who {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                $who::parse(&String::deserialize(from)?).map_err(serde::de::Error::custom)
            }
        }

        impl ToSql for $who {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                let text = encode(&self.0);
                let text = text.map_err(|err| rusqlite::Error::ToSqlConversionFailure(err.into()))?;
                Ok(text.into())
            }
        }

        impl FromSql for $who {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                let text = match value {
                    ValueRef::Text(text) | ValueRef::Blob(text) => text,
                    _ => return Err(FromSqlError::InvalidType),
                };
                let text = std::str::from_utf8(text).map_err(FromSqlError::other)?;
                $who::parse(text).map_err(|err| FromSqlError::Other(err.into()))
            }
        }
    )*};
}

stored! { Party Actor Address }
