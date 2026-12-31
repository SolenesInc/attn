use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use attn_protocol::{
    AskDraft, Attachment, AttachmentPutResult, AttachmentResult, AttachmentResultMessage, Draft,
    DraftFile, DraftKind, DraftOwner, DraftSaveResultMessage, DraftUpdatedMessage, ProfileID,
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
    bytes: BTreeMap<String, Vec<u8>>,
}

pub(super) fn draft(kind: &str, id: &str, generation: i64) -> Draft {
    Draft {
        owner: DraftOwner {
            kind: DraftKind::from_wire(kind),
            id: id.into(),
        },
        generation,
        ..Draft::default()
    }
}

pub(super) fn pushed(draft: Draft) -> DraftUpdatedMessage {
    let profile_id = match draft.owner.kind {
        DraftKind::QuickCapture => draft.owner.id.clone(),
        _ => "work".into(),
    };
    DraftUpdatedMessage {
        profile_id: ProfileID::new(profile_id),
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
    .chain((draft.quick_capture.iter()).flat_map(|capture| capture.attachments.iter().flatten()))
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
        let owner = (draft.owner.kind.as_str().to_owned(), draft.owner.id.clone());
        held.drafts.insert(owner, draft);
    }

    pub(super) fn all(&self) -> Vec<Draft> {
        let held = self.0.lock().unwrap();
        (held.drafts.values())
            .map(|draft| held.with_files(draft))
            .collect()
    }

    pub(super) fn get(&self, kind: &str, id: &str) -> Option<Draft> {
        (self.all().into_iter())
            .find(|draft| draft.owner.kind.as_str() == kind && draft.owner.id == id)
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

    pub(super) fn save(&self, request: &Request) -> Vec<Value> {
        let coming: Draft = serde_json::from_value(request["draft"].clone()).unwrap();
        let owner = coming.owner.clone();
        let held = self.get(owner.kind.as_str(), &owner.id);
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
        let kept = self
            .get(owner.kind.as_str(), &owner.id)
            .expect("held above");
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

    /// The bytes that arrived of a file.
    pub(super) fn bytes(&self, file: &str) -> Option<Vec<u8>> {
        self.0.lock().unwrap().bytes.get(file).cloned()
    }

    /// The file, once the home has all of it.
    pub(super) fn whole(&self, file: &str) -> Option<Attachment> {
        let held = self.0.lock().unwrap();
        let held = held.files.get(file).filter(|held| held.ready)?;
        Some(held.attachment.clone())
    }

    pub(super) fn has(&self, file: &str) -> bool {
        self.whole(file).is_some()
    }

    pub(super) fn restore(&self, file: &str, bytes: Vec<u8>) {
        self.0.lock().unwrap().bytes.insert(file.to_owned(), bytes);
    }

    pub(super) fn discard(&self, file: &str) {
        let mut held = self.0.lock().unwrap();
        held.files.remove(file);
        held.bytes.remove(file);
    }

    /// Takes a chunk as the home does: one it has some of adds only the rest, and the answer says
    /// how much of the file is there.
    pub(super) fn put(&self, put: &Request) -> (Value, Vec<DraftUpdatedMessage>) {
        let chunk = base64::engine::general_purpose::STANDARD
            .decode(put["data_base64"].as_str().unwrap())
            .unwrap();
        let offset = put["offset"].as_u64().unwrap() as usize;
        let id = put["attachment_id"].as_str().unwrap().to_owned();
        let name = put["name"].as_str().unwrap().to_owned();
        let (next_offset, attachment) = {
            let mut held = self.0.lock().unwrap();
            let bytes = held.bytes.entry(id.clone()).or_default();
            assert!(offset <= bytes.len(), "a chunk past what arrived of {name}");
            let had = (bytes.len() - offset).min(chunk.len());
            assert!(bytes[offset..offset + had] == chunk[..had]);
            bytes.extend_from_slice(&chunk[had..]);
            let size = bytes.len() as i64;
            let ready = held.files.get(&id).is_some_and(|file| file.ready);
            let file = DraftFile {
                attachment: Attachment {
                    id: id.clone(),
                    media_type: if name.ends_with(".png") {
                        "image/png".into()
                    } else {
                        "application/octet-stream".into()
                    },
                    name,
                    bytes: size,
                },
                ready: ready || put["final"] == true,
            };
            let whole = file.ready.then(|| file.attachment.clone());
            held.files.insert(id.clone(), file);
            (size, whole)
        };
        let result = message(AttachmentResultMessage {
            request_id: put["request_id"].as_str().unwrap().into(),
            profile_id: ProfileID::new(put["profile_id"].as_str().unwrap_or("work")),
            success: true,
            result: Some(AttachmentResult {
                upload: Some(AttachmentPutResult {
                    next_offset,
                    attachment,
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
