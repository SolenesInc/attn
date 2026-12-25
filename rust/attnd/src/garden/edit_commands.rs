//! The commands that read a seed's body to edit it, and those that change it.

use std::sync::Arc;

use attn_documents::attndoc::{
    BlockOp, Doc, EditError, Guard, apply_ops, export_markdown, plan_doc_diff, plan_patch,
    plan_str_replace, plan_whole_doc_diff,
};
use attn_foundation::command::{
    CODE_INVALID_BODY, CODE_INVALID_PATCH, CODE_NOT_EXPORTED, CODE_NOT_STAMPED, CODE_OLD_AND_BODY,
    CODE_OTHER_SEED, CODE_PASSAGE_NOT_FOUND, CODE_PASSAGE_NOT_UNIQUE,
    CODE_RICH_BLOCK_DELETE_REFUSED, CODE_STALE_STAMP, Caller, Refusal, SeedEditArgs,
    SeedExportArgs, SeedPatchArgs, SeedRollbackArgs, Then, refuse,
};
use attn_foundation::protocol::RefusedError;
use attn_foundation::setting::ATTN_DOCS_ENABLED;
use attn_garden::garden::{Seed, SeedBody, validate_body_edit, validate_body_edit_doc};
use attn_protocol::go_values::REFUSAL_CONFLICT;
use attn_protocol::{SeedEditResult, SeedExportResult};
use attn_rt::CancelCtx;

use super::body::BodyEdit;
use super::commands::Answer;
use super::error::{self, Error, Result, failure};
use super::patch_ops::decode_patch_ops;
use super::scope::Scope;
use super::seeds::Stamp;
use crate::daemon::Daemon;
use crate::documents::{seed_backing_doc, seed_backing_hash};

fn edit_recipe(id: &str) -> String {
    format!(
        "pass {{old}}/{{new}} for a targeted edit, or export first: {{attn seed export {id}}}, edit it, then {{attn seed edit {id} -m - < {id}.md}}"
    )
}

/// A body as `seed export` wrote it, with the seed and the version that it says it is of.
struct Stamped<'a> {
    seed: &'a str,
    sha256: &'a str,
    body: &'a str,
}

fn parse_stamped(text: &str) -> Option<Stamped<'_>> {
    let (line, body) = text.split_once('\n')?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    let inner = line.strip_prefix("<!-- attn-seed ")?.strip_suffix(" -->")?;
    let (seed, sha256) = inner.split_once(" body-sha256 ")?;
    let hashed = sha256.len() == 64
        && sha256
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    (!seed.is_empty() && !seed.contains([' ', '\t']) && hashed).then_some(Stamped {
        seed,
        sha256,
        body,
    })
}

fn edit_refused(seed: &str, err: EditError) -> Error {
    let refusal = match err {
        EditError::PassageNotFound => refuse(
            CODE_PASSAGE_NOT_FOUND,
            format!("passage not found in {seed}"),
        ),
        EditError::PassageNotUnique => refuse(
            CODE_PASSAGE_NOT_UNIQUE,
            format!("passage appears more than once in {seed}"),
        ),
        err @ EditError::RichBlockDeleteRefused(_) => {
            refuse(CODE_RICH_BLOCK_DELETE_REFUSED, err.to_string())
        }
        EditError::Op(err) => refuse(CODE_INVALID_PATCH, err.to_string()),
        err @ EditError::SectionNotFound(_) => return Error::Other(err.to_string()),
    };
    refusal.into()
}

fn invalid_body(err: RefusedError) -> Refusal {
    refuse(CODE_INVALID_BODY, err.mentioned())
}

fn replace_passage(body: &str, old: &str, new: &str) -> std::result::Result<String, EditError> {
    match body.matches(old).count() {
        0 => Err(EditError::PassageNotFound),
        1 => Ok(body.replacen(old, new, 1)),
        _ => Err(EditError::PassageNotUnique),
    }
}

/// What a body becomes.
enum Next {
    Markdown(String),
    Blocks { doc: Doc, committed: Vec<BlockOp> },
}

/// A seed whose body somebody edits, as it is now.
struct Editing {
    seed: Seed,
    stamp: Stamp,
    body: SeedBody,
    sha256: String,
}

/// What an edit answers when the body changed under it.
#[derive(Clone, Copy)]
enum Moved {
    StaleStamp,
    ExportAgain,
}

