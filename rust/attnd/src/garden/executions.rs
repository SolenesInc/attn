use attn_garden::garden::{COLLECTION_DISPATCHES, Execution, closed};
use attn_protocol::go_values::{REFUSAL_NOT_TENDER, REFUSAL_WRONG_STATE};
use attn_protocol::{Session, SessionID};
use attn_rt::CancelCtx;
use attn_rt::docstore::{DocError, EXPECT_ABSENT};
use attn_rt::golang::{filepath, rfc3339_nano};
use attn_store::SeedWatch;
use std::sync::Arc;

use super::dispatches::active_crown;
use super::error::{Error, Result, refuse};
use super::log::put;
use super::seeds::Stamp;
use crate::daemon::Daemon;
use crate::repositories::git_executor::{GitTask, GitTaskKind};

const UPDATE_ATTEMPTS: usize = 3;

/// What a session was working in when somebody looked at it.
#[derive(Debug, Clone)]
pub struct Observation {
    pub session: SessionID,
    execution: Execution,
}

/// What a git checkout says about a folder in it.
#[derive(Debug, Clone, Default)]
pub struct CheckoutSeen {
    pub main_repo: String,
    pub subdir: String,
    pub branch: String,
}

fn snapshot(session: &Session, captured_at: String) -> Execution {
    let said = |text: &Option<String>| text.as_deref().unwrap_or_default().trim().to_string();
    Execution {
        session_id: session.id.trim().into(),
        cwd: session.directory.trim().into(),
        agent: session.agent.trim().into(),
        captured_at,
        branch: said(&session.branch),
        repository_root: said(&session.main_repo),
        ..Execution::default()
    }
}

pub fn merge(current: &Execution, observed: &Execution) -> Execution {
    let newer = |current: &String, observed: &String| match observed.is_empty() {
        true => current.clone(),
        false => observed.clone(),
    };
    Execution {
        session_id: match observed.session_id.is_empty() {
            true => current.session_id.clone(),
            false => observed.session_id.clone(),
        },
        machine: current.machine.clone().or(observed.machine.clone()),
        cwd: newer(&current.cwd, &observed.cwd),
        agent: newer(&current.agent, &observed.agent),
        repository_root: newer(&current.repository_root, &observed.repository_root),
        repository_subdir: newer(&current.repository_subdir, &observed.repository_subdir),
        branch: newer(&current.branch, &observed.branch),
        captured_at: newer(&current.captured_at, &observed.captured_at),
        ..current.clone()
    }
}

impl Daemon {
    /// The execution that a session's row and its checkout show now.
    pub async fn observed_execution(self: &Arc<Self>, session: &Session) -> Execution {
        let machine = self.session_machine(&session.id).await;
        self.execution_on(machine, session).await
    }

    /// What git says of a folder of this machine, or what its outpost says. None for a folder in no repository.
    async fn checkout_seen(
        self: &Arc<Self>,
        machine: &str,
        cwd: &str,
        session: &str,
    ) -> Option<CheckoutSeen> {
        if machine != self.store.machine_id() {
            return match self
                .inspect_remote_checkout(&CancelCtx::background(), machine, cwd)
                .await
            {
                Ok(seen) if seen.repo_root.is_empty() => None,
                Ok(seen) => Some(CheckoutSeen {
                    main_repo: seen.main_repo,
                    subdir: seen.repository_subdir,
                    branch: seen.branch,
                }),
                Err(err) => {
                    self.logf(&format!(
                        "garden: kept the monitor view of {session}: {err}"
                    ));
                    None
                }
            };
        }
        let ctx = CancelCtx::background();
        let looking = GitTask::deferred(GitTaskKind::Garden);
        let git = &self.repositories.git;
        let read = git.run(&ctx, looking, |ctx, client| async move {
            let top = client.repo_root(&ctx, cwd).await?;
            let main_repo = client.resolve_main_repo_path(&ctx, &top).await;
            let branch = client.branch_info(&ctx, cwd).await.branch;
            Ok((top, main_repo, branch))
        });
        let (top, main_repo, branch) = read.await.ok()?;
        if top.is_empty() {
            return None;
        }
        let root = self.place(machine, &top).await.path;
        let folder = self.place(machine, cwd).await.path;
        let subdir = filepath::rel(&root, &folder).unwrap_or_default();
        let below = subdir != "." && subdir != ".." && !subdir.starts_with("../");
        Some(CheckoutSeen {
            main_repo,
            subdir: if below { subdir } else { String::new() },
            branch,
        })
    }

    /// Saves what a session's row and its checkout show now.
    pub async fn capture_session_execution(
        self: &Arc<Self>,
        session: &Session,
    ) -> Result<Execution> {
        let observed = Observation {
            execution: self.observed_execution(session).await,
            session: session.id.clone(),
        };
        self.record_execution(&observed).await
    }

