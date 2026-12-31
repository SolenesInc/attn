use attn_documents::livedoc::{Document, Edit, Op, Splice, WRITE_OUT_DELAY, diff, transform_both};
use attn_documents::notebook;
use attn_foundation::crashpoint;
use attn_rt::{clock, golang};
use attn_store::LiveDocOp as Journaled;
use tokio::sync::oneshot;

use crate::prelude::*;
use attnd_base::documents::doc_backing::DocWrite;
use attnd_base::documents::live_doc::{
    CRASH_AFTER_WRITTEN, DAEMON_CLIENT, OpsMessage, WRITE_OUT_TIMER, WroteOut, new_id,
};
use attnd_macros::methods;
use attnd_state::documents::live_doc::{Actor, Borrowed, Entry, EntryKind, LiveDoc, LoadError};

#[methods]
impl Entry {
    /// Answers with the splices that the text went through.
    fn apply_to(&self, doc: &mut Document) -> Result<Vec<Splice>, String> {
        fn held<'a, T>(value: &'a Option<T>, name: &str) -> Result<&'a T, String> {
            value
                .as_ref()
                .ok_or_else(|| format!("an entry needs its {name}"))
        }
        let resolved = self.resolved.unwrap_or_default();
        match self.kind {
            EntryKind::Splices => {
                let op = held(&self.op, "op")?;
                doc.apply(op, &self.edit.clone().unwrap_or_else(Edit::by_user))?;
                return Ok(op.splices.clone());
            }
            EntryKind::Revert => return doc.revert(&self.edit_id),
            EntryKind::Review => doc.review(&self.edit_id)?,
            EntryKind::Author => {
                let named = held(&self.edit, "edit")?;
                let edit = doc.edits.get_mut(&named.id);
                edit.ok_or_else(|| format!("no edit {}", named.id))?.author = named.author.clone();
            }
            EntryKind::Suggest => doc.suggest(held(&self.suggestion, "suggestion")?.clone())?,
            EntryKind::Dismiss => doc.dismiss(&self.suggestion_id),
            EntryKind::ThreadOpen => doc.open_thread(held(&self.thread, "thread")?.clone())?,
            EntryKind::ThreadReply => {
                let message = held(&self.message, "message")?.clone();
                doc.reply_thread(&self.thread_id, message, resolved)?;
            }
            EntryKind::ThreadResolve => doc.resolve_thread(&self.thread_id, resolved)?,
            EntryKind::ThreadsPublish => {
                doc.publish_thread_drafts(&self.thread_ids, &self.message_ids);
            }
            EntryKind::Collab => doc.collab.clone_from(&self.collab),
        }
        Ok(Vec::new())
    }
}

#[methods]
impl LiveDoc {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub async fn closed(&self) {
        self.closed.cancelled().await;
    }

    /// False when the document has closed, and the work is dropped.
    pub async fn post(
        &self,
        work: impl for<'a> FnOnce(&'a mut Actor) -> Borrowed<'a, ()> + Send + 'static,
    ) -> bool {
        self.inbox.send(Box::new(work)).await.is_ok()
    }

    /// Nothing when the document closed before it ran the work.
    pub async fn call<T: Send + 'static>(
        &self,
        work: impl for<'a> FnOnce(&'a mut Actor) -> Borrowed<'a, T> + Send + 'static,
    ) -> Option<T> {
        let (answer, answered) = oneshot::channel();
        self.post(move |actor| {
            Box::pin(async move {
                let _ = answer.send(work(actor).await);
            })
        })
        .await;
        answered.await.ok()
    }

    pub async fn write_out_now(&self) {
        self.post(|actor| Box::pin(actor.write_out_now())).await;
    }
}

#[methods]
impl Actor {
    pub fn id(&self) -> &str {
        self.doc.id()
    }

    pub fn handle(&self) -> LiveDoc {
        self.doc.clone()
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_ref().map(LoadError::as_str)
    }

    pub fn typed_load_error(&self) -> Option<&LoadError> {
        self.load_error.as_ref()
    }

    pub fn text(&self) -> &str {
        &self.document.fragment.text
    }

    pub(super) fn logf(&self, line: &str) {
        self.d
            .logf(&format!("live document {}: {line}", self.backing.key()));
    }

    async fn store_written(&mut self) -> Result<(), String> {
        let written = golang::json(&self.document).map_err(|err| err.to_string())?;
        let (key, reconcile) = (self.backing.key(), self.reconciling.json());
        let write = self
            .d
            .store
            .write_live_doc(&key, self.rev, &written, &reconcile);
        write.await.map_err(|err| err.to_string())?;
        self.row_text.clone_from(&self.document.fragment.text);
        Ok(())
    }

