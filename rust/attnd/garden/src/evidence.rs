//! The files that a report on a check puts on its seed as evidence.

use std::collections::BTreeMap;
use std::sync::Arc;

use attn_foundation::command::{CODE_EVIDENCE_NAME_TAKEN, refuse as refuse_command};
use attn_garden::garden::{CheckEvidence, CheckMove, apply_check_move};
use attn_protocol::{SeedCheckAttachment, SeedCheckMessage, SeedFileTransferMessage};
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files};

use crate::check_moves::{ReportEvidence, join_and};
use crate::error::reworded;
use crate::prelude::*;
use crate::seed_files::MachineTransfer;
use attnd_base::garden::error::{Error, Result};
use attnd_base::garden::file_transfers::{HashError, hash_regular_file};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// A file to copy onto the seed. `held` is the hash of the file that the seed has under its name, the empty string for
/// none, and None when the copy may replace it.
struct EvidenceCopy<'a> {
    path: &'a str,
    held: Option<String>,
}

fn not_copied(path: &str, seed: &str) -> impl Fn(Error) -> Error {
    let copy = format!("copy {path} onto {seed}");
    reworded(move |err| {
        format!(
            "{copy}: {err}; nothing was reported, and the same command run again copies what is left and records the report"
        )
    })
}

fn name_taken(seed: &str, check: &str, files: &[String]) -> Error {
    let names = files.iter().map(|path| filepath::base(path).to_string());
    let names: Vec<String> = names.collect();
    let text = format!(
        "{seed} already holds {} with other contents; nothing was reported. A report on {check} replaces a file only when an earlier report on {check} copied it onto the seed and the seed's file is still that copy. If your evidence is the file on the seed, cite that file by its path: {}. Give new evidence another name",
        join_and(&names),
        files.join(", ")
    );
    refuse_command(CODE_EVIDENCE_NAME_TAKEN, text).into()
}

#[methods]
impl Daemon {
    /// Copies onto the seed the files that a report names, and has the report cite them.
    pub async fn attach_report_evidence(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &SeedCheckMessage,
        asked: &mut CheckMove,
    ) -> Result<ReportEvidence> {
        let id = msg.seed_id.trim();
        let mut evidence = ReportEvidence {
            citable: self.citable_seed_files(id).await?,
            attached: Vec::new(),
        };
        let paths = msg.evidence_files.as_deref().unwrap_or_default();
        if paths.is_empty() {
            return Ok(evidence);
        }
        let dir = self.seed_files_dir_of_caller(ctx, id).await?;
        let name_of = |path: &str| filepath::base(path).to_string();
        let copies = paths
            .iter()
            .filter(|path| filepath::dir(&filepath::clean(path)) != dir);
        let copies: Vec<&String> = copies.collect();
        let cited = paths.iter().map(|path| name_of(path));
        let cited = cited.chain(std::mem::take(&mut asked.evidence));
        asked.evidence = cited.collect();
        if copies.is_empty() {
            return Ok(evidence);
        }
        let mut landed = evidence.citable.clone();
        landed.extend(copies.iter().map(|path| CheckEvidence {
            file: name_of(path),
            ..CheckEvidence::default()
        }));
        let profile = msg.profile_id.as_deref().unwrap_or_default();
        let read = self.read_garden(profile).await?;
        apply_check_move(read.plots(), id, asked, &landed, self.clock.wall())?;
        let home = self.seed_folder(id).await?;
        let copied_before = read.plots().copied_evidence(id, &asked.check_id);
        let (mut landing, mut taken) = (Vec::new(), Vec::new());
        for path in copies {
            let name = name_of(path);
            let at_home = filepath::join(&[&home, &name]);
            let held = files::outside(move |fs| hash_regular_file(fs, &at_home)).await;
            let held = match held {
                Ok(hash) if copied_before.get(&name) == Some(&hash) => None,
                Ok(hash) => {
                    let (carried, _) = self.carry_evidence(ctx, msg, path, Some(hash)).await?;
                    if carried.would_replace {
                        taken.push(filepath::join(&[&dir, &name]));
                    }
                    continue;
                }
                Err(HashError { missing: true, .. }) => Some(String::new()),
                Err(err) => return Err(not_copied(path, id)(Error::Other(err.text))),
            };
            landing.push(EvidenceCopy { path, held });
        }
        if !taken.is_empty() {
            return Err(name_taken(id, &asked.check_id, &taken));
        }
        let mut hashes = BTreeMap::new();
        for EvidenceCopy { path, held } in landing {
            let replaces_own = held.is_none();
            let (carried, transfer) = self.carry_evidence(ctx, msg, path, held).await?;
            if carried.would_replace {
                let taken = filepath::join(&[&dir, &name_of(path)]);
                return Err(name_taken(id, &asked.check_id, &[taken]));
            }
            let receipt = carried.receipt.clone().unwrap_or_default();
            let copied = self
                .observe_seed_file_transfer(&transfer, carried, asked.actor.as_ref())
                .await;
            let copied = copied.map_err(not_copied(path, id))?;
            let replaced = copied.replaced.unwrap_or_default();
            if !copied.recovered && (replaces_own || !replaced) {
                hashes.insert(receipt.filename.clone(), receipt.hash);
            }
            evidence.attached.push(SeedCheckAttachment {
                filename: receipt.filename,
                replaced,
            });
        }
        asked.copied_hashes = hashes;
        evidence.citable = self.citable_seed_files(id).await?;
        Ok(evidence)
    }

    async fn carry_evidence(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &SeedCheckMessage,
        path: &str,
        held: Option<String>,
    ) -> Result<(MachineTransfer, SeedFileTransferMessage)> {
        let id = msg.seed_id.trim();
        let transfer = SeedFileTransferMessage {
            profile_id: msg.profile_id.clone(),
            seed_id: id.into(),
            operation: "copy".into(),
            source_path: Some(path.into()),
            source_session_id: msg.source_session_id.clone(),
            ..SeedFileTransferMessage::default()
        };
        let carried = self.carry_seed_file(ctx, &transfer, held).await;
        Ok((carried.map_err(not_copied(path, id))?, transfer))
    }
}