    async fn execution_on(
        self: &Arc<Self>,
        machine: Option<String>,
        session: &Session,
    ) -> Execution {
        let mut execution = snapshot(session, rfc3339_nano(self.clock.wall()));
        execution.machine = machine;
        if execution.cwd.is_empty() {
            return execution;
        }
        let Some(machine) = &execution.machine else {
            return execution;
        };
        if let Some(seen) = self
            .checkout_seen(machine, &execution.cwd, &session.id)
            .await
        {
            execution.repository_root = seen.main_repo;
            execution.repository_subdir = seen.subdir;
            if !seen.branch.trim().is_empty() {
                execution.branch = seen.branch.trim().into();
            }
        }
        execution
    }

    pub async fn observe_garden_session(self: &Arc<Self>, id: &str) -> Option<Observation> {
        let session = self.store.session(id.trim()).await?;
        Some(Observation {
            execution: self.observed_execution(&session).await,
            session: session.id,
        })
    }

    pub async fn ensure_observed_execution(
        self: &Arc<Self>,
        id: &str,
        observed: Option<&Observation>,
    ) -> Result<Execution> {
        match observed.filter(|observed| observed.session.as_str() == id.trim()) {
            Some(observed) => self.record_execution(observed).await,
            None => self.ensure_execution(id).await,
        }
    }

    pub async fn ensure_execution(self: &Arc<Self>, id: &str) -> Result<Execution> {
        if let Some(observed) = self.observe_garden_session(id).await {
            return self.record_execution(&observed).await;
        }
        let known = self.garden_dispatch(id).await;
        let usable =
            |known: &Execution| !known.cwd.trim().is_empty() && !known.agent.trim().is_empty();
        known.filter(usable).ok_or_else(|| {
            Error::Other(format!(
                "session {} is not tracked, so its execution context cannot be saved",
                id.trim()
            ))
        })
    }

    async fn crown_is_elsewhere(&self, current: &Execution, session: &str) -> Result<bool> {
        let crown = active_crown(current);
        if crown.is_empty() {
            return Ok(false);
        }
        let (seed, _) = self.read_seed(crown).await?;
        Ok(seed.profile_id != self.store.session_profile_id(session).await?)
    }

    async fn record_execution(&self, observed: &Observation) -> Result<Execution> {
        let session = &observed.session;
        let taken_at = attn_rt::golang::parse_rfc3339(&observed.execution.captured_at);
        self.update_dispatch(session, |current| async move {
            let newer = attn_rt::golang::parse_rfc3339(&current.captured_at) > taken_at;
            if self.crown_is_elsewhere(&current, session).await? || newer {
                return Ok(None);
            }
            Ok(Some(merge(&current, &observed.execution)))
        })
        .await
    }

    /// The execution of a session about to be recorded, which may have no row yet.
    #[expect(dead_code, reason = "delegations are not converted")]
    pub async fn observe_dispatch(self: &Arc<Self>, id: &str, cwd: &str, agent: &str) -> Execution {
        if let Some(session) = self.store.session(id.trim()).await {
            return self.observed_execution(&session).await;
        }
        let session = Session {
            id: id.trim().into(),
            directory: cwd.into(),
            agent: agent.into(),
            ..Session::default()
        };
        let here = Some(self.store.machine_id().to_string());
        self.execution_on(here, &session).await
    }

    /// Records who sent a session to work, and at which seed.
    #[expect(dead_code, reason = "delegations are not converted")]
    pub async fn record_dispatch(
        &self,
        id: &str,
        crown: &str,
        dispatcher: &str,
        from_chief: bool,
        observed: &Execution,
    ) -> Result<()> {
        let (crown, dispatcher) = (crown.trim(), dispatcher.trim());
        let _protection = self.protect_seed_worktrees().await;
        let updating = self.update_dispatch(id, |current| async move {
            let mut next = merge(&current, observed);
            if !crown.is_empty() {
                let successor = current.superseded_by.trim();
                if !successor.is_empty() {
                    return Err(Error::Other(format!(
                        "session {} was already superseded by {successor} while binding it to {crown}",
                        id.trim()
                    )));
                }
                next.crown = crown.into();
            }
            if !dispatcher.is_empty() {
                next.dispatcher = Some(self.party_of_session(dispatcher).await.actor());
            }
            next.from_chief = from_chief;
            Ok(Some(next))
        });
        updating.await.map(|_| ())
    }

    /// Whether a session may be sent to work at a seed.
    #[expect(dead_code, reason = "delegations are not converted")]
    pub async fn validate_dispatch_crown(&self, crown: &str, source: &str) -> Result<()> {
        if crown.is_empty() {
            return Ok(());
        }
        let (seed, _) = self.read_seed(crown).await?;
        if closed(&seed.status) {
            return refuse(
                REFUSAL_WRONG_STATE,
                format!(
                    "{crown} is {}, so there is no open work to dispatch at; reopen it first with `{{attn seed replant {crown}}}`",
                    seed.status
                ),
            );
        }
        let holds = self.parties_now().await.claim_holds(&seed);
        let Some(tender) = seed.tender.filter(|_| holds) else {
            return Ok(());
        };
        if tender == self.party_of_session(source).await {
            return Ok(());
        }
        let tender = self.party_name(&tender).await;
        refuse(
            REFUSAL_NOT_TENDER,
            format!(
                "{crown} is being tended by {tender}, and a seed has one tender at a time; dispatching here would hand it to a new agent.\nWait for {tender} to harvest or park it, plant the work as its own seed, or say what you need on the log: {{attn seed note {crown} -m \"…\"}}"
            ),
        )
    }

