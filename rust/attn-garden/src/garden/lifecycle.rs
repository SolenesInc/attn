use std::sync::Arc;

use attn_foundation::protocol::RefusedError;
use attn_foundation::shortid;
use attn_foundation::who::{Actor, Party};
use attn_protocol::SessionID;
use attn_protocol::go_values::{
    ENTRY_KINDS, GARDEN_LIFECYCLE_MOVES, GardenLifecycleMove, MAX_NOTE_BYTES, NOTE_KIND_ATTACH,
    NOTE_KIND_DETACH, NOTE_KIND_HANDOFF, NOTE_KIND_NOTE, REFUSAL_INVALID_INPUT, REFUSAL_LIMIT,
    REFUSAL_NOT_TENDER, REFUSAL_WRONG_STATE, STATUS_HARVESTED, STATUS_WITHERED,
};
use attn_rt::gojson::{self, from_json, to_json};
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{self, quote};

use super::{LinkedDocument, NOTE_ID_PREFIX, Refusable, Seed, chars, check_plot_close, refuse};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Tend,
    Park,
    Harvest,
    Wither,
    Replant,
}

impl Verb {
    pub const ALL: [Verb; 5] = [
        Verb::Tend,
        Verb::Park,
        Verb::Harvest,
        Verb::Wither,
        Verb::Replant,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Verb::Tend => "tend",
            Verb::Park => "park",
            Verb::Harvest => "harvest",
            Verb::Wither => "wither",
            Verb::Replant => "replant",
        }
    }

    pub fn parse(raw: &str) -> Refusable<Verb> {
        let name = to_lower(raw);
        let known = Verb::ALL
            .into_iter()
            .find(|verb| verb.as_str() == name.trim());
        known.ok_or_else(|| {
            let moves = Verb::ALL.map(Verb::as_str).join(", ");
            RefusedError::new(
                REFUSAL_INVALID_INPUT,
                format!(
                    "{} is not something a seed does; the moves are {moves}",
                    quote(raw)
                ),
            )
        })
    }

    fn rule(self) -> &'static GardenLifecycleMove {
        let mut rules = GARDEN_LIFECYCLE_MOVES.iter();
        let rule = rules.find(|rule| rule.verb == self.as_str());
        rule.expect("every verb has a move")
    }

    fn closes(self) -> bool {
        closed(self.rule().to)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Ask {
    /// None in a request that names nobody.
    pub actor: Option<Actor>,
    /// None for the user, who never claims a seed.
    pub claimant: Option<Party>,
    pub reason: String,
    pub force: bool,
    pub cause_session: SessionID,
    pub directly_notified_session: SessionID,
    pub suppress_notification: bool,
}

pub fn closed(status: &str) -> bool {
    [STATUS_HARVESTED, STATUS_WITHERED].contains(&status)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    Lapsed,
    Held,
    /// attn is still starting, so nobody knows whether the tender runs.
    Unknown,
}

/// What the daemon knows of a seed's tender when somebody asks for a move.
#[derive(Debug, Clone)]
pub struct Standing {
    pub claim: Claim,
    /// The one who asks is above the tender in its delegation chain, or is the profile's chief.
    pub oversees: bool,
    pub tender_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Means {
    Tender,
    Standing,
    Force,
}

impl Means {
    pub fn as_str(self) -> &'static str {
        match self {
            Means::Tender => "tender",
            Means::Standing => "standing",
            Means::Force => "force",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// The seed already stands where the verb would put it.
    Unchanged,
    Moved {
        seed: Box<Seed>,
        by: Means,
        /// Whose claim the move ended without being theirs to end.
        displaced: Option<Party>,
    },
}

pub fn transition(
    seed: &Seed,
    verb: Verb,
    ask: &Ask,
    standing: &Standing,
    open_children: &[Arc<Seed>],
) -> Refusable<Outcome> {
    let rule = verb.rule();
    let reason = ask.reason.trim();
    if seed.status != rule.to && !rule.from.contains(&&seed.status[..]) {
        return refuse_state(seed, verb);
    }
    if verb.closes() && seed.status != rule.to {
        check_plot_close(seed, open_children)?;
    }
    if rule.claims && ask.claimant.is_none() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "tending {id} records who claims it, and the user never claims a seed; run it from an attn session, or assign it to a crew member: {{attn seed tend {id} --for <name>}}",
                id = seed.id
            ),
        );
    }
    let (by, displaced) = right_to_move(seed, ask, standing)?;
    if verb.closes() {
        validate_reason(reason, &seed.id)?;
    } else if !reason.is_empty() {
        validate_note(reason)?;
    }
    if seed.status == rule.to && (!rule.claims || seed.tender == ask.claimant) {
        return Ok(Outcome::Unchanged);
    }
    if verb == Verb::Harvest && reason.is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "harvesting {id} records what got done: {{attn seed harvest {id} -m \"what got done\"}}",
                id = seed.id
            ),
        );
    }

    let mut next = seed.clone();
    next.status = rule.to.into();
    next.tender = ask.claimant.clone().filter(|_| rule.claims);
    if verb.closes() {
        next.reason = reason.into();
        next.harvest_when = None;
    }
    if verb == Verb::Replant {
        next.reason = String::new();
    }
    if verb.closes() || verb == Verb::Replant {
        next.pulse = String::new();
        next.pulse_at = String::new();
    }
    Ok(Outcome::Moved {
        seed: Box::new(next),
        by,
        displaced,
    })
}

