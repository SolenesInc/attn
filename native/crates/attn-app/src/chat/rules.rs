use attn_protocol::{
    ApprovalRule, ApprovalRuleRevokeMessage, ApprovalRulesMessage, ChatResultMessage,
};
use rune::Tx;

use crate::State;

/// The selected profile's lasting rules as the daemon last listed them. Nothing pushes a change
/// to them, so whoever changes one reads them again.
#[derive(Default)]
pub(crate) struct Rules {
    profile: String,
    held: Option<Vec<ApprovalRule>>,
    asking: bool,
    error: Option<String>,
}

fn of(state: &State) -> Option<&Rules> {
    let rules = &state.window.desk.chats.rules;
    (rules.profile == state.facts.profiles.selected).then_some(rules)
}

pub(crate) fn held(state: &State) -> Option<&[ApprovalRule]> {
    of(state)?.held.as_deref()
}

/// The rules while no read is on its way, so an answer's new rule is never judged against the
/// list read before it.
pub(crate) fn settled(state: &State) -> Option<&[ApprovalRule]> {
    of(state).filter(|r| !r.asking)?.held.as_deref()
}

pub(crate) fn error(state: &State) -> Option<&str> {
    of(state)?.error.as_deref()
}

/// Reads the rules unless they are held, on their way, or could not be read.
pub(crate) fn ensure(state: &mut State, tx: &mut Tx) {
    if of(state).is_some_and(|r| r.held.is_some() || r.asking || r.error.is_some()) {
        return;
    }
    read(state, tx);
}

pub(crate) fn read(state: &mut State, tx: &mut Tx) {
    let profile = state.facts.profiles.selected.clone();
    let rules = &mut state.window.desk.chats.rules;
    if rules.profile != profile {
        *rules = Rules {
            profile: profile.clone(),
            ..Rules::default()
        };
    }
    rules.asking = true;
    state.ask(
        |request_id| ApprovalRulesMessage {
            request_id,
            ..ApprovalRulesMessage::new()
        },
        move |state, answer, _tx: &mut Tx| {
            let chats = &mut state.window.desk.chats;
            if chats.rules.profile != profile {
                return;
            }
            chats.rules.asking = false;
            match answer
                .outcome()
                .map(|reply| reply.parse::<ChatResultMessage>())
            {
                Ok(Some(result)) => {
                    chats.rules.held = Some(result.rules.unwrap_or_default());
                    chats.rules.error = None;
                }
                Ok(None) => chats.rules.error = Some("Could not read the approval rules".into()),
                Err(why) => chats.rules.error = Some(why),
            }
            chats.revision += 1;
        },
        tx,
    );
}

/// Revokes each rule, then reads the rules again.
pub(crate) fn revoke(state: &mut State, session: Option<String>, ids: Vec<String>, tx: &mut Tx) {
    if let Some(session) = &session {
        super::talk::clear_refused(state, session);
    }
    for id in ids {
        let owner = session.clone();
        state.ask(
            |request_id| ApprovalRuleRevokeMessage {
                id,
                request_id,
                ..ApprovalRuleRevokeMessage::new()
            },
            move |state, answer, tx: &mut Tx| {
                if let Err(why) = answer.outcome() {
                    match &owner {
                        Some(session) => {
                            super::talk::refuse(state, session, "Could not revoke the rule", why);
                            state.tick(tx);
                        }
                        None => state
                            .window
                            .notify(format!("Could not revoke the rule: {why}"), tx),
                    }
                }
                read(state, tx);
            },
            tx,
        );
    }
}

/// The rules one answer made: the answer stores every pattern it allows at once, as one tool
/// and scope, in the session it was given in.
pub(crate) fn made_with<'a>(
    rules: &'a [ApprovalRule],
    first: &'a ApprovalRule,
) -> impl Iterator<Item = &'a ApprovalRule> {
    rules.iter().filter(move |rule| {
        rule.made_in == first.made_in
            && rule.made_at == first.made_at
            && rule.scope == first.scope
            && rule.tool == first.tool
    })
}

/// A pattern as the person reads it: the empty pattern allows every call of its tool.
pub(crate) fn pattern_words(tool: &str, pattern: &str) -> String {
    if pattern.is_empty() {
        format!("every {tool} call")
    } else {
        pattern.to_owned()
    }
}
