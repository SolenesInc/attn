use std::sync::Arc;

use attn_documents::attndoc;
use attn_documents::attndoc::json::Value;
use attn_documents::attndoc::{
    BlockOp, Doc, EditError, Guard, OpError, ParseOutcome, PatchOp, ProjectOpts,
};
use attn_foundation::command::{
    CODE_INVALID_PATCH, CODE_NOT_FOUND, CODE_PASSAGE_NOT_FOUND, CODE_PASSAGE_NOT_UNIQUE,
    CODE_RICH_BLOCK_DELETE_REFUSED, CODE_SECTION_NOT_FOUND, CODE_STALE_STAMP, Caller, DocEditArgs,
    DocPatchArgs, DocReadArgs, HandlerError,
};
use attn_protocol::{DocEditResult, DocPatchResult, DocReadResult};
use attn_rt::{CancelCtx, golang};

use crate::block_docs::{AgentOps, BlockError};
use crate::commands_doc::DocError;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::doc_backing::DocBacking;

#[derive(Default)]
pub struct Mutated {
    hash: String,
    stamp: String,
    rev: i64,
    applied_ops: i64,
    affected_blocks: Vec<String>,
    preview: String,
}

struct Change<'a> {
    stamp: &'a str,
    dry_run: bool,
    session: &'a str,
    note: &'a str,
}

fn edit_error(display: &str, err: EditError) -> DocError {
    match err {
        EditError::PassageNotFound => DocError::refused(
            CODE_PASSAGE_NOT_FOUND,
            format!("passage not found in {display}"),
        ),
        EditError::PassageNotUnique => DocError::refused(
            CODE_PASSAGE_NOT_UNIQUE,
            format!("passage appears more than once in {display}"),
        ),
        EditError::RichBlockDeleteRefused(_) => {
            DocError::refused(CODE_RICH_BLOCK_DELETE_REFUSED, err.to_string())
        }
        EditError::Op(err) => invalid_patch(err),
        EditError::SectionNotFound(_) => DocError::Failed(err.to_string()),
    }
}

fn invalid_patch(err: OpError) -> DocError {
    DocError::refused(CODE_INVALID_PATCH, err.to_string())
}

fn decode_patches(raw: &str) -> Result<Vec<PatchOp>, DocError> {
    let invalid =
        |err: String| DocError::refused(CODE_INVALID_PATCH, format!("invalid --ops JSON: {err}"));
    let parsed = Value::parse(raw).map_err(|err| {
        invalid(match err.as_str() {
            "unexpected end of JSON input" => "unexpected EOF".to_owned(),
            after if after.ends_with("after top-level value") => {
                "unexpected data after the ops array".to_owned()
            }
            _ => err,
        })
    });
    match parsed? {
        Value::Null => Ok(Vec::new()),
        Value::Array(patches) => {
            let decode = |patch| PatchOp::decode(patch).map_err(|err| invalid(err.to_string()));
            patches.iter().map(decode).collect()
        }
        _ => Err(invalid("the ops are not an array".to_owned())),
    }
}

fn affected_blocks(ops: &[BlockOp]) -> Vec<String> {
    let mut affected: Vec<String> = Vec::new();
    let mut add = |id: &String| {
        if !id.is_empty() && !affected.contains(id) {
            affected.push(id.clone());
        }
    };
    for op in ops {
        match op {
            BlockOp::Insert { block, .. } => add(&block.id),
            BlockOp::Replace {
                block_id, block, ..
            } => {
                add(block_id);
                add(&block.id);
            }
            BlockOp::Split {
                block_id, new_id, ..
            } => {
                add(block_id);
                add(new_id);
            }
            BlockOp::Join(join) => {
                add(&join.target_id);
                add(&join.source_id);
            }
            BlockOp::Delete { block_id, .. }
            | BlockOp::Move { block_id, .. }
            | BlockOp::SetAttr { block_id, .. }
            | BlockOp::Splice { block_id, .. }
            | BlockOp::Format { block_id, .. } => add(block_id),
        }
    }
    affected
}