impl Editing {
    fn check_stamp(&self, wanted: &str) -> Result<()> {
        let wanted = wanted.trim();
        if wanted.is_empty() || wanted == self.sha256 {
            return Ok(());
        }
        let text = format!(
            "seed {} changed (expected stamp {wanted}, current {})",
            self.seed.id, self.sha256
        );
        Err(refuse(CODE_STALE_STAMP, text).into())
    }

    fn blocks(&self, ops: Vec<BlockOp>) -> Result<Next> {
        let applied = apply_ops(&seed_backing_doc(&self.body), &ops);
        let (doc, committed) =
            applied.map_err(|err| edit_refused(&self.seed.id, EditError::Op(err)))?;
        Ok(Next::Blocks { doc, committed })
    }

    fn replaced(&self, old: &str, new: &str) -> Result<String> {
        replace_passage(&self.body.text, old, new).map_err(|err| edit_refused(&self.seed.id, err))
    }

    fn replace(&self, old: &str, new: &str, guard: Guard, in_blocks: bool) -> Result<Next> {
        if !in_blocks {
            return Ok(Next::Markdown(self.replaced(old, new)?));
        }
        let base = seed_backing_doc(&self.body);
        match plan_str_replace(&base, old, new, guard) {
            Ok(ops) => self.blocks(ops),
            Err(EditError::PassageNotFound) if self.body.doc.is_none() => {
                let text = self.replaced(old, new)?;
                let doc = seed_backing_doc(&SeedBody { text, doc: None });
                let committed = plan_doc_diff(&base, &doc);
                Ok(Next::Blocks { doc, committed })
            }
            Err(err) => Err(edit_refused(&self.seed.id, err)),
        }
    }
}

impl Daemon {
    async fn start_edit(&self, id: &str) -> Result<Editing> {
        let (seed, stamp) = self.read_seed(id).await?;
        let body = self.read_seed_body_doc(&seed.id).await?;
        Ok(Editing {
            sha256: body.sha256(),
            seed,
            stamp,
            body,
        })
    }

    async fn edit_preview(
        self: &Arc<Self>,
        editing: &Editing,
        next: String,
        ops: Option<i64>,
    ) -> SeedEditResult {
        let latest = self.latest_body_version(&editing.seed.id).await;
        SeedEditResult {
            seed: self.seed_wire(&editing.seed, editing.stamp).await,
            body_version: latest.map_or(0, |latest| latest.version),
            previous_bytes: editing.body.text.len() as i64,
            new_bytes: next.len() as i64,
            dry_run: Some(true),
            preview: Some(next),
            stamp: Some(editing.sha256.clone()),
            ops_applied: ops,
        }
    }

    async fn finish_edit(
        self: &Arc<Self>,
        caller: &Caller,
        editing: Editing,
        next: Next,
        (dry_run, note): (bool, &str),
        (verb, moved): (&str, Moved),
    ) -> Result<SeedEditResult> {
        let (body, doc, committed) = match next {
            Next::Markdown(text) => {
                validate_body_edit(&text).map_err(invalid_body)?;
                (text, None, None)
            }
            Next::Blocks { doc, committed } => {
                validate_body_edit_doc(&doc).map_err(invalid_body)?;
                (export_markdown(&doc), Some(doc), Some(committed))
            }
        };
        let applied = committed.as_ref().map(|committed| committed.len() as i64);
        if dry_run {
            return Ok(self.edit_preview(&editing, body, applied).await);
        }
        let edit = BodyEdit {
            seed_id: editing.seed.id.clone(),
            body,
            doc,
            base_sha256: editing.sha256.clone(),
            source_session: caller.session[..].into(),
            note: note.into(),
        };
        let by = self.session_or_owner(&caller.session).await;
        let saved = self.apply_body_edit(&edit, by.as_ref()).await;
        let mut result = saved.map_err(|err| match (err, moved) {
            (Error::BodyMoved(text), Moved::StaleStamp) => refuse(CODE_STALE_STAMP, text).into(),
            (Error::BodyMoved(text), Moved::ExportAgain) => {
                let id = &edit.seed_id;
                let text = format!("{text}; run {{attn seed export {id}}} and reapply your change");
                failure(verb)(RefusedError::new(REFUSAL_CONFLICT, text).into())
            }
            (err, _) => failure(verb)(err),
        })?;
        result.ops_applied = applied;
        let doc = edit.doc.unwrap_or_else(|| {
            seed_backing_doc(&SeedBody {
                text: edit.body,
                doc: None,
            })
        });
        let ops =
            committed.unwrap_or_else(|| plan_doc_diff(&seed_backing_doc(&editing.body), &doc));
        let author = self.session_author(&caller.session).await;
        let made_on = seed_backing_hash(&editing.body);
        let (profile, seed) = (&editing.seed.profile_id, &editing.seed.id);
        let by = (author, note.trim().into());
        self.sync_open_seed_block_doc(profile, seed, &made_on, ops, doc, by)
            .await;
        Ok(result)
    }

