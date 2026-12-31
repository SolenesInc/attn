use std::fmt;
use std::time::SystemTime;

use attn_protocol::{ChatUnreadMessage, Draft, DraftKind, DraftOwner};
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, params};

use crate::asks::{OPEN_ASK, as_go_writes};
use crate::error::{Kind, Result, StoreError};
use crate::files::Files;
use crate::returned_messages::Returned;
use crate::sql::Sql;
use crate::store::Store;

/// Why a draft was not saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftError {
    /// The store holds this generation, or a newer one than the draft's.
    Stale {
        generation: i64,
    },
    Store(StoreError),
}

impl fmt::Display for DraftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DraftError::Stale { generation } => {
                write!(f, "the draft is already at generation {generation}")
            }
            DraftError::Store(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for DraftError {}

impl From<StoreError> for DraftError {
    fn from(err: StoreError) -> DraftError {
        DraftError::Store(err)
    }
}

impl From<rusqlite::Error> for DraftError {
    fn from(err: rusqlite::Error) -> DraftError {
        DraftError::Store(err.into())
    }
}

fn require_profile(profile: &str) -> Result<()> {
    match profile {
        "" => Err(StoreError::of(
            Kind::ProfileRequired,
            "profile_id is required",
        )),
        _ => Ok(()),
    }
}

fn owner_gone() -> StoreError {
    StoreError::of(Kind::DraftOwnerGone, "what the draft belongs to is gone")
}

fn read_draft(files: &Files, kind: &str, id: &str, content: &str) -> Option<Draft> {
    match attn_rt::gojson::parse::<Option<Draft>>(content.as_bytes()) {
        Ok(draft) => Some(draft.unwrap_or_default()),
        Err(err) => {
            files.store.log(format!(
                "the {kind} draft of {id} does not read, so it shows as none: {err}"
            ));
            None
        }
    }
}

fn to_store(mut draft: Draft) -> Draft {
    fn left_out<T>(list: &mut Option<Vec<T>>) {
        list.take_if(|list| list.is_empty());
    }
    draft.files = None;
    if let Some(ask) = &mut draft.ask {
        left_out(&mut ask.attachments);
        ask.answers = as_go_writes(&ask.answers);
    }
    if let Some(chat) = &mut draft.chat {
        left_out(&mut chat.blocks);
        left_out(&mut chat.files);
        left_out(&mut chat.marks);
        left_out(&mut chat.pictures);
    }
    if let Some(capture) = &mut draft.quick_capture {
        left_out(&mut capture.attachments);
    }
    draft
}

fn owner_lives(tx: &Connection, profile: &str, owner: &DraftOwner) -> Result<()> {
    let id = owner.id.as_str();
    let lives: bool = match &owner.kind {
        DraftKind::QuickCapture => id == profile,
        DraftKind::Chat => tx.value(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ? AND profile_id = ? AND closed_at = '')",
            [id, profile],
        )?,
        DraftKind::Ask => tx.value(
            &format!("SELECT EXISTS(SELECT 1 FROM asks WHERE id = ? AND {OPEN_ASK})"),
            [id],
        )?,
        DraftKind::Annotations => tx.value(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ? AND profile_id = ?)",
            [id, profile],
        )?,
        DraftKind::Unrecognized(kind) => {
            return Err(StoreError::new(format!(
                "unknown draft kind {}",
                golang::quote(kind)
            )));
        }
    };
    match lives {
        true => Ok(()),
        false => Err(owner_gone()),
    }
}

