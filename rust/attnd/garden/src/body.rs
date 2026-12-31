use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_documents::attndoc::json::Value;
use attn_documents::attndoc::{
    Block, BlockOp, Doc, ParseOutcome, apply_ops, marshal_canonical, parse_strict, parse_tolerant,
    plan_doc_diff,
};
use attn_documents::livedoc::{Author, AuthorKind};
use attn_documents::notebook;
use attn_foundation::who::Actor;
use attn_garden::garden::events::{BODY_EDITED, CausePayload};
use attn_garden::garden::{
    BodyVersion, COLLECTION_BODY_VERSIONS, COLLECTION_SEED_BODIES, COLLECTION_SEEDS, NAMESPACE,
    Seed, SeedBody, body_sha256, decode_seed_body, decode_seed_body_doc, decode_seed_body_raw,
    encode_seed_body, encode_seed_body_canonical, encode_seed_body_doc, join_seed_text,
    same_seed_body, validate_body, validate_body_edit, validate_body_edit_doc,
};
use attn_protocol::go_values::{
    REFUSAL_CONFLICT, REFUSAL_INVALID_INPUT, REFUSAL_NOT_FOUND, REFUSAL_WRONG_STATE,
};
use attn_protocol::{SeedEditResult, SeedRollbackResult, SessionID};
use attn_rt::docstore::{DocError, EXPECT_ABSENT, Filter, Query, Sort, TextMatch, Write};
use attn_rt::pausepoint;
use attn_store::InlineSeedBody;

use crate::prelude::*;
use attnd_base::documents::doc_backing::{seed_backing_doc, seed_backing_hash};
use attnd_base::garden::error::{Error, Result, refuse};
use attnd_base::garden::log::{SeedChange, SeedEvent, actor_text, put};
use attnd_base::garden::read::GardenRead;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::garden::body::InlineEdits;
use attnd_state::garden::seeds::Stamp;

const EDIT_ATTEMPTS: usize = 3;

// Go's window for coalescing inline edits into one version (s-vyq4pd D3).
const INLINE_IDLE_WINDOW: Duration = Duration::from_secs(60);

/// Whether an open document of this hash holds the body. A body whose last block was deleted opens with an empty paragraph,
/// and the document it was deleted in has none.
fn is_backed_by(body: &SeedBody, hash: &str) -> bool {
    let saved = body.doc.as_ref();
    seed_backing_hash(body) == hash
        || saved.is_some_and(|saved| notebook::hash(saved.json.as_bytes()) == hash)
}

#[methods]
impl InlineEdits {
    /// The version that an edit made now still belongs to.
    fn version(&self, seed: &str, now: SystemTime) -> Option<i64> {
        let (version, last) = *self.0.lock().get(seed)?;
        let idle = now.duration_since(last).unwrap_or_default();
        (idle <= INLINE_IDLE_WINDOW).then_some(version)
    }

    fn record(&self, seed: &str, version: i64, at: SystemTime) {
        self.0.lock().insert(seed.into(), (version, at));
    }
}

/// A body that replaces the one whose hash is `base_sha256`.
#[derive(Debug, Clone, Default)]
pub struct BodyEdit {
    pub seed_id: String,
    pub body: String,
    pub doc: Option<Doc>,
    pub base_sha256: String,
    pub source_session: SessionID,
    pub note: String,
}

/// A stored body with the row that it was read from.
pub struct StoredBody {
    body: SeedBody,
    rev: i64,
}

/// One step of a body's history, ready to be written.
struct BodyWrite<'a> {
    seed: &'a Seed,
    stamp: Stamp,
    current: &'a StoredBody,
    latest: BodyVersion,
    encoded: &'a str,
    next: &'a SeedBody,
    author: Option<&'a Actor>,
    cause: SessionID,
    /// What the log says after the sizes.
    said: &'a str,
}