    /// Saves what a session's row says, without looking at its checkout.
    pub async fn capture_session_snapshot(&self, session: &Session) -> Result<Execution> {
        self.update_dispatch(&session.id, |current| async move {
            if self.crown_is_elsewhere(&current, &session.id).await? {
                return Ok(None);
            }
            let observed = snapshot(session, rfc3339_nano(self.clock.wall()));
            Ok(Some(merge(&current, &observed)))
        })
        .await
    }

    pub async fn dispatch_document(&self, id: &str) -> Result<Option<(Execution, Stamp)>> {
        let of = self.garden_collection(COLLECTION_DISPATCHES).await?;
        let Some(doc) = self.documents.get(&of, id.trim()).await? else {
            return Ok(None);
        };
        Ok(Some((
            Execution::decode(doc.body.as_bytes())?,
            (&doc).into(),
        )))
    }

    pub async fn garden_dispatch(&self, id: &str) -> Option<Execution> {
        let of = self.garden_collection(COLLECTION_DISPATCHES).await.ok()?;
        let doc = self.documents.get(&of, id).await.ok()??;
        match Execution::decode(doc.body.as_bytes()) {
            Ok(dispatch) => Some(dispatch),
            Err(err) => {
                self.logf(&format!(
                    "garden: dispatch record for {id} has an unreadable body: {err}"
                ));
                None
            }
        }
    }

    /// The seed that a session was sent to, when it is in the session's profile.
    pub async fn dispatch_crown(&self, id: &str) -> Option<String> {
        let dispatch = self.garden_dispatch(id).await?;
        let crown = active_crown(&dispatch);
        if crown.is_empty() {
            return None;
        }
        let (seed, _) = self.read_seed(crown).await.ok()?;
        let profile = self.store.session_profile_id(id).await.ok()?;
        (seed.profile_id == profile).then(|| crown.into())
    }

    /// Changes a session's dispatch record. `update` answers with None to leave it.
    pub async fn update_dispatch<F: Future<Output = Result<Option<Execution>>>>(
        &self,
        id: &str,
        update: impl Fn(Execution) -> F,
    ) -> Result<Execution> {
        let id = id.trim();
        if id.is_empty() {
            return Err(Error::Other("garden execution needs a session id".into()));
        }
        self.garden_collection(COLLECTION_DISPATCHES).await?;
        let mut attempt = 0;
        loop {
            attempt += 1;
            let found = self.dispatch_document(id).await?;
            let expected = found.as_ref().map_or(EXPECT_ABSENT, |(_, stamp)| stamp.rev);
            let current = found.map(|(current, _)| current).unwrap_or(Execution {
                session_id: id.into(),
                ..Execution::default()
            });
            let updated = update(current.clone()).await?;
            let machine = match updated.as_ref().unwrap_or(&current).machine {
                None => self.session_machine(id).await,
                Some(_) => None,
            };
            if updated.is_none() && machine.is_none() {
                return Ok(current);
            }
            let mut next = updated.unwrap_or_else(|| current.clone());
            next.session_id = id.into();
            next.machine = next.machine.or(machine);
            let write = put(COLLECTION_DISPATCHES, id, next.encode()?, Some(expected));
            let committed = match current.crown.is_empty() && !next.crown.is_empty() {
                true => {
                    let watcher = next
                        .dispatcher
                        .as_ref()
                        .and_then(|dispatcher| dispatcher.party());
                    let watch = watcher.map(|watcher| SeedWatch {
                        watcher,
                        seed_id: next.crown.clone(),
                    });
                    let _roles = self.lock_garden_roles().await;
                    let now = self.clock.wall();
                    let commit = self
                        .store
                        .commit_garden_dispatch_writes(vec![write], watch, now);
                    commit.await.map(|_| ())
                }
                false => {
                    let commit = self.documents.commit_all(vec![write], self.clock.wall());
                    commit.await.map(|_| ())
                }
            };
            match committed {
                Ok(()) => {
                    self.announce_committed().await;
                    return Ok(next);
                }
                Err(taken @ DocError::Conflict(_)) if attempt == UPDATE_ATTEMPTS => {
                    return Err(Error::Other(format!(
                        "dispatch {id} changed under all {UPDATE_ATTEMPTS} metadata refresh attempts: {taken}"
                    )));
                }
                Err(DocError::Conflict(_)) => {}
                Err(err) => return Err(err.into()),
            }
        }
    }
}
