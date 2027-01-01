use std::collections::{HashMap, HashSet};

use attn_foundation::who::Actor;
use attn_garden::crew::{self, Member};
use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::docstore::{self, Change, Write, Written};
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, params};

use crate::bus;
use crate::conversation::SessionConversation;
use crate::crew_members::record_member_session;
use crate::error::{Doing, Result};
use crate::files::Files;
use crate::launch_desktops::bind_terminal;
use crate::profiles::{
    Arranging, load_desktop, pane_creation_times, remove_session_tiles, require_terminal,
    write_arrangement,
};
use crate::session_ledger::{SessionClose, session_is_closed};
use crate::sql::Sql;
use crate::store::Store;
use crate::terminal_views::route_through_terminal;

/// A terminal that goes on from one session to another.
#[derive(Debug, Clone, Default)]
pub struct Succession {
    pub from: SessionID,
    /// Opened when it is not there, or else taken over with what the conversation now is.
    pub to: SessionID,
    pub label: String,
    pub conversation: SessionConversation,
    /// attn closes when it names nobody.
    pub close: SessionClose,
    pub keep_from: bool,
    /// Leaves a successor that is there as it is.
    pub keep_to: bool,
    /// The terminals that run. The successor lets go of its others.
    pub live: HashSet<attn_protocol::TerminalID>,
    /// The crew member whose day goes on in the successor, or empty for none.
    pub member: String,
    /// Whether the successor started with attn's tools, where that is known.
    pub agent_tools: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SuccessionOutcome {
    pub closed_asks: Vec<String>,
    pub member_day: Written,
}

/// The events that commit with a succession. An empty name is no event.
#[derive(Debug, Clone, Default)]
pub struct SuccessionFacts {
    pub member_updated: String,
    pub member_bound: String,
    pub registered: String,
    pub ask_closed: String,
    pub arranged: Option<Event>,
}

impl Store {
    pub async fn commit_succession(
        &self,
        mut succession: Succession,
        terminal: &str,
        facts: SuccessionFacts,
    ) -> Result<SuccessionOutcome> {
        require_terminal(terminal)?;
        succession.close.by.get_or_insert(Actor::ATTN);
        let terminal = terminal.to_string();
        let commit = move |files: &mut Files| {
            let succeed = |at: &Arranging| succeed(files, at, &succession, &terminal, &facts);
            let outcome = files.arrange(|_| None, succeed)??;
            if !succession.keep_from {
                files.forget_session_cost(succession.from.as_str());
            }
            Ok(outcome)
        };
        self.0.locked(commit).await
    }
}

fn succeed(
    files: &Files,
    at: &Arranging,
    succession: &Succession,
    terminal: &str,
    facts: &SuccessionFacts,
) -> Result<SuccessionOutcome> {
    let (tx, clock) = (at.tx, &at.store.clock);
    let (from, to) = (&succession.from, &succession.to);
    let succeeding = || format!("succeed session {from}");
    let open = "SELECT 1 FROM sessions WHERE id = ? AND closed_at = ''";
    let open: Option<i64> = tx
        .value(open, [from.as_str()])
        .optional()
        .doing(succeeding)?;
    if open.is_none() {
        return Err(session_is_closed().context(succeeding()));
    }
    let moment = golang::rfc3339_nano(clock.wall());
    open_successor(tx, succession, &moment).doing(|| format!("open successor {to}"))?;
    let shown_on: Option<String> = tx
        .value(
            "SELECT desktop_id FROM desktop_panes WHERE runtime_id = ?",
            [terminal],
        )
        .optional()?;
    remove_session_tiles(tx, at.now, to.as_str(), &succession.live)
        .doing(|| format!("close the dead panes of {to}"))?;
    unbind_dead_terminals(tx, to.as_str(), &succession.live)?;
    bind_terminal(tx, terminal, to.as_str())?;
    route_through_terminal(
        tx,
        &at.store.machine_id,
        terminal,
        from.as_str(),
        to.as_str(),
    )?;
    if let Some(desktop) = shown_on {
        show_successor(at, &desktop, terminal, to.as_str())?;
    }
    let mut outcome = SuccessionOutcome::default();
    let member = &succession.member;
    if !member.is_empty() {
        outcome.member_day = move_member_day(at, member, from.as_str(), to.as_str())
            .doing(|| format!("move crew member {member}'s day to {to}"))?;
        if outcome.member_day.changed {
            let names = [&facts.member_updated, &facts.member_bound].into_iter();
            let named = names.filter(|name| !name.is_empty());
            let told: Vec<Event> = named.map(|name| Event::new(name, member)).collect();
            bus::append(tx, &told, clock.wall())
                .doing(|| format!("announce crew member {member} update"))?;
        }
    }
    if !facts.registered.is_empty() {
        let registered = Event::new(&facts.registered, to.as_str());
        bus::append(tx, &[registered], clock.wall())
            .doing(|| format!("announce successor {to}"))?;
    }
    if let Some(arranged) = &facts.arranged {
        bus::append(tx, std::slice::from_ref(arranged), clock.wall())
            .doing(|| format!("announce the place of successor {to}"))?;
    }
    if succession.keep_from {
        return Ok(outcome);
    }
    tx.exec(
        "UPDATE sessions SET opened_by_agent = ? WHERE opened_by_agent = ?",
        [to.as_str(), from.as_str()],
    )
    .doing(succeeding)?;
    let closed = files
        .close_session_in(
            tx,
            from.as_str(),
            &succession.close,
            &moment,
            &facts.ask_closed,
        )
        .doing(succeeding)?;
    outcome.closed_asks = closed.map(|(asks, _)| asks).unwrap_or_default();
    Ok(outcome)
}

fn open_successor(tx: &Connection, succession: &Succession, at: &str) -> Result<()> {
    let query = "SELECT 1 FROM sessions WHERE id = ?";
    let exists: Option<i64> = tx.value(query, [succession.to.as_str()]).optional()?;
    match exists {
        None => insert_successor(tx, succession, at),
        Some(_) if succession.keep_to => Ok(()),
        Some(_) => take_over(tx, succession, at),
    }
}

fn insert_successor(tx: &Connection, succession: &Succession, at: &str) -> Result<()> {
    let agent_tools = succession.agent_tools.map(|carried| carried.to_string());
    tx.exec(
        "INSERT INTO sessions (id, user_label, agent, kind, directory, profile_id, launched_at, context_window_cap, memory_limit,
			resume_session_id, transcript_path, launch_intent, command_terminal, succeeds, priority, created_at, host)
		SELECT ?, ?, agent, kind, directory, profile_id, launched_at, context_window_cap, memory_limit,
			?, ?, CASE WHEN ? IS NULL OR launch_intent = '' THEN launch_intent ELSE json_set(launch_intent, '$.agent_tools', json(?)) END,
			command_terminal, id, priority, ?, host
		FROM sessions WHERE id = ?",
        params![
            succession.to.as_str(),
            succession.label,
            succession.conversation.native_id,
            succession.conversation.transcript_path.as_unverified_str(),
            agent_tools,
            agent_tools,
            at,
            succession.from.as_str()
        ],
    )?;
    Ok(())
}