fn right_to_move(seed: &Seed, ask: &Ask, standing: &Standing) -> Refusable<(Means, Option<Party>)> {
    let theirs = seed.tender.as_ref().filter(|held| {
        standing.claim != Claim::Lapsed
            && ask.claimant.as_ref() != Some(held)
            && ask.actor != Some((*held).clone().actor())
    });
    let Some(held) = theirs else {
        return Ok((Means::Tender, None));
    };
    let by = if ask.force {
        Means::Force
    } else if standing.oversees {
        Means::Standing
    } else if standing.claim == Claim::Unknown {
        return refuse_while_starting(seed, &standing.tender_name);
    } else {
        return refuse_takeover(seed, &standing.tender_name);
    };
    Ok((by, Some(held.clone())))
}

fn refuse_while_starting<T>(seed: &Seed, tender: &str) -> Refusable<T> {
    refuse(
        REFUSAL_NOT_TENDER,
        format!(
            "{} is being tended by {tender}, and attn is still starting, so it does not know yet whether {tender} is running; try again in a few seconds, or use --force to act now, and the log records it",
            seed.id
        ),
    )
}

fn refuse_takeover<T>(seed: &Seed, tender: &str) -> Refusable<T> {
    refuse(
        REFUSAL_NOT_TENDER,
        format!(
            "{} is being tended by {tender}; only its tender, sessions above it in its delegation chain, or the profile's chief move it; --force acts anyway and the log records it",
            seed.id
        ),
    )
}

fn refuse_state<T>(seed: &Seed, verb: Verb) -> Refusable<T> {
    let (id, status, verb) = (&seed.id, &seed.status, verb.as_str());
    let text = match closed(status) {
        true => format!(
            "{id} is {status}, and a closed seed reopens before it moves again: `{{attn seed replant {id}}}`, then {verb} it"
        ),
        false => format!("{id} is {status} and cannot be {verb}ed from there"),
    };
    refuse(REFUSAL_WRONG_STATE, text)
}

from_json! {
    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Note {
        pub id: String,
        pub seed: String,
        pub kind: String,
        pub body: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub author: Option<Actor> as "golang::none_if_empty",
        #[serde(skip_serializing_if = "Option::is_none")]
        pub document: Option<LinkedDocument>,
    }
}
to_json!(Note);

pub const NOTE_KIND_CHECK: &str = "check";
pub const NOTE_KIND_EDIT: &str = "edit";
pub const NOTE_KIND_MOVE: &str = "move";
pub const NOTE_KIND_LINK: &str = "link";
pub const NOTE_KIND_ANSWER: &str = "answer";
pub const NOTE_KIND_AUTHORIZATION: &str = "authorization";