fn version_of(seed: &str, version: i64, body: &SeedBody) -> BodyVersion {
    BodyVersion {
        seed: seed.into(),
        version,
        body: body.text.clone(),
        doc: body.doc.as_ref().map(|doc| doc.json.clone()),
    }
}

fn put_version(version: &BodyVersion, expected: i64) -> Result<Write> {
    let (id, body) = (version.id(), version.encode()?);
    Ok(put(COLLECTION_BODY_VERSIONS, &id, body, Some(expected)))
}

fn changed_under<T>(id: &str) -> Result<T> {
    Err(Error::BodyMoved(format!(
        "{id}'s body changed before it could be saved"
    )))
}

fn doc_json(body: &SeedBody) -> Result<String> {
    match &body.doc {
        Some(doc) => Ok(doc.json.clone()),
        None => marshal_canonical(&body.resolve_doc()).map_err(Error::Other),
    }
}

fn find_block<'a>(blocks: &'a [Block], id: &str) -> Option<&'a Block> {
    blocks.iter().find_map(|block| match block.id == id {
        true => Some(block),
        false => find_block(&block.kids, id),
    })
}

fn changed_every_time<T>(id: &str) -> Result<T> {
    Err(Error::BodyMoved(format!(
        "{id} changed during all {EDIT_ATTEMPTS} attempts to edit it"
    )))
}

#[methods]
impl Daemon {
    pub async fn seed_wire(self: &Arc<Self>, seed: &Seed, stamp: Stamp) -> attn_protocol::Seed {
        let read = self.read_garden_around(seed).await;
        self.seed_with_body(&read, seed, stamp).await
    }

    pub async fn seed_with_body(
        self: &Arc<Self>,
        read: &GardenRead,
        seed: &Seed,
        stamp: Stamp,
    ) -> attn_protocol::Seed {
        let mut wire = [self.seed_without_body(read, seed, stamp).await];
        self.add_bodies(&mut wire).await;
        let [wire] = wire;
        wire
    }

    pub async fn seeds_with_bodies(
        self: &Arc<Self>,
        read: &GardenRead,
        seeds: &[std::sync::Arc<Seed>],
    ) -> Vec<attn_protocol::Seed> {
        let mut wire = self.seeds_without_bodies(read, seeds).await;
        self.add_bodies(&mut wire).await;
        wire
    }

    /// Fills in the bodies. A seed whose body cannot be read keeps an empty one.
    pub async fn add_bodies(&self, seeds: &mut [attn_protocol::Seed]) {
        let of = match self.garden_collection(COLLECTION_SEED_BODIES).await {
            Ok(of) => of,
            Err(err) => return self.logf(&format!("garden: reading seed bodies: {err}")),
        };
        let ids: Vec<String> = seeds.iter().map(|seed| seed.id.clone()).collect();
        let count = ids.len();
        let docs = match self.documents.by_id(&of, ids).await {
            Ok(docs) => docs,
            Err(err) => {
                return self.logf(&format!("garden: reading {count} seed bodies: {err}"));
            }
        };
        for seed in seeds {
            let Some(doc) = docs.get(&seed.id) else {
                continue;
            };
            match decode_seed_body_raw(doc.body.as_bytes()) {
                Ok((body, raw)) => (seed.body, seed.body_doc_json) = (body, raw),
                Err(err) => self.logf(&format!(
                    "garden: seed {} has an unreadable body document: {err}",
                    seed.id
                )),
            }
        }
    }

    pub async fn read_seed_body(&self, id: &str) -> Result<String> {
        let of = self.garden_collection(COLLECTION_SEED_BODIES).await?;
        match self.documents.get(&of, id).await? {
            Some(doc) => Ok(decode_seed_body(doc.body.as_bytes())?),
            None => Ok(String::new()),
        }
    }

    pub async fn read_seed_body_doc(&self, id: &str) -> Result<SeedBody> {
        Ok(self.stored_body(id).await?.body)
    }

