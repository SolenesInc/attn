//! What the user comments on a file from a phone, kept as a thread of the document's Collab.

use std::sync::Arc;

use attn_documents::attndoc::is_attndoc_path;
use attn_documents::livedoc::{Author, AuthorKind, Collab, Thread, ThreadMessage};
use attn_foundation::who::{Address, MemberKey, Party};
use attn_garden::inbox::{FILE_COMMENT, Item};
use attn_protocol::go_values::STATE_PENDING_APPROVAL;

use crate::commands_doc::{new_thread_id, unique_passage};
use crate::live_doc::decode_live_doc_row;
use crate::prelude::*;
use attnd_base::agents::agent_msg::reads_inbox_doorbells;
use attnd_base::desktops_files::file_copies::LinkedFile;
use attnd_base::documents::file_comments::{CommentReceiver, Commented, FileComment};
use attnd_base::documents::live_doc::DAEMON_CLIENT;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::doc_backing::DocBacking;
use attnd_state::documents::live_doc::{Actor, Entry, EntryKind};

const MAX_COMMENT_ID: usize = 64;

const NO_CHIEF: &str = "this profile has no Chief yet, so nobody would get your comment";

fn block_quote(text: &str) -> String {
    let lines: Vec<String> = text.lines().map(|line| format!("> {line}")).collect();
    lines.join("\n")
}

pub struct Placed {
    thread: Thread,
    collab: Collab,
    has_collab_changed: bool,
}

#[methods]
impl Actor {
    /// Opens the thread of a comment, or finds the one that it opened before.
    async fn place_comment(
        &mut self,
        profile_id: &str,
        receiver: Author,
        policy: String,
        comment: FileComment,
        message: ThreadMessage,
    ) -> Result<Placed, String> {
        self.check_collab_profile(profile_id)?;
        let before = self.document.collab.clone();
        let mut collab = before
            .clone()
            .filter(|collab| collab.active)
            .unwrap_or_else(|| Collab {
                active: true,
                profile_id: profile_id.to_owned(),
                policy,
                collaborators: Vec::new(),
            });
        let is_same = |one: &str, other: &str| !one.is_empty() && one == other;
        collab.collaborators.retain(|author| {
            !is_same(&author.member, &receiver.member)
                && !is_same(&author.session_id, &receiver.session_id)
        });
        collab.collaborators.push(receiver);
        let has_collab_changed = before.as_ref() != Some(&collab);
        if has_collab_changed {
            let change = Entry {
                collab: Some(collab.clone()),
                ..Entry::new(EntryKind::Collab)
            };
            self.sequence(change, DAEMON_CLIENT).await?;
        }
        let opened_by_it = |thread: &&Thread| {
            let first = thread.messages.first();
            first.is_some_and(|first| first.id == comment.id)
        };
        let thread = match self.document.threads.iter().find(opened_by_it) {
            Some(thread) => thread.clone(),
            None => {
                let thread = self.thread_of(&comment, message);
                let open = Entry {
                    thread: Some(thread.clone()),
                    ..Entry::new(EntryKind::ThreadOpen)
                };
                self.sequence(open, DAEMON_CLIENT).await?;
                thread
            }
        };
        Ok(Placed {
            thread,
            collab,
            has_collab_changed,
        })
    }

    fn thread_of(&self, comment: &FileComment, mut message: ThreadMessage) -> Thread {
        let passage = &comment.passage;
        let place = (!passage.is_empty() && comment.is_passage_unique)
            .then(|| unique_passage(self.text(), passage, "").ok())
            .flatten();
        let (start, quote) = match place {
            Some(start) => (start, passage.clone()),
            None => (0, String::new()),
        };
        if quote.is_empty() && !passage.is_empty() {
            message.text = format!("{}\n\n{}", block_quote(passage), message.text);
        }
        Thread {
            id: new_thread_id(),
            start: start as i64,
            end: (start + quote.len()) as i64,
            quote,
            messages: vec![message],
            ..Thread::default()
        }
    }
}

#[methods]
impl Daemon {
    /// Who gets a comment on a note of the profile's Notebook, or why nobody can.
    pub async fn note_comment_receiver(&self, profile_id: &str) -> Result<CommentReceiver, String> {
        let party = self.chief_party(profile_id).await.ok_or(NO_CHIEF)?;
        let name = self.addressee_name(&party.clone().address()).await;
        let name = name.unwrap_or_else(|| "The Chief".to_owned());
        if self.require_member_harness(&party).await.is_err() {
            return Err(format!(
                "{name} has no harness yet; choose one for it in attn on your computer"
            ));
        }
        Ok(CommentReceiver { party, name })
    }

