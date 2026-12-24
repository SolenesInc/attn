use attn_protocol::SessionID;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Doing, Result, StoreError};
use crate::profiles::load_live_profile;
use crate::session_ledger::session_is_closed;
use crate::sql::Sql;
use crate::store::Store;

/// A conversation that a server started under a session, to be given a session of its own.
#[derive(Default)]
pub struct Adoption {
    pub id: SessionID,
    pub parent: SessionID,
    pub conversation: String,
    pub harness_title: String,
    pub reopen: bool,
    /// Asked under the store's lock, so it may only read memory.
    pub can_reopen: Option<Box<dyn Fn(&str) -> bool + Send>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdoptionOutcome {
    pub session: SessionID,
    pub created: bool,
    pub reopened: bool,
}

fn record_adopted_title(tx: &Connection, id: &str, title: &str) -> Result<()> {
    if title.is_empty() {
        return Ok(());
    }
    tx.exec(
        "INSERT INTO session_runtime (session_id, harness_title) VALUES (?, ?)
		ON CONFLICT(session_id) DO UPDATE SET harness_title = excluded.harness_title",
        [id, title],
    )
    .doing(|| format!("record the title of adopted session {id}"))?;
    Ok(())
}

fn adopt(tx: &Connection, a: &Adoption, created_at: String) -> Result<(AdoptionOutcome, bool)> {
    let conversation = &a.conversation;
    let under = || format!("adopt under session {}", a.parent);
    let parent: Option<(String, String, String, String)> = tx
        .one(
            "SELECT profile_id, directory, agent, host FROM sessions WHERE id = ? AND closed_at = ''",
            [&a.parent],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .doing(under)?;
    let Some((profile, _, agent, host)) = parent else {
        return Err(session_is_closed().context(under()));
    };

    let holder = params![profile, agent, host, conversation];
    let existing: Option<SessionID> = tx
        .value(
            "SELECT id FROM sessions WHERE profile_id = ? AND agent = ? AND host = ? AND resume_session_id = ? AND closed_at = '' LIMIT 1",
            holder,
        )
        .optional()
        .doing(|| format!("check existing holder of {conversation}"))?;
    if let Some(session) = existing {
        let outcome = AdoptionOutcome {
            session,
            ..AdoptionOutcome::default()
        };
        return Ok((outcome, false));
    }

    let other: Option<String> = tx
        .value(
            "SELECT profile_id FROM sessions WHERE profile_id != ? AND agent = ? AND host = ? AND resume_session_id = ? AND closed_at = '' LIMIT 1",
            holder,
        )
        .optional()
        .doing(|| format!("check cross-profile holder of {conversation}"))?;
    if let Some(other) = other {
        return Err(StoreError::new(format!(
            "conversation {conversation} is open in a session of profile {other}"
        )));
    }

    let closed: Option<SessionID> = tx
        .value(
            "SELECT id FROM sessions WHERE profile_id = ? AND agent = ? AND host = ? AND resume_session_id = ? AND closed_at <> '' ORDER BY closed_at DESC LIMIT 1",
            holder,
        )
        .optional()
        .doing(|| format!("check closed holder of {conversation}"))?;
    if let Some(closed) = closed {
        let nothing = (AdoptionOutcome::default(), false);
        if !a.reopen {
            return Ok(nothing);
        }
        let closing: bool = tx
            .value(
                "SELECT EXISTS(SELECT 1 FROM session_teardown_tombstones WHERE session_id = ?)",
                [&closed],
            )
            .doing(|| format!("check teardown of {closed}"))?;
        if closing || a.can_reopen.as_ref().is_some_and(|can| !can(&closed)) {
            return Ok(nothing);
        }
        let reopening = || format!("reopen adopted session {closed}");
        if !profile.is_empty() {
            load_live_profile(tx, &profile).doing(reopening)?;
        }
        tx.exec(
            "
			UPDATE sessions
			SET closed_at = '', closed_by = '', close_reason = '', lifetime = 'server'
			WHERE id = ?",
            [&closed],
        )
        .doing(reopening)?;
        tx.exec(
            "DELETE FROM session_exit_screens WHERE session_id = ?",
            [&closed],
        )
        .doing(|| format!("clear exit screen of {closed}"))?;
        record_adopted_title(tx, &closed, &a.harness_title)?;
        let outcome = AdoptionOutcome {
            session: closed,
            reopened: true,
            created: false,
        };
        return Ok((outcome, true));
    }

    if !profile.is_empty() {
        load_live_profile(tx, &profile).doing(|| format!("adopt conversation {conversation}"))?;
    }
    tx.exec(
        "
		INSERT INTO sessions (
			id, user_label, agent, kind, directory, profile_id, launched_at, context_window_cap,
			resume_session_id, launch_intent, priority, created_at, host, lifetime
		)
		SELECT ?, '', agent, kind, directory, profile_id, '', context_window_cap,
			?, launch_intent, priority, ?, host, 'server'
		FROM sessions WHERE id = ?",
        params![a.id, conversation, created_at, a.parent],
    )
    .doing(|| format!("insert adopted session {}", a.id))?;
    record_adopted_title(tx, &a.id, &a.harness_title)?;
    let outcome = AdoptionOutcome {
        session: a.id.clone(),
        created: true,
        reopened: false,
    };
    Ok((outcome, true))
}

impl Store {
    pub async fn commit_adoption(&self, mut adoption: Adoption) -> Result<AdoptionOutcome> {
        adoption.conversation = adoption.conversation.trim().to_string();
        adoption.harness_title = adoption.harness_title.trim().to_string();
        let a = &adoption;
        if a.id.is_empty() || a.parent.is_empty() || a.conversation.is_empty() {
            return Err(StoreError::new(
                "adopt server conversation: id, parent and conversation are required",
            ));
        }
        self.0
            .locked(move |files| {
                let tx = files
                    .begin()
                    .doing(|| format!("adopt conversation {}", adoption.conversation))?;
                let at = golang::rfc3339_nano(files.store.clock.wall());
                let (outcome, wrote) = adopt(&tx, &adoption, at)?;
                if wrote {
                    let doing = if outcome.reopened {
                        "reopen adopted session"
                    } else {
                        "insert adopted session"
                    };
                    tx.commit()
                        .doing(|| format!("{doing} {}", outcome.session))?;
                }
                Ok(outcome)
            })
            .await
    }

    pub async fn record_adopted_title(&self, id: &SessionID, title: &str) -> Result<()> {
        let (id, title) = (id.to_string(), title.trim().to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                record_adopted_title(&tx, &id, &title)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }
}