fn take_over(tx: &Connection, succession: &Succession, at: &str) -> Result<()> {
    let to = succession.to.as_str();
    tx.exec(
        "UPDATE sessions SET closed_at = '', closed_by = '', close_reason = '', launched_at = ?,
			resume_session_id = ?, transcript_path = ?, succeeds = ?,
			(launch_intent, command_terminal, memory_limit) = (SELECT launch_intent, command_terminal, memory_limit FROM sessions WHERE id = ?)
		WHERE id = ?",
        params![
            at,
            succession.conversation.native_id,
            succession.conversation.transcript_path.as_unverified_str(),
            succession.from.as_str(),
            succession.from.as_str(),
            to
        ],
    )?;
    tx.exec(
        "DELETE FROM session_teardown_tombstones WHERE session_id = ?",
        [to],
    )?;
    tx.exec(
        "DELETE FROM session_exit_screens WHERE session_id = ?",
        [to],
    )?;
    Ok(())
}

fn unbind_dead_terminals(
    tx: &Connection,
    session: &str,
    live: &HashSet<attn_protocol::TerminalID>,
) -> Result<()> {
    let query = "SELECT terminal_id FROM terminal_bindings WHERE session_id = ?";
    let bound: Vec<String> = tx.column(query, [session])?;
    for terminal in bound
        .iter()
        .filter(|terminal| !live.contains(terminal.as_str()))
    {
        tx.exec(
            "DELETE FROM terminal_bindings WHERE terminal_id = ?",
            [terminal],
        )?;
    }
    Ok(())
}

/// The successor takes the terminal's tile, which stays as old as it is.
fn show_successor(at: &Arranging, desktop_id: &str, terminal: &str, to: &str) -> Result<()> {
    let mut desktop = load_desktop(at.tx, desktop_id)?;
    let mut created_at = pane_creation_times(at.tx, desktop_id)?;
    let mut switched = HashMap::new();
    for pane in &mut desktop.panes {
        if pane.runtime_id == terminal {
            pane.session_id = SessionID::new(to);
            let since = created_at.remove(&pane.pane_id).unwrap_or_default();
            switched.insert(pane.pane_id.clone(), since);
        }
    }
    write_arrangement(at.tx, at.now, desktop, &switched)
        .doing(|| format!("show successor {to}"))?;
    Ok(())
}

/// Changes nothing for a member whose day is in another session.
fn move_member_day(at: &Arranging, key: &str, from: &str, to: &str) -> Result<Written> {
    let members = docstore::collection_in(at.tx, crew::NAMESPACE, crew::COLLECTION_MEMBERS)?;
    let Some(members) = members else {
        return Ok(Written::default());
    };
    let Some(document) = docstore::document_in(at.tx, &members, key)? else {
        return Ok(Written::default());
    };
    let mut member = Member::decode(document.body.as_bytes())?;
    if member.binding_session.as_str() != from {
        return Ok(Written::default());
    }
    member.binding_session = SessionID::new(to);
    let write = Write {
        namespace: crew::NAMESPACE.into(),
        collection: crew::COLLECTION_MEMBERS.into(),
        id: key.into(),
        change: Change::Put(member.encode()?),
        expected: Some(document.rev),
    };
    let now = at.store.clock.wall();
    let mut written = at.store.documents.writing().commit(at.tx, &[write], now)?;
    record_member_session(at.tx, key, to)?;
    Ok(written.remove(0))
}