    async fn stored_body(&self, id: &str) -> Result<StoredBody> {
        let of = self.garden_collection(COLLECTION_SEED_BODIES).await?;
        Ok(match self.documents.get(&of, id).await? {
            Some(doc) => StoredBody {
                body: decode_seed_body_doc(doc.body.as_bytes())?,
                rev: doc.rev,
            },
            None => StoredBody {
                body: SeedBody::default(),
                rev: EXPECT_ABSENT,
            },
        })
    }

    pub async fn match_seed_text(&self, words: &[String]) -> Result<Vec<TextMatch>> {
        let matching = |collection| {
            let words = words.to_vec();
            self.documents
                .match_text(NAMESPACE, collection, words, None)
        };
        let titles = matching(COLLECTION_SEEDS).await?;
        let bodies = matching(COLLECTION_SEED_BODIES).await?;
        Ok(join_seed_text(titles, bodies, words.len()))
    }

    /// The newest saved version, which is version 0 when a body was never edited.
    pub async fn latest_body_version(&self, id: &str) -> Result<BodyVersion> {
        let query = Query {
            namespace: NAMESPACE.into(),
            collection: COLLECTION_BODY_VERSIONS.into(),
            filters: vec![Filter {
                field: "seed".into(),
                op: "eq".into(),
                value: id.into(),
            }],
            sort: Some(Sort {
                field: "version".into(),
                desc: true,
            }),
            limit: 1,
            after: String::new(),
        };
        let read = self.documents.query(query).await?;
        match read.documents.first() {
            Some(doc) => Ok(BodyVersion::decode(doc.body.as_bytes())?),
            None => Ok(BodyVersion::default()),
        }
    }

    pub async fn rollback_seed_body(
        self: &Arc<Self>,
        id: &str,
        asked: Option<i64>,
        source_session: &str,
        by: Option<&Actor>,
    ) -> Result<SeedRollbackResult> {
        let (seed, _) = self.read_seed(id).await?;
        let latest = self.latest_body_version(&seed.id).await?;
        if latest.version == 0 {
            let text = format!("{} has no body edits to roll back", seed.id);
            return refuse(REFUSAL_WRONG_STATE, text);
        }
        let current = self.read_seed_body_doc(&seed.id).await?;
        let previous = match same_seed_body(&current, &latest) {
            true => latest.version - 1,
            false => latest.version,
        };
        let version = asked.unwrap_or(previous);
        let of = self.garden_collection(COLLECTION_BODY_VERSIONS).await?;
        let wanted = BodyVersion {
            seed: seed.id.clone(),
            version,
            ..BodyVersion::default()
        };
        let Some(doc) = self.documents.get(&of, &wanted.id()).await? else {
            return refuse(
                REFUSAL_NOT_FOUND,
                format!(
                    "{} has no body v{version}; available versions: v1 through v{}",
                    seed.id, latest.version
                ),
            );
        };
        let target = BodyVersion::decode(doc.body.as_bytes())?;
        pausepoint::at(pausepoints::SEED_ROLLBACK_READ).await;
        let restored = match target.doc.as_deref().map(parse_tolerant) {
            Some(ParseOutcome::Parsed { doc, .. }) => Some(doc),
            _ => None,
        };
        let note = format!("rollback to v{version}");
        let edit = BodyEdit {
            seed_id: seed.id.clone(),
            body: target.body.clone(),
            doc: restored.clone(),
            base_sha256: current.sha256(),
            source_session: SessionID::new(source_session),
            note: note.clone(),
        };
        let edited = match self.apply_body_edit(&edit, by).await {
            Err(err @ Error::BodyMoved(_)) => {
                let again = asked.map(|asked| format!(" {asked}")).unwrap_or_default();
                return refuse(
                    REFUSAL_CONFLICT,
                    format!("{err}; run {{attn seed rollback {}{again}}} again", seed.id),
                );
            }
            edited => edited?,
        };
        let restored = restored.unwrap_or_else(|| {
            seed_backing_doc(&SeedBody {
                text: target.body,
                doc: None,
            })
        });
        let ops = plan_doc_diff(&seed_backing_doc(&current), &restored);
        let made_on = seed_backing_hash(&current);
        let by = Author {
            kind: AuthorKind::User,
            ..Author::default()
        };
        self.sync_open_seed_block_doc(
            &seed.profile_id,
            &seed.id,
            &made_on,
            ops,
            restored,
            (by, note),
        )
        .await;
        Ok(SeedRollbackResult {
            body_version: edited.body_version,
            dry_run: None,
            new_bytes: edited.new_bytes,
            ops_applied: None,
            preview: None,
            previous_bytes: edited.previous_bytes,
            restored_version: version,
            seed: edited.seed,
            stamp: edited.stamp,
        })
    }

