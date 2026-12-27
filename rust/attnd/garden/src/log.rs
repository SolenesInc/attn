use std::time::SystemTime;

use attn_garden::garden::{
    COLLECTION_NOTES, COLLECTION_SEEDS, LinkedDocument, Moment, NAMESPACE, Note, Seed,
    WAIT_END_SEED_CLOSED, WaitEnd, closed,
};
use attn_git::worktree_maintenance::ForegroundProtection;
use attn_protocol::go_values::STATUS_GROWING;
use attn_protocol::{SeedLinkedDocument, SeedNote};
use attn_rt::docstore::{Conflict, DocError};
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_store::{SeedChangeEffects, SeedWait, WaitEnding};

use crate::prelude::*;
use attnd_base::garden::error::Result;
use attnd_base::garden::log::{MINT_ATTEMPTS, SeedChange, every_note_id_taken, put};
use attnd_base::garden::parties::Parties;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::garden::seeds::Stamp;

pub fn note_wire(parties: &Parties, note: &Note, created_at: SystemTime) -> SeedNote {
    SeedNote {
        author: parties.actor(note.author.as_ref()),
        body: note.body.clone(),
        created_at: golang::rfc3339(created_at),
        document: note.document.as_ref().map(document_wire),
        id: note.id.clone(),
        kind: note.kind.clone(),
        seed_id: note.seed.clone(),
        seq: None,
    }
}

pub fn document_wire(document: &LinkedDocument) -> SeedLinkedDocument {
    let said = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
    SeedLinkedDocument {
        kind: document.kind.clone(),
        notebook_document_id: said(&document.notebook_document_id),
        path: said(&document.path),
        repository: said(&document.repository),
        url: said(&document.url),
    }
}

#[methods]
impl SeedChange {
    fn wait_ending(&self, seed: &Seed, now: SystemTime) -> Option<WaitEnding> {
        if self.wait.is_some() {
            return None;
        }
        let end = match &self.end {
            Some(end) => end.clone(),
            None if seed.status == STATUS_GROWING => {
                return Some(WaitEnding::by_new_tender(seed.tender.clone(), now));
            }
            None => WaitEnd {
                at: Moment(now),
                cause: WAIT_END_SEED_CLOSED.into(),
                detail: format!("{} {}", seed.id, seed.status),
                woke: None,
            },
        };
        Some(WaitEnding {
            end,
            unless_tender: None,
        })
    }

    fn effects(&self, seed: &Seed, now: SystemTime) -> SeedChangeEffects {
        SeedChangeEffects {
            seed_id: seed.id.clone(),
            post: self.typed.clone(),
            withdraw: self.withdrawn.clone(),
            wait: self.wait.clone().map(|wait| SeedWait {
                profile_id: seed.profile_id.clone(),
                tender: seed.tender.clone(),
                wait,
                ..SeedWait::default()
            }),
            end: self.wait_ending(seed, now),
        }
    }
}

/// A seed as it was written, and the entries of the change.
pub struct WrittenSeed {
    pub stamp: Stamp,
    pub entries: Vec<SeedNote>,
}

pub fn join_detail(detail: &str, more: &str) -> String {
    match detail {
        "" => more.into(),
        detail => format!("{detail} — {more}"),
    }
}

#[methods]
impl Daemon {
    pub async fn announce_garden_commit(&self) {
        pausepoint::at(pausepoints::GARDEN_COMMIT_ANNOUNCING).await;
        self.announce_committed().await;
    }

    /// Keeps automatic cleanup away from worktrees while seeds change, because it reads which worktrees the seeds need.
    pub async fn protect_seed_worktrees(&self) -> ForegroundProtection {
        let maintenance = &self.repositories.maintenance;
        let ctx = CancelCtx::background();
        maintenance.protect_from_automatic_cleanup(&ctx).await
    }

    pub async fn write_seed_change(
        &self,
        seed: &Seed,
        expected: i64,
        change: &SeedChange,
    ) -> Result<WrittenSeed> {
        let protection = self.protect_seed_worktrees().await;
        self.write_seed_change_protected(&protection, seed, expected, change)
            .await
    }

    /// Writes the seed with its log and everything that the change does, in one commit.
    pub async fn write_seed_change_protected(
        &self,
        _: &ForegroundProtection,
        seed: &Seed,
        expected: i64,
        change: &SeedChange,
    ) -> Result<WrittenSeed> {
        let body = seed.encode()?;
        let mut attempt = 0;
        let (log, now, rev) = loop {
            attempt += 1;
            let log = change.log()?;
            let mut writes = vec![put(
                COLLECTION_SEEDS,
                &seed.id,
                body.clone(),
                Some(expected),
            )];
            writes.extend(log.writes.iter().cloned());
            let now = self.clock.wall();
            let effects = change.effects(seed, now);
            let commit = self
                .store
                .commit_seed_change(writes, log.events.clone(), effects, now);
            match commit.await {
                Ok((written, _)) => break (log, now, written[0].rev),
                Err(DocError::Conflict(taken)) if is_note(&taken) => {
                    if attempt == MINT_ATTEMPTS {
                        let taken = DocError::Conflict(taken);
                        return Err(every_note_id_taken(&taken).into());
                    }
                }
                Err(err) => return Err(err.into()),
            }
        };
        if closed(&seed.status) {
            self.forget_tender_resume(&seed.id);
        }
        self.announce_garden_commit().await;
        let written = Stamp {
            rev,
            created_at: now,
            updated_at: now,
        };
        let stamp = match self.read_seed(&seed.id).await {
            Ok((_, stamp)) => stamp,
            Err(_) => written,
        };
        let parties = self.parties_now().await;
        let entries = log.notes.iter().map(|note| note_wire(&parties, note, now));
        let entries = entries.collect();
        if closed(&seed.status) {
            self.post_awaited_seed_closed(seed).await;
        }
        Ok(WrittenSeed { stamp, entries })
    }
}

pub fn is_note(taken: &Conflict) -> bool {
    taken.namespace == NAMESPACE && taken.collection == COLLECTION_NOTES
}
