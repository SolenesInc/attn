//! Links between a root chat session (main) and its linked subagent chat sessions.

use attn_protocol::{Session, SessionID};
use attn_rt::{clock, gojson, golang};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Doing, Result, StoreError};
use crate::files::Files;
use crate::profiles::load_live_profile;
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::store_sessions::LaunchIntent;

const KIND_CHAT: &str = "chat";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionLink {
    pub session_id: SessionID,
    pub profile_id: String,
    pub main_session_id: SessionID,
    pub driver_file: String,
    pub root_conversation: i64,
    pub agent_conversation: i64,
    pub parent_session_id: SessionID,
    pub origin_program: Option<i64>,
    pub separate: bool,
    pub archived: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionDriver {
    pub main_session_id: SessionID,
    pub profile_id: String,
    pub driver_file: String,
    pub root_conversation: i64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnsureLinkedSubagent {
    pub session_id: SessionID,
    pub main_session_id: SessionID,
    pub driver_file: String,
    pub root_conversation: i64,
    pub agent_conversation: i64,
    pub parent_session_id: SessionID,
    pub origin_program: Option<i64>,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct LinkedSubagent {
    pub session: Session,
    pub link: SessionLink,
    pub created: bool,
}

const SELECT_LINK: &str = "SELECT session_id, profile_id, main_session_id, driver_file, root_conversation, agent_conversation, parent_session_id, origin_program, separate, archived, created_at FROM session_links";

const SELECT_DRIVER: &str = "SELECT main_session_id, profile_id, driver_file, root_conversation, updated_at FROM session_drivers";

fn read_link(row: &Row) -> rusqlite::Result<SessionLink> {
    Ok(SessionLink {
        session_id: row.get(0)?,
        profile_id: row.get(1)?,
        main_session_id: row.get(2)?,
        driver_file: row.get(3)?,
        root_conversation: row.get(4)?,
        agent_conversation: row.get(5)?,
        parent_session_id: row.get(6)?,
        origin_program: row.get(7)?,
        separate: row.get::<i64>(8)? != 0,
        archived: row.get::<i64>(9)? != 0,
        created_at: row.get(10)?,
    })
}

fn read_driver(row: &Row) -> rusqlite::Result<SessionDriver> {
    Ok(SessionDriver {
        main_session_id: row.get(0)?,
        profile_id: row.get(1)?,
        driver_file: row.get(2)?,
        root_conversation: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

fn link_of(conn: &Connection, session_id: &str) -> Result<Option<SessionLink>> {
    let query = format!("{SELECT_LINK} WHERE session_id = ?");
    conn.one(&query, [session_id], read_link)
        .optional()
        .doing(|| format!("read session link {session_id}"))
}

fn driver_of(conn: &Connection, main_session_id: &str) -> Result<Option<SessionDriver>> {
    let query = format!("{SELECT_DRIVER} WHERE main_session_id = ?");
    conn.one(&query, [main_session_id], read_driver)
        .optional()
        .doing(|| format!("read session driver {main_session_id}"))
}

fn inherited_launch_intent(raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    let Ok(mut intent) = gojson::parse::<LaunchIntent>(raw.as_bytes()) else {
        return String::new();
    };
    intent.command = None;
    intent.unattended_launch = Default::default();
    golang::json(&intent).unwrap_or_default()
}

struct MainRow {
    profile_id: String,
    agent: String,
    kind: String,
    lifetime: String,
    directory: String,
    host: String,
    launch_intent: String,
    closed_at: String,
}

fn load_main_row(tx: &Connection, main_session_id: &str) -> Result<Option<MainRow>> {
    tx.one(
        "SELECT profile_id, agent, kind, lifetime, directory, host, launch_intent, closed_at FROM sessions WHERE id = ?",
        [main_session_id],
        |row| {
            Ok(MainRow {
                profile_id: row.get(0)?,
                agent: row.get(1)?,
                kind: row.get(2)?,
                lifetime: row.get(3)?,
                directory: row.get(4)?,
                host: row.get(5)?,
                launch_intent: row.get(6)?,
                closed_at: row.get(7)?,
            })
        },
    )
    .optional()
    .doing(|| format!("load main session {main_session_id}"))
}

impl Store {
    pub async fn set_session_driver(
        &self,
        main_session_id: &str,
        driver_file: &str,
        root_conversation: i64,
    ) -> Result<SessionDriver> {
        let main_session_id = main_session_id.trim().to_string();
        let driver_file = driver_file.trim().to_string();
        let write = move |files: &mut Files| {
            if main_session_id.is_empty() || driver_file.is_empty() || root_conversation <= 0 {
                return Err(StoreError::new(
                    "session driver requires main session, driver file, and positive root conversation",
                ));
            }
            let tx = files.begin()?;
            if link_of(&tx, &main_session_id)?.is_some() {
                return Err(StoreError::new(format!(
                    "linked subagent {main_session_id} cannot act as main driver"
                )));
            }
            let Some(main) = load_main_row(&tx, &main_session_id)? else {
                return Err(StoreError::new(format!(
                    "main session {main_session_id} does not exist"
                )));
            };
            if !main.closed_at.is_empty() {
                return Err(StoreError::new(format!(
                    "main session {main_session_id} is closed"
                )));
            }
            if main.kind != KIND_CHAT {
                return Err(StoreError::new(format!(
                    "session {main_session_id} is not a chat"
                )));
            }
            let now = golang::rfc3339_nano(clock::process().wall());
            tx.exec(
                "INSERT INTO session_drivers (main_session_id, profile_id, driver_file, root_conversation, updated_at)
                 VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(main_session_id) DO UPDATE SET
                   profile_id = excluded.profile_id,
                   driver_file = excluded.driver_file,
                   root_conversation = excluded.root_conversation,
                   updated_at = excluded.updated_at",
                params![main_session_id, main.profile_id, driver_file, root_conversation, now],
            )
            .doing(|| format!("save session driver for {main_session_id}"))?;
            tx.commit()?;
            Ok(SessionDriver {
                main_session_id,
                profile_id: main.profile_id,
                driver_file,
                root_conversation,
                updated_at: now,
            })
        };
        self.0.locked(write).await
    }

    pub async fn session_driver(&self, main_session_id: &str) -> Option<SessionDriver> {
        let main_session_id = main_session_id.trim().to_string();
        if main_session_id.is_empty() {
            return None;
        }
        let read = move |files: &Files| driver_of(files.home(), &main_session_id);
        self.0.read(read).await.ok().flatten()
    }

    pub async fn ensure_linked_subagent_session(
        &self,
        req: EnsureLinkedSubagent,
    ) -> Result<LinkedSubagent> {
        let write = move |files: &mut Files| {
            let main_id = req.main_session_id.trim();
            let driver_file = req.driver_file.trim();
            let parent_id = req.parent_session_id.trim();
            let candidate_id = req.session_id.trim();
            if main_id.is_empty() || driver_file.is_empty() || parent_id.is_empty() {
                return Err(StoreError::new(
                    "binding requires main session, driver file, and parent session",
                ));
            }
            if req.root_conversation <= 0
                || req.agent_conversation <= 0
                || req.agent_conversation == req.root_conversation
            {
                return Err(StoreError::new(
                    "binding requires positive distinct root and agent conversation IDs",
                ));
            }

            let tx = files.begin()?;
            if link_of(&tx, main_id)?.is_some() {
                return Err(StoreError::new(format!(
                    "linked subagent {main_id} cannot act as main"
                )));
            }
            let Some(main) = load_main_row(&tx, main_id)? else {
                return Err(StoreError::new(format!(
                    "main session {main_id} does not exist"
                )));
            };
            if !main.closed_at.is_empty() {
                return Err(StoreError::new(format!("main session {main_id} is closed")));
            }
            if main.kind != KIND_CHAT {
                return Err(StoreError::new(format!("session {main_id} is not a chat")));
            }
            let closing: bool = tx
                .value(
                    "SELECT EXISTS(SELECT 1 FROM session_teardown_tombstones WHERE session_id = ?)",
                    [main_id],
                )
                .doing(|| format!("check teardown tombstone for {main_id}"))?;
            if closing {
                return Err(StoreError::new(format!(
                    "main session {main_id} is closing"
                )));
            }
            if main.profile_id.is_empty() {
                return Err(StoreError::new(format!(
                    "main session {main_id} has no profile"
                )));
            }
            load_live_profile(&tx, &main.profile_id)
                .doing(|| format!("check profile for {main_id}"))?;

            if let Some(active_driver) = driver_of(&tx, main_id)?
                && (active_driver.driver_file != driver_file
                    || active_driver.root_conversation != req.root_conversation)
            {
                return Err(StoreError::new(format!(
                    "binding for {main_id} targets stale driver or root conversation"
                )));
            }

            if parent_id != main_id {
                let Some(parent_link) = link_of(&tx, parent_id)? else {
                    return Err(StoreError::new(format!(
                        "parent session {parent_id} is not linked to {main_id}"
                    )));
                };
                if parent_link.main_session_id != main_id
                    || parent_link.profile_id != main.profile_id
                    || parent_link.driver_file != driver_file
                    || parent_link.root_conversation != req.root_conversation
                {
                    return Err(StoreError::new(format!(
                        "parent session {parent_id} belongs to another family, profile, or root"
                    )));
                }
                let parent_closed: Option<String> = tx
                    .value("SELECT closed_at FROM sessions WHERE id = ?", [parent_id])
                    .optional()
                    .doing(|| format!("check parent session {parent_id}"))?;
                if !matches!(parent_closed.as_deref(), Some("")) {
                    return Err(StoreError::new(format!(
                        "parent session {parent_id} is not live"
                    )));
                }
            }

            let existing_query = format!(
                "{SELECT_LINK} WHERE main_session_id = ? AND driver_file = ? AND root_conversation = ? AND agent_conversation = ?"
            );
            let existing = tx
                .one(
                    &existing_query,
                    params![
                        main_id,
                        driver_file,
                        req.root_conversation,
                        req.agent_conversation
                    ],
                    read_link,
                )
                .optional()
                .doing(|| "check existing session link")?;

            if let Some(link) = existing {
                if link.profile_id != main.profile_id {
                    return Err(StoreError::new(format!(
                        "existing link {} crosses profile boundary",
                        link.session_id
                    )));
                }
                let child_closed: Option<String> = tx
                    .value(
                        "SELECT closed_at FROM sessions WHERE id = ?",
                        [&link.session_id],
                    )
                    .optional()
                    .doing(|| format!("check linked session {}", link.session_id))?;
                if !matches!(child_closed.as_deref(), Some("")) {
                    return Err(StoreError::new(format!(
                        "linked session {} is closed",
                        link.session_id
                    )));
                }
                tx.commit()?;
                let (session, _) = files.open_session(&link.session_id);
                let session = session.ok_or_else(|| {
                    StoreError::new(format!("linked session {} is missing", link.session_id))
                })?;
                return Ok(LinkedSubagent {
                    session,
                    link,
                    created: false,
                });
            }

            if candidate_id.is_empty() {
                return Err(StoreError::new(
                    "binding requires a candidate session ID for a new subagent",
                ));
            }
            let exists_id: bool = tx
                .value(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?)",
                    [candidate_id],
                )
                .doing(|| format!("check candidate session {candidate_id}"))?;
            if exists_id {
                return Err(StoreError::new(format!(
                    "session ID {candidate_id} already exists"
                )));
            }

            let now = golang::rfc3339_nano(clock::process().wall());
            let label = req.label.trim();
            let launch_intent = inherited_launch_intent(&main.launch_intent);
            let lifetime = if main.lifetime.trim().is_empty() {
                "in_server"
            } else {
                main.lifetime.as_str()
            };
            tx.exec(
                "INSERT INTO sessions
                 (id, user_label, agent, kind, lifetime, directory, profile_id, parent_session_id, priority, created_at, host, command_terminal, launch_intent)
                 VALUES (?, ?, ?, ?, ?, ?, ?, '', 0, ?, ?, 0, ?)",
                params![
                    candidate_id,
                    label,
                    main.agent,
                    KIND_CHAT,
                    lifetime,
                    main.directory,
                    main.profile_id,
                    now,
                    main.host,
                    launch_intent,
                ],
            )
            .doing(|| format!("insert linked subagent session {candidate_id}"))?;

            tx.exec(
                "INSERT INTO session_runtime
                 (session_id, state, state_since, state_updated_at, last_seen, branch, is_worktree, main_repo, repository, repository_origin, live, agent)
                 SELECT ?, 'idle', ?, ?, ?, COALESCE(branch, ''), COALESCE(is_worktree, 0), main_repo, COALESCE(repository, ''), COALESCE(repository_origin, ''), 1, ?
                 FROM (SELECT 1) LEFT JOIN session_runtime ON session_runtime.session_id = ?",
                params![candidate_id, now, now, now, main.agent, main_id],
            )
            .doing(|| format!("insert runtime for linked subagent {candidate_id}"))?;

            tx.exec(
                "INSERT INTO session_links
                 (session_id, profile_id, main_session_id, driver_file, root_conversation, agent_conversation, parent_session_id, origin_program, separate, archived, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, 0, ?)",
                params![
                    candidate_id,
                    main.profile_id,
                    main_id,
                    driver_file,
                    req.root_conversation,
                    req.agent_conversation,
                    parent_id,
                    req.origin_program,
                    now,
                ],
            )
            .doing(|| format!("insert session link {candidate_id}"))?;

            tx.commit()?;
            let (session, _) = files.open_session(candidate_id);
            let session = session.ok_or_else(|| {
                StoreError::new(format!("inserted subagent session {candidate_id} missing"))
            })?;
            let link = SessionLink {
                session_id: candidate_id.into(),
                profile_id: main.profile_id,
                main_session_id: main_id.into(),
                driver_file: driver_file.into(),
                root_conversation: req.root_conversation,
                agent_conversation: req.agent_conversation,
                parent_session_id: parent_id.into(),
                origin_program: req.origin_program,
                separate: false,
                archived: false,
                created_at: now,
            };
            Ok(LinkedSubagent {
                session,
                link,
                created: true,
            })
        };
        self.0.locked(write).await
    }

    pub async fn session_link(&self, session_id: &str) -> Option<SessionLink> {
        let session_id = session_id.trim().to_string();
        if session_id.is_empty() {
            return None;
        }
        let read = move |files: &Files| link_of(files.home(), &session_id);
        self.0.read(read).await.ok().flatten()
    }

    pub async fn session_links_for_main(&self, main_session_id: &str) -> Vec<SessionLink> {
        let main_session_id = main_session_id.trim().to_string();
        if main_session_id.is_empty() {
            return Vec::new();
        }
        let read = move |files: &Files| {
            let query = format!(
                "{SELECT_LINK} WHERE main_session_id = ? ORDER BY agent_conversation, session_id"
            );
            files
                .home()
                .all(&query, [&main_session_id], read_link)
                .doing(|| format!("list session links for {main_session_id}"))
        };
        self.0.read(read).await.unwrap_or_default()
    }

    pub async fn open_session_links_for_main(&self, main_session_id: &str) -> Vec<SessionLink> {
        let main_session_id = main_session_id.trim().to_string();
        if main_session_id.is_empty() {
            return Vec::new();
        }
        let read = move |files: &Files| {
            let query = "SELECT l.session_id, l.profile_id, l.main_session_id, l.driver_file, l.root_conversation, l.agent_conversation, l.parent_session_id, l.origin_program, l.separate, l.archived, l.created_at
                FROM session_links l
                JOIN sessions s ON s.id = l.session_id
                WHERE l.main_session_id = ? AND s.closed_at = ''
                ORDER BY l.agent_conversation, l.session_id";
            files
                .home()
                .all(query, [&main_session_id], read_link)
                .doing(|| format!("list open session links for {main_session_id}"))
        };
        self.0.read(read).await.unwrap_or_default()
    }

    pub async fn session_link_by_agent(
        &self,
        main_session_id: &str,
        driver_file: &str,
        root_conversation: i64,
        agent_conversation: i64,
    ) -> Option<SessionLink> {
        let main_session_id = main_session_id.trim().to_string();
        let driver_file = driver_file.trim().to_string();
        if main_session_id.is_empty() || driver_file.is_empty() {
            return None;
        }
        let read = move |files: &Files| {
            let query = format!(
                "{SELECT_LINK} WHERE main_session_id = ? AND driver_file = ? AND root_conversation = ? AND agent_conversation = ?"
            );
            files
                .home()
                .one(
                    &query,
                    params![
                        main_session_id,
                        driver_file,
                        root_conversation,
                        agent_conversation
                    ],
                    read_link,
                )
                .optional()
                .doing(|| "lookup session link by agent conversation")
        };
        self.0.read(read).await.ok().flatten()
    }

    pub async fn set_session_link_separate(
        &self,
        session_id: &str,
        separate: bool,
    ) -> Result<bool> {
        let session_id = session_id.trim().to_string();
        let write = move |files: &mut Files| {
            let changed = files
                .home()
                .exec(
                    "UPDATE session_links SET separate = ? WHERE session_id = ?",
                    params![i64::from(separate), session_id],
                )
                .doing(|| format!("update separate flag for {session_id}"))?;
            Ok(changed > 0)
        };
        self.0.locked(write).await
    }

    pub async fn set_session_link_archived(
        &self,
        session_id: &str,
        archived: bool,
    ) -> Result<bool> {
        let session_id = session_id.trim().to_string();
        let write = move |files: &mut Files| {
            let changed = files
                .home()
                .exec(
                    "UPDATE session_links SET archived = ? WHERE session_id = ?",
                    params![i64::from(archived), session_id],
                )
                .doing(|| format!("update archived flag for {session_id}"))?;
            Ok(changed > 0)
        };
        self.0.locked(write).await
    }

    /// Resolves any family member (main or linked subagent) to its main session ID.
    pub async fn family_main_session_id(&self, session_id: &str) -> SessionID {
        match self.session_link(session_id).await {
            Some(link) => link.main_session_id,
            None => session_id.trim().into(),
        }
    }

    /// Reopens a closed main session together with all of its closed linked subagent sessions in one transaction.
    pub async fn reopen_family_sessions(&self, main_session_id: &str) -> Result<Vec<SessionID>> {
        let main_session_id = main_session_id.trim().to_string();
        let write = move |files: &mut Files| {
            let reopening = || format!("reopen family {main_session_id}");
            let tx = files.begin().doing(reopening)?;
            let mut ids = vec![main_session_id.clone()];
            let children: Vec<String> = tx
                .column(
                    "SELECT session_id FROM session_links WHERE main_session_id = ? ORDER BY agent_conversation, session_id",
                    [&main_session_id],
                )
                .doing(reopening)?;
            ids.extend(children);

            let mut reopened = Vec::new();
            for id in ids {
                let profile_id: Option<String> = tx
                    .value(
                        "SELECT profile_id FROM sessions WHERE id = ? AND closed_at <> ''",
                        [&id],
                    )
                    .optional()
                    .doing(reopening)?;
                let Some(profile_id) = profile_id else {
                    continue;
                };
                if !profile_id.is_empty() {
                    load_live_profile(&tx, &profile_id).doing(reopening)?;
                }
                tx.exec(
                    "UPDATE sessions SET closed_at = '', closed_by = '', close_reason = '' WHERE id = ?",
                    [&id],
                )
                .doing(reopening)?;
                tx.exec(
                    "UPDATE session_runtime SET live = 0 WHERE session_id = ?",
                    [&id],
                )
                .doing(|| format!("reopen session {id} runtime live"))?;
                reopened.push(id);
            }
            tx.commit().doing(reopening)?;
            Ok(reopened)
        };
        self.0.locked(write).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use attn_protocol::Session;
    use attn_rt::files;

    use super::*;
    use crate::{Opened, Options, Store};

    async fn setup_store() -> (tempfile::TempDir, Store, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("home.db");
        let store = files::run(move |fs| {
            let db = attn_schema::open_upgraded_store(fs, &path, &|_| ()).unwrap();
            let opened = Opened {
                path: path.clone(),
                home: db.home,
                machine: db.machine,
                mirror: db.mirror,
            };
            Store::over(
                opened,
                Options {
                    clock: clock::process(),
                    logf: Arc::new(|_| {}),
                    open_mirror: Box::new(|fs, p| {
                        attn_schema::mirror_db::open(fs, p, &|_| ()).map_err(|e| e.to_string())
                    }),
                },
            )
            .unwrap()
        })
        .await;
        let p1 = store.create_profile("Alpha", "").await.unwrap().0.id;
        let p2 = store.create_profile("Beta", "").await.unwrap().0.id;
        (dir, store, p1, p2)
    }

    async fn add_chat(store: &Store, id: &str, profile_id: &str) {
        let session = Session {
            id: id.into(),
            label: id.into(),
            agent: "codex".into(),
            kind: "chat".into(),
            directory: "/tmp/work".into(),
            profile_id: profile_id.into(),
            ..Session::default()
        };
        store.add_checked(session, id).await.unwrap();
        store
            .set_session_lifetime(id, attn_harness::harness::Lifetime::InServer)
            .await
            .unwrap();
        store
            .set_launch_intent(
                id,
                LaunchIntent {
                    agent_tools: true,
                    yolo_mode: false,
                    ..LaunchIntent::default()
                },
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn ensure_linked_subagent_is_atomic_idempotent_and_enforces_boundaries() {
        let (_dir, store, p1, p2) = setup_store().await;
        add_chat(&store, "main-1", &p1).await;
        add_chat(&store, "main-2", &p2).await;

        store
            .set_session_driver("main-1", "drv-1", 1)
            .await
            .unwrap();

        let first = store
            .ensure_linked_subagent_session(EnsureLinkedSubagent {
                session_id: "sub-1".into(),
                main_session_id: "main-1".into(),
                driver_file: "drv-1".into(),
                root_conversation: 1,
                agent_conversation: 2,
                parent_session_id: "main-1".into(),
                origin_program: Some(15),
                label: "Replay checker".into(),
            })
            .await
            .unwrap();
        assert!(first.created);
        assert_eq!(first.session.id, "sub-1");
        assert_eq!(first.session.profile_id, p1);
        assert_eq!(first.session.parent_session_id, None);
        assert_eq!(first.link.parent_session_id, "main-1");
        assert_eq!(first.link.origin_program, Some(15));
        assert!(store.launch_intent("sub-1").await.unwrap().agent_tools);
        let (_, _, lifetime) = store.session_lifetime("sub-1").await;
        assert_eq!(lifetime, attn_harness::harness::Lifetime::InServer);

        let again = store
            .ensure_linked_subagent_session(EnsureLinkedSubagent {
                session_id: "sub-duplicate".into(),
                main_session_id: "main-1".into(),
                driver_file: "drv-1".into(),
                root_conversation: 1,
                agent_conversation: 2,
                parent_session_id: "main-1".into(),
                origin_program: Some(15),
                label: "Replay checker".into(),
            })
            .await
            .unwrap();
        assert!(!again.created);
        assert_eq!(again.session.id, "sub-1");
        assert!(store.session("sub-duplicate").await.is_none());

        let grand = store
            .ensure_linked_subagent_session(EnsureLinkedSubagent {
                session_id: "sub-2".into(),
                main_session_id: "main-1".into(),
                driver_file: "drv-1".into(),
                root_conversation: 1,
                agent_conversation: 3,
                parent_session_id: "sub-1".into(),
                origin_program: None,
                label: "Crash probe".into(),
            })
            .await
            .unwrap();
        assert!(grand.created);
        assert_eq!(grand.link.parent_session_id, "sub-1");

        assert!(
            store
                .ensure_linked_subagent_session(EnsureLinkedSubagent {
                    session_id: "bad-main".into(),
                    main_session_id: "sub-1".into(),
                    driver_file: "drv-1".into(),
                    root_conversation: 1,
                    agent_conversation: 4,
                    parent_session_id: "sub-1".into(),
                    origin_program: None,
                    label: "Bad".into(),
                })
                .await
                .is_err()
        );
        assert!(store.session("bad-main").await.is_none());

        assert!(
            store
                .ensure_linked_subagent_session(EnsureLinkedSubagent {
                    session_id: "bad-cross".into(),
                    main_session_id: "main-1".into(),
                    driver_file: "drv-1".into(),
                    root_conversation: 1,
                    agent_conversation: 5,
                    parent_session_id: "main-2".into(),
                    origin_program: None,
                    label: "Cross".into(),
                })
                .await
                .is_err()
        );
        assert!(store.session("bad-cross").await.is_none());

        store
            .set_session_driver("main-1", "drv-1", 9)
            .await
            .unwrap();
        assert!(
            store
                .ensure_linked_subagent_session(EnsureLinkedSubagent {
                    session_id: "bad-stale".into(),
                    main_session_id: "main-1".into(),
                    driver_file: "drv-1".into(),
                    root_conversation: 1,
                    agent_conversation: 6,
                    parent_session_id: "main-1".into(),
                    origin_program: None,
                    label: "Stale".into(),
                })
                .await
                .is_err()
        );
        assert!(store.session("bad-stale").await.is_none());
    }
}