fn filled(ids: Vec<String>) -> Option<Vec<String>> {
    (!ids.is_empty()).then_some(ids)
}

#[methods]
impl Daemon {
    async fn resolve_attn_doc_caller(
        self: &Arc<Self>,
        caller: &Caller,
        path: &str,
    ) -> Result<(DocBacking, String), DocError> {
        let session_id = caller.session.trim();
        let resolved = self.resolve_garden_profile(session_id, &caller.profile, "");
        let profile_id = resolved.await.map_err(HandlerError::from)?.id;
        let mut host = String::new();
        if !session_id.is_empty() {
            let session = self
                .store
                .for_profile(&profile_id)
                .session(session_id)
                .await;
            let session_host = session.and_then(|session| session.host);
            host = self.outpost(&session_host.unwrap_or_default());
        }
        let directory = self.caller_directory(caller).await;
        let backing = self.resolve_doc_backing(&profile_id, &host, path, &directory);
        Ok((backing.await?, profile_id))
    }

    pub async fn doc_read(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        args: DocReadArgs,
    ) -> Result<DocReadResult, DocError> {
        let (backing, profile_id) = self.resolve_attn_doc_caller(caller, &args.path).await?;
        let Some(raw) = backing.read_bytes(self, ctx).await? else {
            return Err(does_not_exist(&backing));
        };
        let content = golang::tolerant_text(&raw).into_owned();
        let as_written = |format: &str, content: String| DocReadResult {
            path: backing.display(),
            format: format.to_owned(),
            stamp: attndoc::stamp_bytes(&raw),
            content,
            ..DocReadResult::default()
        };
        if !attndoc::is_attndoc_path(&backing.path()) {
            return Ok(as_written("markdown", content));
        }
        let ParseOutcome::Parsed { doc, .. } = attndoc::parse_tolerant(&content) else {
            return Ok(as_written("raw_attndoc", content));
        };
        let opts = ProjectOpts {
            blocks: args.blocks,
            section: args.section,
        };
        let shown = attndoc::project_markdown(&doc, &opts).map_err(|err| match err {
            EditError::SectionNotFound(_) => {
                DocError::refused(CODE_SECTION_NOT_FOUND, err.to_string())
            }
            err => DocError::Failed(err.to_string()),
        })?;
        let stamp = attndoc::stamp(&doc)?;
        let store = self.store.for_profile(&profile_id);
        let sidecar = store.attndoc_sidecar(&backing.key()).await;
        Ok(DocReadResult {
            path: backing.display(),
            format: "attndoc".to_owned(),
            content: shown.markdown,
            stamp,
            block_ids: filled(shown.block_ids),
            rev: sidecar.ok().flatten().map(|row| row.rev),
        })
    }

    async fn mutate_attn_doc(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile_id: &str,
        backing: &DocBacking,
        change: Change<'_>,
        plan: impl FnOnce(&Doc) -> Result<Vec<BlockOp>, EditError> + Send,
    ) -> Result<Mutated, DocError> {
        let display = backing.display();
        let doc = self.hold_block_doc(profile_id, backing);
        let mut state = doc.state.lock().await;
        let loaded = self.reload_block_doc(ctx, &doc, &mut state).await;
        loaded.map_err(|err| match err {
            BlockError::Missing(_) => does_not_exist(backing),
            BlockError::Failed(err) => DocError::Failed(err),
        })?;
        if state.is_malformed() {
            return Err(DocError::refused(
                CODE_INVALID_PATCH,
                format!("cannot edit malformed .attndoc {display}"),
            ));
        }
        let expected = change.stamp.trim();
        if !expected.is_empty() && expected != state.stamp {
            return Err(DocError::refused(
                CODE_STALE_STAMP,
                format!(
                    "{display} changed (stamp {}, expected {expected})",
                    state.stamp
                ),
            ));
        }
        let ops = plan(&state.doc).map_err(|err| edit_error(&display, err))?;
        let (next, ops) = attndoc::apply_ops(&state.doc, &ops).map_err(invalid_patch)?;
        let canonical = attndoc::marshal_canonical(&next)?;
        let mut mutated = Mutated {
            stamp: attndoc::stamp_bytes(canonical.as_bytes()),
            applied_ops: ops.len() as i64,
            affected_blocks: affected_blocks(&ops),
            ..Mutated::default()
        };
        if change.dry_run {
            mutated.preview = attndoc::export_markdown(&next);
            return Ok(mutated);
        }
        let ops = AgentOps {
            ops,
            next,
            canonical,
            author: self.session_author(change.session).await,
            note: change.note.trim().to_owned(),
        };
        let committed = self.commit_agent_ops(ctx, &doc, &mut state, ops).await?;
        mutated.hash = committed.ok_or_else(|| {
            DocError::refused(
                CODE_STALE_STAMP,
                format!("{display} changed on disk; re-read and retry"),
            )
        })?;
        mutated.rev = state.rev;
        Ok(mutated)
    }

