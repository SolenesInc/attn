use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use attn_protocol::{
    AskDraft, Attachment, AttachmentPutResult, AttachmentResult, AttachmentResultMessage, Draft,
    DraftFile, DraftOwner, DraftSaveResultMessage, DraftUpdatedMessage,
};
use attn_testkit::{Daemon, Request, World, message, push};
use base64::Engine;
use serde_json::Value;

type Owner = (String, String);

/// The drafts a home holds and the files uploaded for them, which outlive the app.
#[derive(Clone, Default)]
pub(super) struct Drafts(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    drafts: BTreeMap<Owner, Draft>,
    files: BTreeMap<String, DraftFile>,
}

pub(super) fn draft(kind: &str, id: &str, generation: i64) -> Draft {
    Draft {
        owner: DraftOwner {
            kind: kind.into(),
            id: id.into(),
        },
        generation,
        ..Draft::default()
    }
}

pub(super) fn pushed(draft: Draft) -> DraftUpdatedMessage {
    DraftUpdatedMessage {
        profile_id: "work".into(),
        draft,
        ..DraftUpdatedMessage::new()
    }
}

fn names(draft: &Draft) -> Vec<&String> {
    let ask = draft.ask.iter();
    ask.flat_map(|ask| {
        let answered = (ask.answers.iter()).flat_map(|a| a.attachments.iter().flatten());
        ask.attachments.iter().flatten().chain(answered)
    })
    .collect()
}

impl Held {
    fn with_files(&self, draft: &Draft) -> Draft {
        let files: Vec<DraftFile> = (names(draft).into_iter())
            .filter_map(|id| self.files.get(id).cloned())
            .collect();
        Draft {
            files: (!files.is_empty()).then_some(files),
            ..draft.clone()
        }
    }
}

impl Drafts {
    pub(super) fn holding(drafts: impl IntoIterator<Item = Draft>) -> Drafts {
        let home = Drafts::default();
        drafts.into_iter().for_each(|draft| home.hold(draft));
        home
    }

    pub(super) fn hold(&self, draft: Draft) {
        let mut held = self.0.lock().unwrap();
        for file in draft.files.iter().flatten() {
            held.files.insert(file.attachment.id.clone(), file.clone());
        }
        let owner = (draft.owner.kind.clone(), draft.owner.id.clone());
        held.drafts.insert(owner, draft);
    }

    pub(super) fn all(&self) -> Vec<Draft> {
        let held = self.0.lock().unwrap();
        (held.drafts.values())
            .map(|draft| held.with_files(draft))
            .collect()
    }

    pub(super) fn get(&self, kind: &str, id: &str) -> Option<Draft> {
        (self.all().into_iter()).find(|draft| draft.owner.kind == kind && draft.owner.id == id)
    }

    pub(super) fn ask(&self, id: &str) -> Option<AskDraft> {
        self.get("ask", id)?.ask
    }

    /// Answers draft saves as the home does: a generation it already has is refused as stale, and
    /// one it takes goes to every window.
    pub(super) fn keep(&self, daemon: &Daemon) {
        let home = self.clone();
        daemon.on("draft_save", move |r| home.save(r));
    }

    fn save(&self, request: &Request) -> Vec<Value> {
        let coming: Draft = serde_json::from_value(request["draft"].clone()).unwrap();
        let owner = coming.owner.clone();
        let held = self.get(&owner.kind, &owner.id);
        let newest = held.map_or(0, |held| held.generation);
        let stale = coming.generation <= newest;
        let result = message(DraftSaveResultMessage {
            request_id: request["request_id"].as_str().unwrap().into(),
            success: !stale,
            stale: stale.then_some(true),
            generation: coming.generation.max(newest),
            ..DraftSaveResultMessage::new()
        });
        if stale {
            return vec![result];
        }
        self.hold(coming);
        let kept = self.get(&owner.kind, &owner.id).expect("held above");
        vec![result, push(pushed(kept))]
    }

    /// Takes uploads as the home does: the draft that names a file goes to every window again
    /// when the file is whole.
    pub(super) fn take_files(&self, daemon: &Daemon) {
        let home = self.clone();
        daemon.on("attachment_put", move |put| {
            let (result, told) = home.put(put);
            std::iter::once(result)
                .chain(told.into_iter().map(push))
                .collect::<Vec<_>>()
        });
    }

    fn put(&self, put: &Request) -> (Value, Vec<DraftUpdatedMessage>) {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(put["data_base64"].as_str().unwrap())
            .unwrap();
        let next_offset = put["offset"].as_i64().unwrap() + bytes.len() as i64;
        let id = put["attachment_id"].as_str().unwrap().to_owned();
        self.0.lock().unwrap().files.insert(
            id.clone(),
            DraftFile {
                attachment: Attachment {
                    id: id.clone(),
                    name: put["name"].as_str().unwrap().into(),
                    media_type: "image/png".into(),
                    bytes: next_offset,
                },
                ready: put["final"] == true,
            },
        );
        let result = message(AttachmentResultMessage {
            request_id: put["request_id"].as_str().unwrap().into(),
            profile_id: "work".into(),
            success: true,
            result: Some(AttachmentResult {
                upload: Some(AttachmentPutResult {
                    next_offset,
                    attachment: None,
                }),
                ..AttachmentResult::default()
            }),
            ..AttachmentResultMessage::new()
        });
        let told = (self.all().into_iter())
            .filter(|draft| names(draft).contains(&&id))
            .map(pushed);
        (result, told.collect())
    }

    /// Answers an upload the script held.
    pub(super) fn answer_put(&self, world: &mut World, put: &Request) {
        let (result, told) = self.put(put);
        world.daemon.reply_to(put, result);
        told.into_iter().for_each(|told| world.daemon.emit(told));
        world.settle();
    }
}