    pub async fn apply_body_edit(
        self: &Arc<Self>,
        edit: &BodyEdit,
        by: Option<&Actor>,
    ) -> Result<SeedEditResult> {
        match &edit.doc {
            Some(doc) => validate_body_edit_doc(doc)?,
            None => validate_body_edit(&edit.body)?,
        }
        let _protection = self.protect_seed_worktrees().await;
        self.commit_body_edit(edit, by).await
    }

    async fn commit_body_edit(
        self: &Arc<Self>,
        edit: &BodyEdit,
        by: Option<&Actor>,
    ) -> Result<SeedEditResult> {
        let (encoded, next) = match &edit.doc {
            Some(doc) => encode_seed_body_doc(doc)?,
            None => {
                let body = SeedBody {
                    text: edit.body.clone(),
                    doc: None,
                };
                (encode_seed_body(&edit.body)?, body)
            }
        };
        let note: Vec<&str> = edit.note.split_whitespace().collect();
        for _ in 0..EDIT_ATTEMPTS {
            let (seed, stamp) = self.read_seed(&edit.seed_id).await?;
            let current = self.stored_body(&seed.id).await?;
            if edit.base_sha256 != current.body.sha256() {
                return changed_under(&seed.id);
            }
            let write = BodyWrite {
                latest: self.latest_body_version(&seed.id).await?,
                seed: &seed,
                stamp,
                current: &current,
                encoded: &encoded,
                next: &next,
                author: by,
                cause: SessionID::new(edit.source_session.as_str().trim()),
                said: &note.join(" "),
            };
            let Some((version, stamp)) = self.write_body(write, self.clock.wall()).await? else {
                continue;
            };
            self.garden.inline_edits.close(&seed.id);
            self.announce_garden_commit().await;
            return Ok(SeedEditResult {
                body_version: version,
                dry_run: None,
                new_bytes: next.text.len() as i64,
                ops_applied: None,
                preview: None,
                previous_bytes: current.body.text.len() as i64,
                seed: self.seed_wire(&seed, stamp).await,
                stamp: Some(next.sha256()),
            });
        }
        changed_every_time(&edit.seed_id)
    }

