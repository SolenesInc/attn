use std::path::PathBuf;

use attn_client::Facts;
use attn_protocol::{AttachmentOwner, QuickCaptureDraft};
use rune::Tx;
use serde::Serialize;
use serde_json::Value;

use super::{Busy, CHIEF, Draft, Panel};
use crate::draft_keeping::{Keeper, Keeping, Kept, adopt_text, follow, joined, save_due};
use crate::draft_local::{self, LocalCopy, Place};
use crate::requests::Answer;
use crate::uploads::{Attaching, File, carry_on, copy_with_files, follow_files, pasted};

#[derive(Serialize)]
struct InProfile<'a, M> {
    profile_id: &'a str,
    #[serde(flatten)]
    message: M,
}

impl Keeper for Panel {
    fn facts(&self) -> &Facts {
        &self.facts
    }

    fn draft_copies(&self) -> Option<PathBuf> {
        Some(draft_local::root(&self.data_dir))
    }

    fn ask<M: Serialize>(
        &mut self,
        build: impl FnOnce(String) -> M,
        then: impl FnOnce(&mut Panel, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) {
        let id = format!("native-{}", uuid::Uuid::new_v4());
        let message = InProfile {
            profile_id: self.draft.profile(),
            message: build(id.clone()),
        };
        match self.daemon.send(&message) {
            Ok(()) => self
                .requests
                .wait(id, &message, attn_client::Reach::Home, Box::new(then)),
            Err(_) => then(self, Answer::NotSent, tx),
        }
    }
}

pub(super) fn form_of(capture: String, text: &str, mailbox: &str, files: Vec<String>) -> Value {
    if text.is_empty() && mailbox == CHIEF && files.is_empty() {
        return Value::Null;
    }
    let draft = QuickCaptureDraft {
        capture_id: capture,
        text: text.to_owned(),
        member_id: (mailbox != CHIEF).then(|| mailbox.to_owned()),
        attachments: (!files.is_empty()).then_some(files),
    };
    serde_json::to_value(draft).unwrap_or(Value::Null)
}

/// Follows the draft of the profile the panel shows. Answers whether it changed.
pub(super) fn poll(panel: &mut Panel, now: f64, tx: &mut Tx) -> bool {
    let (facts, root) = (panel.facts.clone(), draft_local::root(&panel.data_dir));
    let profile = panel.draft.profile().to_owned();
    let Some(followed) = follow(&mut panel.draft, &profile, (&facts, &root), None, now) else {
        return false;
    };
    let mut changed = followed.changed;
    if followed.reached {
        let held = facts.drafts.get(&Draft::KIND, &profile);
        let files = held.and_then(|stored| stored.files.as_deref());
        let moved = follow_files(&mut panel.draft, files.unwrap_or_default());
        changed |= moved.arrived;
        carry_on::<Draft>(panel, &profile, moved, tx);
    }
    save_due::<Draft>(panel, [(profile, followed.due)], tx);
    changed
}

impl Kept for Draft {
    const KIND: attn_protocol::DraftKind = attn_protocol::DraftKind::QuickCapture;

    type Keeper = Panel;

    fn find<'a>(panel: &'a mut Panel, profile: &str) -> Option<&'a mut Draft> {
        (panel.draft.profile() == profile).then_some(&mut panel.draft)
    }

    fn profile<'a>(facts: &'a Facts, profile: &str) -> Option<&'a str> {
        (facts.drafts.profile == profile).then_some(&facts.drafts.profile)
    }

    fn restore(panel: &mut Panel, profile: &str, place: &Place, copy: LocalCopy) {
        let draft = &mut panel.draft;
        draft.adopt(&copy.draft);
        for file in &mut draft.files {
            file.resume(place, &copy, |_| None);
        }
        draft.uncertain = !copy.waiting.is_null();
        draft.keeping = Keeping::unconfirmed(profile, copy);
    }

    fn keeping(&self) -> &Keeping {
        &self.keeping
    }

    fn keeping_mut(&mut self) -> &mut Keeping {
        &mut self.keeping
    }

    fn form(&self) -> Value {
        let files = self.files.iter().map(|file| file.id.clone()).collect();
        form_of(self.id.clone(), &self.text.text, &self.mailbox, files)
    }

    /// A capture whose send has no answer yet says so, so a later run asks before it sends again.
    fn copy(&self, form: &Value) -> LocalCopy {
        let waiting = if self.uncertain {
            form.clone()
        } else {
            Value::Null
        };
        copy_with_files(
            self,
            LocalCopy {
                waiting,
                ..LocalCopy::of(form)
            },
        )
    }

    fn in_transit(&self) -> bool {
        self.uncertain || self.files.iter().any(File::only_here)
    }

    fn undecided(&self) -> bool {
        self.uncertain
    }

    fn pasted(&self) -> Vec<(&str, &[u8])> {
        pasted(self)
    }

    fn adopt(&mut self, form: &Value) {
        let stored: Option<QuickCaptureDraft> = serde_json::from_value(form.clone()).ok();
        let stored = stored.unwrap_or_else(|| QuickCaptureDraft {
            capture_id: uuid::Uuid::new_v4().to_string(),
            ..QuickCaptureDraft::default()
        });
        self.id = stored.capture_id;
        adopt_text(&mut self.text, &stored.text);
        self.mailbox = stored.member_id.unwrap_or_else(|| CHIEF.to_owned());
        let mut before = std::mem::take(&mut self.files);
        self.files = (stored.attachments.iter().flatten())
            .map(|id| match before.iter().position(|file| file.id == *id) {
                Some(at) => before.swap_remove(at),
                None => File::named_by_draft(id),
            })
            .collect();
    }

    fn join(&mut self, form: &Value) {
        if form.is_null() {
            return;
        }
        if self.form().is_null() {
            return self.adopt(form);
        }
        let mut theirs = Draft::default();
        theirs.adopt(form);
        let text = joined(&theirs.text.text, &self.text.text);
        adopt_text(&mut self.text, &text);
        if !theirs.files.is_empty() {
            self.id = theirs.id;
        }
        if self.mailbox == CHIEF {
            self.mailbox = theirs.mailbox;
        }
        for file in theirs.files {
            if self.files.iter().all(|ours| ours.id != file.id) {
                self.files.push(file);
            }
        }
    }
}

impl Attaching for Draft {
    fn files(&self) -> impl Iterator<Item = &File> {
        self.files.iter()
    }

    fn files_mut(&mut self) -> impl Iterator<Item = &mut File> {
        self.files.iter_mut()
    }

    fn owner(&self, _: &str) -> AttachmentOwner {
        AttachmentOwner {
            kind: attn_protocol::AttachmentOwnerKind::QuickCapture,
            id: self.id.clone(),
        }
    }

    fn settled(panel: &mut Panel, _: &str, tx: &mut Tx) {
        if panel.busy == Busy::Uploading {
            super::submit(panel, tx);
        }
    }

    fn say(panel: &mut Panel, _: &str, said: String) {
        panel.error = Some(said);
    }
}
