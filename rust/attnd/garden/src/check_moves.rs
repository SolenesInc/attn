use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::who::Actor;
use attn_garden::garden::{
    Check, CheckEvidence, CheckMove, CheckVerb, apply_check_move, current_linked_documents,
    validate_id,
};
use attn_protocol::go_values::REFUSAL_CONFLICT;
use attn_protocol::{
    SeedCheck, SeedCheckAttachment, SeedCheckDefinition, SeedCheckMessage, SeedCheckResult,
    SeedFile,
};
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_base::garden::error::{Error, Result, refuse};
use attnd_base::garden::log::{LogEntry, SeedChange};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const ATTEMPTS: usize = 3;

pub fn check_definitions(wire: &[SeedCheckDefinition]) -> Vec<Check> {
    let checks = wire.iter().map(|check| Check {
        id: check
            .id
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_uppercase(),
        text: check.text.trim().into(),
        shared: check.shared.unwrap_or_default(),
        removed: false,
    });
    checks.collect()
}

pub fn join_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// Marks the evidence whose file is gone from the seed, or is not as it was when somebody reported it.
pub fn mark_evidence_changed_since_report(checks: Option<&mut [SeedCheck]>, files: &[SeedFile]) {
    let current: HashMap<&str, &SeedFile> = files
        .iter()
        .map(|file| (&file.filename[..], file))
        .collect();
    let checks = checks.into_iter().flatten();
    let reports = checks.filter_map(|check| check.report.as_mut());
    for evidence in reports.flat_map(|report| &mut report.evidence) {
        let Some(modified_at) = &evidence.modified_at else {
            continue;
        };
        let file = current.get(evidence.file.as_deref().unwrap_or_default());
        let same = file.is_some_and(|file| {
            file.size == evidence.size.unwrap_or_default() && file.modified_at == *modified_at
        });
        if !same {
            evidence.changed_since_report = Some(true);
        }
    }
}

/// What a report may cite, and the files that it put on the seed.
pub struct ReportEvidence {
    pub citable: Vec<CheckEvidence>,
    pub attached: Vec<SeedCheckAttachment>,
}

#[methods]
impl Daemon {
    pub async fn move_check(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &SeedCheckMessage,
        actor: Option<Actor>,
    ) -> Result<SeedCheckResult> {
        let verb = CheckVerb::parse(&msg.verb)?;
        let id = msg.seed_id.trim();
        validate_id(id)?;
        let text = |field: &Option<String>| field.clone().unwrap_or_default();
        let mut asked = CheckMove {
            verb,
            check_id: text(&msg.check_id).trim().into(),
            text: text(&msg.text),
            shared: msg.shared.unwrap_or_default(),
            summary: text(&msg.summary),
            evidence: msg.evidence.clone().unwrap_or_default(),
            copied_hashes: Default::default(),
            commit: text(&msg.commit),
            actor,
        };
        let session = attn_protocol::SessionID::new(
            msg.source_session_id
                .as_ref()
                .map_or("", attn_protocol::SessionID::as_str)
                .trim(),
        );
        let ring = msg.ring.unwrap_or_default();
        let files = msg.evidence_files.as_deref().unwrap_or_default();
        let mut evidence = ReportEvidence {
            citable: Vec::new(),
            attached: Vec::new(),
        };
        if verb == CheckVerb::Report && !(asked.evidence.is_empty() && files.is_empty()) {
            evidence = self.attach_report_evidence(ctx, msg, &mut asked).await?;
        }
        let mut _numbering = None;
        if verb == CheckVerb::Add {
            _numbering = Some(self.garden.check_ids.lock().await);
        }
        let profile = msg.profile_id.as_deref().unwrap_or_default();
        let names_itself = !asked.check_id.is_empty();
        for _ in 0..ATTEMPTS {
            let read = self.read_garden(profile).await?;
            if verb == CheckVerb::Add && !names_itself {
                asked.check_id = read.plots().next_check_id(id);
            }
            let now = self.clock.wall();
            let (next, note) = apply_check_move(read.plots(), id, &asked, &evidence.citable, now)?;
            let written = {
                let _roles = self.lock_garden_roles().await;
                let recipients = match ring {
                    true => self.seed_parties(id, session.as_str()).await?,
                    false => Vec::new(),
                };
                let change = SeedChange {
                    entries: vec![LogEntry {
                        note,
                        attention_requested: ring,
                        cause: session.clone(),
                    }],
                    ..SeedChange::default()
                };
                let written = self
                    .write_seed_change(&next, read.stamp(id).rev, &change)
                    .await;
                written.map(|written| (written, recipients))
            };
            let (mut written, recipients) = match written {
                Err(err) if err.is_conflict() => continue,
                written => written?,
            };
            let read = read.with_seed(&next, written.stamp);
            let mut live_delegate = None;
            if verb == CheckVerb::Confirm {
                let tally = read.plots().check_tally(id);
                if tally.total > 0 && tally.confirmed == tally.total {
                    live_delegate = self.live_delegate_to_close(&next, session.as_str()).await;
                }
            }
            return Ok(SeedCheckResult {
                attached: Some(evidence.attached).filter(|attached| !attached.is_empty()),
                check_id: asked.check_id,
                live_delegate,
                note: written.entries.remove(0),
                ring_recipients: Some(recipients).filter(|names| !names.is_empty()),
                seed: self.seed_with_body(&read, &next, written.stamp).await,
            });
        }
        refuse(
            REFUSAL_CONFLICT,
            format!(
                "{id} was rewritten under all {ATTEMPTS} attempts to {} a check; read it again with `{{attn seed show {id}}}` and decide from what it says now",
                verb.as_str()
            ),
        )
    }

    /// The files of a seed and the documents linked to it, which a report may cite.
    pub async fn citable_seed_files(self: &Arc<Self>, seed: &str) -> Result<Vec<CheckEvidence>> {
        let files = self.seed_files(seed).await;
        let files = files.map_err(|err| Error::Other(format!("read seed files: {err}")))?;
        let files = files.into_iter().map(|file| CheckEvidence {
            file: file.filename,
            size: file.size,
            modified_at: file.modified_at,
            ..CheckEvidence::default()
        });
        let mut citable: Vec<CheckEvidence> = files.collect();
        let notes = self.read_every_note(seed).await?;
        let linked = current_linked_documents(&notes).into_iter();
        citable.extend(linked.map(|document| CheckEvidence {
            file: document.label().into(),
            ..CheckEvidence::default()
        }));
        Ok(citable)
    }

    /// Names the checks that somebody who tends a seed has to prove.
    pub async fn seed_check_ids(&self, profile: &str, seed: &str) -> Result<String> {
        if seed.is_empty() {
            return Ok(String::new());
        }
        let read = self.read_garden(profile).await;
        let read = read.map_err(|err| Error::Other(format!("read the checks of {seed}: {err}")))?;
        let checks = read.plots().effective_checks(seed).into_iter();
        let (shared, mut own): (Vec<_>, Vec<_>) = checks
            .filter(|held| !held.check.removed)
            .partition(|held| !held.from.is_empty());
        let ids = |checks: &mut Vec<attn_garden::garden::EffectiveCheck>| -> Vec<String> {
            checks.drain(..).map(|held| held.check.id).collect()
        };
        let mut named = ids(&mut own);
        let mut shared = shared;
        let shared = ids(&mut shared);
        if !shared.is_empty() {
            named.push(format!("the plot's shared {}", join_and(&shared)));
        }
        Ok(join_and(&named))
    }
}
