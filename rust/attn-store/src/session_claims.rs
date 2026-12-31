use std::collections::HashMap;

use attn_protocol::{SessionID, SessionKind, SessionState};
use attn_rt::gojson;
use rusqlite::Connection;

use crate::error::Result;
use crate::files::Files;
use crate::session_labels::SessionLabels;
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::store_sessions::LaunchIntent;

/// Who may do something as a session: one that is open, or whose id a delegation reserves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionClaim {
    pub id: SessionID,
    pub kind: SessionKind,
    pub state: SessionState,
    pub open: bool,
    pub reserved: bool,
    pub has_launch: bool,
    /// Whether it has a launch intent that can be read.
    pub launch_intent: bool,
    /// Empty for this machine, and for a copy.
    pub host: String,
    pub runtime_live: bool,
    pub label: String,
}

fn decodes_launch_intent(stored: &str) -> bool {
    !stored.trim().is_empty() && gojson::parse::<LaunchIntent>(stored.as_bytes()).is_ok()
}

/// The columns that both files have, in the order of the two queries.
fn open_claim(row: &Row) -> rusqlite::Result<SessionClaim> {
    let labels = SessionLabels {
        user_label: row.get(3)?,
        harness_title: row.get(4)?,
    };
    let id: String = row.get(0)?;
    Ok(SessionClaim {
        label: labels.shown(&id, &row.get::<String>(6)?, &row.get::<String>(5)?),
        id: SessionID::new(id),
        kind: attn_protocol::SessionKind::from_wire(row.get::<String>(1)?),
        state: attn_protocol::SessionState::from_wire(row.get::<String>(2)?),
        open: true,
        launch_intent: decodes_launch_intent(&row.get::<String>(7)?),
        runtime_live: row.get(8)?,
        ..SessionClaim::default()
    })
}

impl Files<'_> {
    fn own_claims(&self) -> rusqlite::Result<Vec<SessionClaim>> {
        self.home().all(
            "SELECT s.id, s.kind, COALESCE(r.state, 'launching'), s.user_label, COALESCE(r.harness_title, ''), s.agent, s.directory, s.launch_intent, COALESCE(r.live, 0), s.host, l.session_id IS NOT NULL
		FROM sessions s
		LEFT JOIN session_runtime r ON r.session_id = s.id
		LEFT JOIN session_launches l ON l.session_id = s.id
		WHERE s.closed_at = ''",
            [],
            |row| {
                Ok(SessionClaim {
                    host: self.wire_host(row.get(9)?),
                    has_launch: row.get(10)?,
                    ..open_claim(row)?
                })
            },
        )
    }
}

fn copied_claims(mirror: &Connection) -> rusqlite::Result<Vec<SessionClaim>> {
    mirror.all(
        "SELECT s.id, s.kind, COALESCE(r.state, 'launching'), s.user_label, COALESCE(r.harness_title, ''), s.agent, s.directory, s.launch_intent, COALESCE(r.live, 0)
			FROM sessions s
			LEFT JOIN session_runtime r ON r.session_id = s.id
			WHERE s.closed_at = ''",
        [],
        open_claim,
    )
}

impl Store {
    pub async fn session_claims(&self) -> Result<Vec<SessionClaim>> {
        let read = |files: &Files| {
            let mut claims = files.own_claims()?;
            let mut at: HashMap<SessionID, usize> = claims
                .iter()
                .map(|claim| claim.id.clone())
                .zip(0..)
                .collect();
            if let Some(mirror) = files.mirror() {
                for claim in copied_claims(mirror)? {
                    if !at.contains_key(&claim.id) {
                        at.insert(claim.id.clone(), claims.len());
                        claims.push(claim);
                    }
                }
            }
            let reserved: Vec<SessionID> = files.home().scalar_column(
                "SELECT DISTINCT session_id FROM delegation_operations WHERE session_id != '' AND state IN ('accepted', 'preparing')",
                [],
            )?;
            for id in reserved {
                match at.get(&id) {
                    Some(at) => claims[*at].reserved = true,
                    None => claims.push(SessionClaim {
                        id,
                        reserved: true,
                        ..SessionClaim::default()
                    }),
                }
            }
            Ok(claims)
        };
        self.0.read(read).await
    }
}