    pub async fn seed_export_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedExportArgs,
    ) -> Answer {
        let shown = self.show_for(&ctx, &caller, &args.seed, None).await?;
        let body = self.read_seed_body_doc(&shown.seed.id).await;
        let text = body.map_err(failure("export"))?.stamp(&shown.seed.id);
        Then::answer(&SeedExportResult {
            seed_id: shown.seed.id,
            bytes: text.len() as i64,
            path: None,
            text: Some(text),
        })
    }

    pub async fn seed_edit_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedEditArgs,
    ) -> Answer {
        let replaces = !args.old.is_empty();
        if replaces && !args.body.is_empty() {
            return Err(refuse(CODE_OLD_AND_BODY, "pass {old}/{new} or {body}, not both").into());
        }
        if !replaces && args.body.is_empty() {
            return Err(refuse(CODE_NOT_EXPORTED, edit_recipe(&args.seed)).into());
        }
        let asked = Scope {
            seed: args.seed,
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let editing = self
            .start_edit(&scope.seed)
            .await
            .map_err(failure("edit"))?;
        let in_blocks = editing.body.doc.is_some()
            || self.is_on(&ATTN_DOCS_ENABLED)
            || self.has_open_seed_block_doc(&editing.seed.profile_id, &editing.seed.id);
        let guard = Guard {
            allow_delete: args.allow_delete,
        };
        let how = (args.dry_run, &args.note[..]);
        if replaces {
            editing.check_stamp(&args.stamp)?;
            let new = args.new.as_deref().unwrap_or_default();
            let next = editing.replace(&args.old, new, guard, in_blocks)?;
            let finishing =
                self.finish_edit(&caller, editing, next, how, ("edit", Moved::StaleStamp));
            return Then::answer(&finishing.await?);
        }
        let id = &scope.seed;
        let stamped =
            parse_stamped(&args.body).ok_or_else(|| refuse(CODE_NOT_STAMPED, edit_recipe(id)))?;
        if stamped.seed != id {
            let text = format!(
                "this export belongs to {}, not {id}; {}",
                stamped.seed,
                edit_recipe(id)
            );
            return Err(refuse(CODE_OTHER_SEED, text).into());
        }
        validate_body_edit(stamped.body).map_err(invalid_body)?;
        if stamped.sha256 != editing.sha256 {
            let text = format!(
                "{}'s body changed before it could be saved; run {{attn seed export {id}}} and reapply your change",
                editing.seed.id
            );
            let refused: Result<()> = error::refuse(REFUSAL_CONFLICT, text);
            refused.map_err(failure("edit"))?;
        }
        let next = match in_blocks {
            false => Next::Markdown(stamped.body.into()),
            true => {
                let ops =
                    plan_whole_doc_diff(&seed_backing_doc(&editing.body), stamped.body, guard);
                editing.blocks(ops.map_err(|err| edit_refused(&editing.seed.id, err))?)?
            }
        };
        let finishing = self.finish_edit(&caller, editing, next, how, ("edit", Moved::ExportAgain));
        Then::answer(&finishing.await?)
    }

    pub async fn seed_patch_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedPatchArgs,
    ) -> Answer {
        let patches = decode_patch_ops(&args.ops)?;
        let asked = Scope {
            seed: args.seed,
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let editing = self
            .start_edit(&scope.seed)
            .await
            .map_err(failure("patch"))?;
        editing.check_stamp(&args.stamp)?;
        let guard = Guard {
            allow_delete: args.allow_delete,
        };
        let ops = plan_patch(&seed_backing_doc(&editing.body), &patches, guard);
        let next = editing.blocks(ops.map_err(|err| edit_refused(&editing.seed.id, err))?)?;
        let how = (args.dry_run, &args.note[..]);
        let finishing = self.finish_edit(&caller, editing, next, how, ("patch", Moved::StaleStamp));
        Then::answer(&finishing.await?)
    }

    pub async fn seed_rollback_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedRollbackArgs,
    ) -> Answer {
        let asked = Scope {
            seed: args.seed,
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let by = self.session_or_owner(&caller.session).await;
        let rolled =
            self.rollback_seed_body(&scope.seed, args.version, &scope.session, by.as_ref());
        Then::answer(&rolled.await.map_err(failure("rollback"))?)
    }
}