    /// Writes a body with its version and its log entry. None when something it was read from changed.
    async fn write_body(
        &self,
        write: BodyWrite<'_>,
        now: SystemTime,
    ) -> Result<Option<(i64, Stamp)>> {
        let (id, before) = (&write.seed.id, &write.current.body);
        let mut latest = write.latest;
        let unsaved = !before.text.is_empty() || before.doc.is_some();
        let mut versions = Vec::with_capacity(2);
        if latest.version == 0 || (unsaved && !same_seed_body(before, &latest)) {
            latest = version_of(id, latest.version + 1, before);
            versions.push(put_version(&latest, EXPECT_ABSENT)?);
        }
        let version = version_of(id, latest.version + 1, write.next);
        versions.push(put_version(&version, EXPECT_ABSENT)?);
        let mut detail = format!(
            "body v{}: {} → {} bytes",
            version.version,
            before.text.len(),
            write.next.text.len()
        );
        if !write.said.is_empty() {
            detail = format!("{detail} — {}", write.said);
        }
        let payload = CausePayload {
            caused_by_session_id: write.cause.clone(),
            caused_by: actor_text(write.author),
        };
        let change = SeedChange {
            author: write.author.cloned(),
            cause: write.cause,
            events: vec![SeedEvent {
                occurrence: BODY_EDITED.occur(id, &payload)?,
                detail,
            }],
            ..SeedChange::default()
        };
        let log = change.log()?;
        let seed = write.seed.encode()?;
        let mut writes = vec![put(COLLECTION_SEEDS, id, seed, Some(write.stamp.rev))];
        writes.extend(log.writes);
        let (body, rev) = (write.encoded.to_string(), write.current.rev);
        writes.push(put(COLLECTION_SEED_BODIES, id, body, Some(rev)));
        writes.extend(versions);
        let commit = self
            .documents
            .commit_all_with(writes, log.events, now, |_| Ok(false));
        let written = match commit.await {
            Err(DocError::Conflict(_)) => return Ok(None),
            written => written?.0,
        };
        let stamp = Stamp {
            rev: written[0].rev,
            updated_at: now,
            ..write.stamp
        };
        Ok(Some((version.version, stamp)))
    }

    /// Saves what somebody typed in the seed's open document. Edits close together share one version.
    pub async fn commit_inline_body_edit(
        &self,
        id: &str,
        doc: Doc,
        canonical: String,
        expected_backing: &str,
        by: Option<&Actor>,
    ) -> Result<()> {
        let (encoded, next) = encode_seed_body_canonical(doc, canonical)?;
        validate_body(&next.text)?;
        for _ in 0..EDIT_ATTEMPTS {
            let (seed, stamp) = self.read_seed(id).await?;
            let current = self.stored_body(&seed.id).await?;
            if !expected_backing.is_empty() && !is_backed_by(&current.body, expected_backing) {
                return changed_under(&seed.id);
            }
            let latest = self.latest_body_version(&seed.id).await?;
            let now = self.clock.wall();
            let edits = &self.garden.inline_edits;
            let open = edits.version(&seed.id, now);
            if open.is_some_and(|open| open == latest.version && open > 0) {
                let version = version_of(&seed.id, latest.version, &next);
                let of = self.garden_collection(COLLECTION_BODY_VERSIONS).await?;
                if let Some(saved) = self.documents.get(&of, &version.id()).await? {
                    let body = Some(current.rev);
                    let writes = vec![
                        put(COLLECTION_SEED_BODIES, &seed.id, encoded.clone(), body),
                        put_version(&version, saved.rev)?,
                    ];
                    match self.documents.commit_all(writes, now).await {
                        Err(DocError::Conflict(_)) => continue,
                        written => written?,
                    };
                    edits.record(&seed.id, latest.version, now);
                    self.announce_committed().await;
                    return Ok(());
                }
            }
            let write = BodyWrite {
                seed: &seed,
                stamp,
                current: &current,
                latest,
                encoded: &encoded,
                next: &next,
                author: by,
                cause: SessionID::default(),
                said: "inline edit",
            };
            if let Some((version, _)) = self.write_body(write, now).await? {
                edits.record(&seed.id, version, now);
                self.announce_garden_commit().await;
                return Ok(());
            }
        }
        changed_every_time(id)
    }