impl Store {
    pub async fn drafts(&self, profile: &str) -> Result<Vec<Draft>> {
        let profile = profile.trim().to_string();
        require_profile(&profile)?;
        self.0
            .read(move |files| {
                let rows: Vec<(String, String, String)> = files.home().all(
                    "SELECT kind, id, content FROM drafts WHERE profile_id = ? ORDER BY kind, id",
                    [profile],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?;
                Ok(rows
                    .iter()
                    .filter_map(|(kind, id, content)| read_draft(files, kind, id, content))
                    .collect())
            })
            .await
    }

    pub async fn draft(&self, profile: &str, owner: DraftOwner) -> Result<Option<Draft>> {
        let profile = profile.trim().to_string();
        require_profile(&profile)?;
        self.0
            .read(move |files| {
                let content: Option<String> = files
                    .home()
                    .value(
                        "SELECT content FROM drafts WHERE profile_id = ? AND kind = ? AND id = ?",
                        params![profile, owner.kind.as_str(), owner.id],
                    )
                    .optional()?;
                Ok(content.and_then(|content| {
                    read_draft(files, owner.kind.as_str(), &owner.id, &content)
                }))
            })
            .await
    }

    /// Saves the draft of an app. One that did not know of messages that attn put back goes behind them.
    pub async fn save_draft(
        &self,
        profile: &str,
        draft: Draft,
        at: SystemTime,
    ) -> std::result::Result<(), DraftError> {
        let profile = profile.trim().to_string();
        require_profile(&profile)?;
        let saved = self.0.locked(move |files| {
            let tx = files.begin()?;
            owner_lives(&tx, &profile, &draft.owner)?;
            let mut draft = draft;
            let mut kept = Kept::read(&tx, &draft.owner)?;
            if let Some(generation) = kept.generation {
                let saves = (draft.generation, draft.chat.take());
                match kept.returned.save(generation, saves) {
                    Ok(kept) => (draft.generation, draft.chat) = kept,
                    Err(generation) => return Ok(Err(DraftError::Stale { generation })),
                }
            }
            write_draft(&tx, &profile, draft, &kept.returned, at)?;
            tx.commit()?;
            Ok(Ok(()))
        });
        saved.await?
    }

    /// Puts messages of the person that no agent read into the draft of their chat, and gives the profile that it is in.
    /// None when they were put there before, or when the chat is closed.
    pub async fn return_to_draft(
        &self,
        owner: DraftOwner,
        messages: Vec<ChatUnreadMessage>,
        at: SystemTime,
    ) -> Result<Option<String>> {
        let returned = self.0.locked(move |files| {
            let tx = files.begin()?;
            let profile: Option<String> = tx
                .value(
                    "SELECT profile_id FROM sessions WHERE id = ? AND closed_at = ''",
                    [&owner.id],
                )
                .optional()?;
            let Some(profile) = profile else {
                return Ok(None);
            };
            let mut kept = Kept::read(&tx, &owner)?;
            let held = read_draft(files, owner.kind.as_str(), &owner.id, &kept.content);
            let held = held.and_then(|draft| draft.chat);
            let held = (kept.generation.unwrap_or_default(), held);
            let Some((generation, chat)) = kept.returned.put_back(messages, held) else {
                return Ok(None);
            };
            let draft = Draft {
                owner,
                generation,
                chat: Some(chat),
                ..Draft::default()
            };
            write_draft(&tx, &profile, draft, &kept.returned, at)?;
            tx.commit()?;
            Ok(Some(profile))
        });
        returned.await
    }
}

/// What the store has of a draft, None for one that was never saved.
struct Kept {
    generation: Option<i64>,
    content: String,
    returned: Returned,
}

impl Kept {
    fn read(tx: &Connection, owner: &DraftOwner) -> Result<Kept> {
        let kept: Option<(i64, String, String)> = tx
            .one(
                "SELECT generation, content, returned FROM drafts WHERE kind = ? AND id = ?",
                params![owner.kind.as_str(), owner.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let generation = kept.as_ref().map(|(generation, ..)| *generation);
        let (_, content, returned) = kept.unwrap_or((0, "null".into(), String::new()));
        Ok(Kept {
            generation,
            content,
            returned: match returned.is_empty() {
                true => Returned::default(),
                false => serde_json::from_str(&returned)?,
            },
        })
    }
}

fn write_draft(
    tx: &Connection,
    profile: &str,
    draft: Draft,
    returned: &Returned,
    at: SystemTime,
) -> Result<()> {
    let draft = to_store(draft);
    let returned = match returned.is_empty() {
        true => String::new(),
        false => golang::json(returned)?,
    };
    let owner = &draft.owner;
    tx.exec(
        "INSERT INTO drafts (profile_id, kind, id, generation, content, returned, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(kind, id) DO UPDATE SET generation = excluded.generation, content = excluded.content, returned = excluded.returned, updated_at = excluded.updated_at",
        params![
            profile,
            owner.kind.as_str(),
            owner.id,
            draft.generation,
            golang::json(&draft)?,
            returned,
            golang::sortable(at)
        ],
    )?;
    Ok(())
}
