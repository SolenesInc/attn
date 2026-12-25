use std::collections::BTreeSet;

use attn_rt::golang::quote;
use serde_json::Value;

use crate::garden::validate_id;

use super::{BELL_SEED_ACTIVITY, CATALOG, Policy, text_of};

/// Whom an event leaves out of the bell that it rings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Interpreted {
    /// None for an event that rings nobody.
    pub bell_name: Option<&'static str>,
    pub caused_by_session_id: String,
    excluded_sessions: Vec<String>,
    notified_party: String,
}

impl Interpreted {
    pub fn excluded_sessions(&self) -> &[String] {
        &self.excluded_sessions
    }
}

pub fn interpret(name: &str, seed_id: &str, payload: &[u8]) -> Result<Interpreted, String> {
    validate_id(seed_id).map_err(|err| err.to_string())?;
    let Some(event) = CATALOG.iter().find(|event| event.name == name) else {
        return Err(format!("unknown seed event {}", quote(name)));
    };
    let values = event.decode(payload)?;
    let cause = text_of(&values, "caused_by_session_id");
    let asked = values.get("attention_requested") == Some(&Value::Bool(true));
    let rings = match event.policy {
        Policy::Quiet => false,
        Policy::Ring => true,
        Policy::RingWhenAsked => asked,
    };
    if !rings {
        return Ok(Interpreted {
            caused_by_session_id: cause.into(),
            ..Interpreted::default()
        });
    }
    let sessions = [cause, text_of(&values, "directly_notified_session_id")];
    let sessions = sessions.map(str::trim).into_iter();
    Ok(Interpreted {
        bell_name: Some(BELL_SEED_ACTIVITY),
        caused_by_session_id: cause.into(),
        excluded_sessions: sessions
            .filter(|session| !session.is_empty())
            .map(String::from)
            .collect(),
        notified_party: text_of(&values, "directly_notified").trim().into(),
    })
}

/// The addresses that the roles of SEED_PARTIES resolve to, each once and in order.
pub fn seed_parties(addresses: impl IntoIterator<Item = String>) -> Vec<String> {
    let addresses = addresses.into_iter();
    let named: BTreeSet<String> = addresses
        .map(|address| address.trim().to_string())
        .filter(|address| !address.is_empty())
        .collect();
    named.into_iter().collect()
}

/// Whom the event rings, of the seed's parties. `session_reads` tells whether a session reads what is sent to an address.
pub fn recipients(
    decision: &Interpreted,
    mut parties: Vec<String>,
    session_reads: impl Fn(&str, &str) -> bool,
) -> Vec<String> {
    if decision.bell_name.is_none() {
        return Vec::new();
    }
    parties.retain(|party| {
        let mut excluded = decision.excluded_sessions.iter();
        *party != decision.notified_party
            && !excluded.any(|session| session == party || session_reads(session, party))
    });
    parties
}

/// Whether a bell that was kept for somebody still has them among the seed's parties.
pub fn recipient_eligible(
    bell_name: &str,
    recipient: &str,
    parties: &[String],
) -> Result<bool, String> {
    validate_pending_bell(bell_name)?;
    Ok(parties.iter().any(|party| party == recipient))
}

pub fn validate_pending_bell(name: &str) -> Result<(), String> {
    match name {
        BELL_SEED_ACTIVITY => Ok(()),
        _ => Err(format!(
            "pending bell {} has no retained definition",
            quote(name)
        )),
    }
}