    /// Applies the entry, keeps it in the journal and tells every client. An entry that is not kept changes nothing.
    pub async fn sequence(&mut self, mut entry: Entry, client: &str) -> Result<(), String> {
        let mut next = self.document.clone();
        let splices = entry.apply_to(&mut next)?;
        if entry.kind == EntryKind::Revert {
            entry.op = Some(Op {
                id: String::new(),
                base: self.rev as usize,
                client: client.to_owned(),
                splices,
            });
        }
        entry.rev = self.rev + 1;
        let key = self.backing.key();
        let kept = match golang::json(&entry) {
            Ok(json) => {
                let op = Journaled {
                    rev: entry.rev,
                    entry: json,
                };
                let reconcile = self.reconciling.json();
                let append = self.d.store.append_live_doc_op(&key, op, &reconcile);
                append.await.map_err(|err| err.to_string())
            }
            Err(err) => Err(err.to_string()),
        };
        if let Err(err) = kept {
            self.logf(&format!("journal rev {}: {err}", entry.rev));
            return Err(format!("the daemon could not keep it: {err}"));
        }
        self.document = next;
        let live = &self.d.open_documents.live;
        if entry.kind == EntryKind::Collab {
            live.set_collab(&self.backing, self.document.collab.as_ref());
        }
        self.rev = entry.rev;
        if entry.kind.changes_text() {
            self.text_rev = entry.rev;
        }
        for (client_id, conn) in live.members(self.id()) {
            let message = OpsMessage {
                event: "live_doc_ops",
                doc: self.id(),
                client: &client_id,
                entries: std::slice::from_ref(&entry),
            };
            self.d.send_to_client(&conn, &message);
        }
        let writes_out = !entry.kind.is_collab_metadata();
        self.unwritten.extend(entry.op.clone());
        self.history.push(entry);
        if writes_out {
            self.arm_write_out();
        }
        Ok(())
    }

    fn trim_history(&mut self) {
        let floors = self.floors.values().copied();
        let floor = floors
            .min()
            .map_or(self.file_rev, |floor| floor.min(self.file_rev));
        let kept = self.history.iter().position(|entry| entry.rev > floor);
        self.history.drain(..kept.unwrap_or(self.history.len()));
    }

    fn arm_write_out(&mut self) {
        let doc = self.handle();
        let write = move || Box::pin(async move { doc.write_out_now().await }) as _;
        let (life, clock) = (&self.d.life, &self.d.clock);
        self.write_out_timer = None;
        self.write_out_timer =
            Some(life.after_func(clock, WRITE_OUT_TIMER, WRITE_OUT_DELAY, write));
    }

    pub async fn write_out_now(&mut self) {
        if self.write_out().await.wrote {
            self.backing.notify_changed(&self.d).await;
        }
    }

    async fn write_out(&mut self) -> WroteOut {
        self.write_out_timer = None;
        let mut out = WroteOut {
            wrote: false,
            exists: None,
        };
        if self.load_error.is_some() {
            return out;
        }
        let d = self.d.clone();
        let holds = 'held: {
            let content = match self.backing.read(&d, d.life.ctx()).await {
                Ok(content) => content,
                Err(err) => {
                    self.logf(&format!("read for write-out: {err}"));
                    return out;
                }
            };
            out.exists = Some(content.is_some());
            let is_outside_write = content
                .as_ref()
                .is_some_and(|content| content != self.text() && *content != self.file_text);
            if is_outside_write {
                let outside = content.as_deref().unwrap_or_default();
                if let Err(err) = self.reconcile(outside).await {
                    self.logf(&format!("reconcile an outside write: {err}"));
                    return out;
                }
            } else {
                self.reconciling.report = None;
            }
            match &content {
                Some(content) if content == self.text() => break 'held true,
                None if self.text_rev <= self.file_rev => break 'held false,
                _ => {}
            }
            let base = content.map(|content| notebook::hash(content.as_bytes()));
            let base = base.unwrap_or_default();
            let text = self.text().to_owned();
            let write = self.backing.write(&d, d.life.ctx(), &text, &base);
            match write.await {
                Err(err) => {
                    self.logf(&format!("write-out: {err}"));
                    return out;
                }
                Ok(DocWrite::Conflict) => {
                    self.logf(
                        "an outside write landed during write-out; the watcher reconciles it",
                    );
                    return out;
                }
                Ok(DocWrite::Written { hash, version }) => {
                    (out.wrote, out.exists) = (true, Some(true));
                    self.backing.after_write(&d, &text, &hash, version).await;
                    crashpoint::at(CRASH_AFTER_WRITTEN).await;
                    break 'held true;
                }
            }
        };
        if holds {
            self.file_text = self.text().to_owned();
            self.file_rev = self.rev;
            self.unwritten.clear();
            self.reconciling.absorbed.clear();
            self.reconciling.outside.clear();
            self.trim_history();
            match self.store_written().await {
                Ok(()) => {
                    self.written_rev = self.rev;
                    self.write_out_timer = None;
                }
                Err(err) => self.logf(&format!("store its row: {err}")),
            }
        }
        out
    }

    async fn reconcile(&mut self, content: &str) -> Result<(), String> {
        let mut op = Op {
            id: new_id(),
            base: self.rev as usize,
            client: DAEMON_CLIENT.to_owned(),
            splices: diff(&self.file_text, content),
        };
        let mut unwritten = self.unwritten.clone();
        for ours in &mut unwritten {
            let outside_first = op.client < ours.client;
            (op.splices, ours.splices) = transform_both(&op.splices, &ours.splices, outside_first);
        }
        let mut edit = Edit {
            id: new_id(),
            activity: "File write".to_owned(),
            at: clock::process().wall().into(),
            ..Edit::default()
        };
        let before = self.reconciling.clone();
        match self.reconciling.report.take() {
            Some(author) => {
                edit.author = author;
                self.reconciling.awaiting.clear();
            }
            None => self.reconciling.awaiting.clone_from(&edit.id),
        }
        self.reconciling.absorbed = notebook::hash(content.as_bytes());
        self.reconciling.outside = diff(&self.row_text, content);
        let sequenced = self
            .sequence(Entry::splices(op, Some(edit)), DAEMON_CLIENT)
            .await;
        if sequenced.is_err() {
            self.reconciling = before;
        } else {
            (self.file_text, self.unwritten) = (content.to_owned(), unwritten);
        }
        sequenced
    }
}