    pub async fn attn_doc_edit(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        args: DocEditArgs,
        new: String,
    ) -> Result<DocEditResult, DocError> {
        let (backing, profile_id) = self.resolve_attn_doc_caller(caller, &args.path).await?;
        let change = Change {
            stamp: &args.stamp,
            dry_run: args.dry_run,
            session: &caller.session,
            note: &args.note,
        };
        let guard = Guard {
            allow_delete: args.allow_delete,
        };
        let plan = |doc: &Doc| attndoc::plan_str_replace(doc, &args.old, &new, guard);
        let mutated = self.mutate_attn_doc(ctx, &profile_id, &backing, change, plan);
        let mutated = mutated.await?;
        let result = DocEditResult {
            path: backing.display(),
            stamp: Some(mutated.stamp),
            affected_blocks: filled(mutated.affected_blocks),
            ..DocEditResult::default()
        };
        if args.dry_run {
            return Ok(DocEditResult {
                outcome: "dry_run".to_owned(),
                dry_run: Some(true),
                preview: Some(mutated.preview),
                ..result
            });
        }
        self.record_doc_edited(&profile_id, &caller.session, &backing)
            .await;
        Ok(DocEditResult {
            outcome: "applied".to_owned(),
            hash: Some(mutated.hash),
            ..result
        })
    }

    pub async fn doc_patch(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        args: DocPatchArgs,
    ) -> Result<DocPatchResult, DocError> {
        let (backing, profile_id) = self.resolve_attn_doc_caller(caller, &args.path).await?;
        if !attndoc::is_attndoc_path(&backing.path()) {
            return Err(DocError::usage(format!(
                "doc patch requires an .attndoc file, got {}",
                backing.display()
            )));
        }
        let patches = decode_patches(&args.ops)?;
        let change = Change {
            stamp: &args.stamp,
            dry_run: args.dry_run,
            session: &caller.session,
            note: "Doc patch",
        };
        let guard = Guard {
            allow_delete: args.allow_delete,
        };
        let plan = |doc: &Doc| attndoc::plan_patch(doc, &patches, guard);
        let mutated = self.mutate_attn_doc(ctx, &profile_id, &backing, change, plan);
        let mutated = mutated.await?;
        let result = DocPatchResult {
            path: backing.display(),
            stamp: mutated.stamp,
            applied_ops: mutated.applied_ops,
            affected_blocks: filled(mutated.affected_blocks),
            ..DocPatchResult::default()
        };
        if args.dry_run {
            return Ok(DocPatchResult {
                dry_run: Some(true),
                preview: Some(mutated.preview),
                ..result
            });
        }
        self.record_doc_edited(&profile_id, &caller.session, &backing)
            .await;
        Ok(DocPatchResult {
            rev: Some(mutated.rev),
            ..result
        })
    }
}

fn does_not_exist(backing: &DocBacking) -> DocError {
    DocError::refused(
        CODE_NOT_FOUND,
        format!("{} does not exist", backing.display()),
    )
}