/// The kinds that an agent writes. The others are written by the change that they record.
pub const NOTE_KINDS: [&str; 4] = [
    NOTE_KIND_NOTE,
    NOTE_KIND_HANDOFF,
    NOTE_KIND_ATTACH,
    NOTE_KIND_DETACH,
];

pub fn parse_entry_kind(raw: &str) -> Refusable<&'static str> {
    let kind = to_lower(raw);
    match ENTRY_KINDS.iter().find(|known| **known == kind.trim()) {
        Some(known) => Ok(known),
        None => refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "{} is not a kind of log entry; the kinds are {}",
                quote(raw),
                ENTRY_KINDS.join(", ")
            ),
        ),
    }
}

pub fn carries_document(kind: &str) -> bool {
    [NOTE_KIND_ATTACH, NOTE_KIND_DETACH].contains(&kind)
}

pub fn parse_note_kind(raw: &str) -> Refusable<&'static str> {
    let kind = to_lower(raw);
    let kind = kind.trim();
    if kind.is_empty() {
        return Ok(NOTE_KIND_NOTE);
    }
    if let Some(known) = NOTE_KINDS.into_iter().find(|known| *known == kind) {
        return Ok(known);
    }
    let text = match kind {
        NOTE_KIND_CHECK => "a check note is written by the check move it records: `{attn seed check report|confirm|reject|uncheck|reopen <id> <C#>}`; a plain note keeps kind note".into(),
        NOTE_KIND_EDIT => "an edit entry is written by `{attn seed edit}` or `{attn seed rollback}`; a plain note keeps kind note".into(),
        NOTE_KIND_MOVE | NOTE_KIND_LINK => format!(
            "a {kind} entry is written by the change it records; a plain note keeps kind note"
        ),
        NOTE_KIND_ANSWER => "an answer entry is written when the user answers an ask; a plain note keeps kind note".into(),
        NOTE_KIND_AUTHORIZATION => "an authorization entry is written when {attn delegate --authorization} or {attn seed authorization} changes the seed's authorization; a plain note keeps kind note".into(),
        _ => format!(
            "{} is not a kind of note; the kinds are {}",
            quote(raw),
            NOTE_KINDS.join(", ")
        ),
    };
    refuse(REFUSAL_INVALID_INPUT, text)
}

pub const MAX_REASON_CHARS: i64 = 400;
pub const SHOW_NOTES: usize = 5;

pub fn validate_reason(reason: &str, seed_id: &str) -> Refusable<()> {
    let length = chars(reason.trim());
    if length > MAX_REASON_CHARS {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "that reason is {length} characters and the limit is {MAX_REASON_CHARS}; the detail belongs on the log (`{{attn seed note {seed_id} -m …}}`)"
            ),
        );
    }
    Ok(())
}

pub fn trim_reason(reason: &str) -> String {
    let reason = reason.trim();
    if chars(reason) <= MAX_REASON_CHARS {
        return reason.into();
    }
    let kept: String = reason.chars().take(MAX_REASON_CHARS as usize - 1).collect();
    format!("{}…", kept.trim())
}

pub fn validate_note(body: &str) -> Refusable<()> {
    if body.trim().is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            "a note needs something in it: `{attn seed note <id> -m \"what happened\"}`",
        );
    }
    if body.len() as i64 > MAX_NOTE_BYTES {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "that note is {} bytes and the limit is {MAX_NOTE_BYTES}; a note is what happened and what you learned, not an archive",
                body.len()
            ),
        );
    }
    Ok(())
}

pub fn new_note_id() -> String {
    shortid::new(NOTE_ID_PREFIX)
}

impl Note {
    pub fn encode(&self) -> serde_json::Result<String> {
        golang::json(self)
    }

    pub fn decode(body: &[u8]) -> Result<Note, String> {
        gojson::parse(body).map_err(|err| format!("this note's stored body is not readable: {err}"))
    }
}