    /// A session gets the comments on its files itself, as the crew member that it runs when it runs one.
    pub async fn session_comment_receiver(&self, session: &str) -> Result<CommentReceiver, String> {
        let Some(shown) = self
            .store
            .across_profiles("resolves the live session that receives a file comment")
            .session(session)
            .await
        else {
            return Err("this session is closed".to_owned());
        };
        if !reads_inbox_doorbells(&shown) {
            return Err(
                "this session is a shell, so no agent here would get your comment".to_owned(),
            );
        }
        let party = self.party_of_session(session).await;
        let name = self.addressee_name(&party.clone().address()).await;
        Ok(CommentReceiver {
            party,
            name: name.unwrap_or_else(|| "the session".to_owned()),
        })
    }

    /// Whom a comment on a file of the profile reaches: the receiver first, then each session that its Collab
    /// invited.
    pub async fn comment_receivers(
        self: &Arc<Self>,
        profile_id: &str,
        file: &LinkedFile,
        receiver: &CommentReceiver,
    ) -> Vec<String> {
        let collab = match self.commented_backing(profile_id, file).await {
            Some(backing) => self.active_doc_collab(&backing).await,
            None => None,
        };
        let addresses = self.addresses_of(profile_id, receiver, collab.as_ref());
        let mut names = Vec::new();
        for address in addresses.await {
            names.extend(self.addressee_name(&address).await);
        }
        names
    }

    /// The document that keeps the threads on a file. None for one that attn shows no threads on, or on an outpost.
    async fn commented_backing(
        self: &Arc<Self>,
        profile_id: &str,
        file: &LinkedFile,
    ) -> Option<DocBacking> {
        if !file.host.is_empty() || is_attndoc_path(&file.path) {
            return None;
        }
        let backing = self.resolve_doc_backing(profile_id, "", &file.path, "");
        backing.await.ok()
    }

    async fn addresses_of(
        &self,
        profile_id: &str,
        receiver: &CommentReceiver,
        collab: Option<&Collab>,
    ) -> Vec<Address> {
        let mut addresses = vec![receiver.party.clone().address()];
        let collab = collab.filter(|collab| collab.active && collab.profile_id == profile_id);
        let store = self.store.for_profile(profile_id);
        for author in collab.iter().flat_map(|collab| &collab.collaborators) {
            let address = match MemberKey::parse(&author.member) {
                Ok(member) => Party::member(member).address(),
                Err(_) if store.session(&author.session_id).await.is_none() => continue,
                Err(_) => self.inbox_address_of(&author.session_id).await,
            };
            if !addresses.contains(&address) {
                addresses.push(address);
            }
        }
        addresses
    }

    pub async fn comment_on_file(
        self: &Arc<Self>,
        profile_id: &str,
        file: &LinkedFile,
        receiver: CommentReceiver,
        mut comment: FileComment,
    ) -> Result<Commented, String> {
        comment.text = comment.text.trim().to_owned();
        if comment.text.is_empty() {
            return Err("a comment needs text".to_owned());
        }
        if comment.id.is_empty() || comment.id.len() > MAX_COMMENT_ID {
            return Err(format!(
                "a comment needs an id of 1 to {MAX_COMMENT_ID} bytes"
            ));
        }
        let placed = match self.commented_backing(profile_id, file).await {
            None => None,
            Some(backing) => {
                let placed = self
                    .place_file_comment(profile_id, &backing, &receiver, &comment)
                    .await?;
                Some((backing, placed))
            }
        };
        let (shown, thread, collab) = match &placed {
            Some((backing, placed)) => (backing.path(), Some(&placed.thread), Some(&placed.collab)),
            None => (file.path.clone(), None, None),
        };
        let text = comment_text(&shown, &comment, thread);
        let mut sent_to = Vec::new();
        for address in self.addresses_of(profile_id, &receiver, collab).await {
            let item = Item {
                id: format!("{}:{address}", comment.id),
                to: address.clone(),
                kind: FILE_COMMENT.into(),
                source: shown.clone(),
                text: text.clone(),
                hint: String::new(),
                key: String::new(),
                notice: None,
            };
            if let Err(err) = self.send_to_inbox(item).await {
                if sent_to.is_empty() {
                    return Err(err.to_string());
                }
                self.logf(&format!(
                    "comment on a file: {address} did not get it: {err}"
                ));
                continue;
            }
            sent_to.extend(self.addressee_name(&address).await);
            if let Some(holder) = self.inbox_holder(&address).await
                && holder.state != STATE_PENDING_APPROVAL
            {
                self.hand_back_turn(&holder.id).await;
            }
        }
        Ok(Commented {
            sent_to,
            is_on_passage: thread.is_some_and(|thread| !thread.quote.is_empty()),
            is_on_file: thread.is_some(),
        })
    }