    /// Checks or clears a checklist item of a seed's body, and answers with the stamp of the body after it.
    pub async fn toggle_seed_checklist_block(
        self: &Arc<Self>,
        seed: &Seed,
        block_id: &str,
        expected_stamp: &str,
        checked: bool,
        by: Option<&Actor>,
    ) -> Result<String> {
        if block_id.is_empty() {
            return refuse(
                REFUSAL_INVALID_INPUT,
                "block_id is required to toggle a checklist item",
            );
        }
        if expected_stamp.is_empty() {
            return refuse(
                REFUSAL_INVALID_INPUT,
                "body_doc_sha256 is required to toggle a checklist item",
            );
        }
        let id = &seed.id;
        let current = self.read_seed_body_doc(id).await?;
        let json = doc_json(&current)?;
        if body_sha256(&json) != expected_stamp {
            return refuse(
                REFUSAL_CONFLICT,
                format!("{id}'s body changed; refresh before toggling {block_id}"),
            );
        }
        let doc = parse_strict(&json).map_err(Error::Other)?;
        let Some(target) = find_block(&doc.blocks, block_id) else {
            return refuse(
                REFUSAL_NOT_FOUND,
                format!("block {block_id} does not exist in {id}"),
            );
        };
        if target.t != "todo" {
            let kind = &target.t;
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!("block {block_id} in {id} is {kind}, not a checklist item"),
            );
        }
        let check = BlockOp::SetAttr {
            block_id: block_id.into(),
            key: "checked".into(),
            value: Some(Value::Bool(checked)),
        };
        let applied = apply_ops(&doc, &[check]);
        let (next, ops) = applied.map_err(|err| Error::Other(err.to_string()))?;
        let canonical = marshal_canonical(&next).map_err(Error::Other)?;
        let stamp = body_sha256(&canonical);
        let made_on = seed_backing_hash(&current);
        self.commit_inline_body_edit(id, next.clone(), canonical, &made_on, by)
            .await?;
        let author = Author {
            kind: AuthorKind::User,
            ..Author::default()
        };
        let synced_by = (author, String::new());
        self.sync_open_seed_block_doc(&seed.profile_id, id, &made_on, ops, next, synced_by)
            .await;
        Ok(stamp)
    }

    /// Moves the bodies that an older attn wrote into seeds to where they are now kept.
    pub async fn adopt_inline_seed_bodies(self: &Arc<Self>) -> Result<()> {
        pausepoint::at(pausepoints::SEED_BODIES_ADOPTING).await;
        let of = self.garden_collection(COLLECTION_SEEDS).await?;
        let inline = self.store.read_inline_seed_bodies(&of).await?;
        for found in &inline {
            self.adopt_inline_seed_body(found).await.map_err(|err| {
                format!(
                    "seed {} holds a body written by an older attn build that could not be moved: {err}",
                    found.id
                )
            })?;
        }
        if !inline.is_empty() {
            self.logf(&format!(
                "garden: adopted {} seed bodies written by an older attn build",
                inline.len()
            ));
        }
        Ok(())
    }

    async fn adopt_inline_seed_body(self: &Arc<Self>, inline: &InlineSeedBody) -> Result<()> {
        let current = self.read_seed_body_doc(&inline.id).await?;
        let latest = self.latest_body_version(&inline.id).await?;
        let differs = inline.body != current.text;
        if differs && (!current.text.is_empty() || latest.version > 0) {
            let edit = BodyEdit {
                seed_id: inline.id.clone(),
                body: inline.body.clone(),
                base_sha256: current.sha256(),
                note: "written by an older attn build, which could not see the previous text; that text stays in the previous body version".into(),
                ..BodyEdit::default()
            };
            self.commit_body_edit(&edit, Some(&Actor::ATTN)).await?;
            return Ok(());
        }
        let (seed, stamp) = self.read_seed(&inline.id).await?;
        let mut writes = vec![put(
            COLLECTION_SEEDS,
            &seed.id,
            seed.encode()?,
            Some(stamp.rev),
        )];
        if differs {
            let body = encode_seed_body(&inline.body)?;
            writes.push(put(COLLECTION_SEED_BODIES, &seed.id, body, None));
        }
        self.documents.commit_all(writes, self.clock.wall()).await?;
        self.announce_committed().await;
        Ok(())
    }
}