    async fn place_file_comment(
        self: &Arc<Self>,
        profile_id: &str,
        backing: &DocBacking,
        receiver: &CommentReceiver,
        comment: &FileComment,
    ) -> Result<Placed, String> {
        let session = self.live_session_of(&receiver.party).await;
        let mut author = match &session {
            Some(session) => self.session_author(session).await,
            None => Author {
                kind: AuthorKind::Agent,
                ..Author::default()
            },
        };
        author.name = receiver.name.clone();
        if let Some(member) = receiver.party.as_member() {
            author.member = member.as_str().to_owned();
        }
        let message = ThreadMessage {
            id: comment.id.clone(),
            author: Author {
                kind: AuthorKind::User,
                ..Author::default()
            },
            text: comment.text.clone(),
            created_at: self.clock.wall().into(),
            pending: false,
        };
        let policy = self.agent_edit_policy().name().to_owned();
        let (profile, comment) = (profile_id.to_owned(), comment.clone());
        let placed = self.change_live_doc_for_agent(backing, true, false, move |actor| {
            Box::pin(async move {
                let placed = actor.place_comment(&profile, author, policy, comment, message);
                placed.await
            })
        });
        let placed: Option<(Placed, String)> = placed.await?;
        let (placed, _) = placed.ok_or("the document closed")?;
        if placed.has_collab_changed {
            self.broadcast_doc_collab_changed(profile_id, backing, &placed.collab, None);
        }
        Ok(placed)
    }

    /// The threads on a file of the profile, without what the user has not sent.
    pub async fn file_comment_threads(
        self: &Arc<Self>,
        profile_id: &str,
        file: &LinkedFile,
    ) -> Result<Vec<Thread>, String> {
        let Some(backing) = self.commented_backing(profile_id, file).await else {
            return Ok(Vec::new());
        };
        let profile = profile_id.to_owned();
        let open = self.with_open_live_doc(&backing, move |actor| {
            Box::pin(async move {
                actor.check_collab_profile(&profile)?;
                Ok(actor.document.threads.clone())
            })
        });
        let threads: Result<Vec<Thread>, String> = match open.await {
            Some(threads) => threads,
            None => {
                let row = self.store.live_doc(&backing.key()).await;
                let Some(row) = row.map_err(|err| err.to_string())? else {
                    return Ok(Vec::new());
                };
                let document = decode_live_doc_row(&row)?.document;
                let collab = document.collab.filter(|collab| collab.active);
                match collab.is_some_and(|collab| collab.profile_id != profile_id) {
                    true => Err(attnd_base::documents::doc_collab::OTHER_PROFILE.to_owned()),
                    false => Ok(document.threads),
                }
            }
        };
        let mut threads = threads?;
        for thread in &mut threads {
            thread.messages.retain(|message| !message.pending);
        }
        threads.retain(|thread| !thread.messages.is_empty());
        Ok(threads)
    }
}

fn comment_text(path: &str, comment: &FileComment, thread: Option<&Thread>) -> String {
    let on = match comment.passage.is_empty() {
        true => ", as a whole:".to_owned(),
        false => format!(", on this passage:\n\n{}\n", block_quote(&comment.passage)),
    };
    let words = &comment.text;
    let answer = match thread {
        Some(thread) => format!(
            "Answer on the file with `doc_reply`, with this path and the thread id {}. Propose a change to its text with `doc_edit`.",
            thread.id
        ),
        None => "Answer in this chat: comments on this file show only here.".to_owned(),
    };
    format!("The user commented on {path} from their phone{on}\n{words}\n\n{answer}")
}
