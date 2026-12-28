use std::collections::HashSet;
use std::fmt::Write;
use std::sync::Arc;

use attn_documents::livedoc::{Author, AuthorKind, Collab, Thread, ThreadKind, ThreadMessage};
use attn_foundation::who::{MemberKey, Party};
use attn_protocol::{
    DocCollabChangedMessage, DocCollabGetMessage, DocCollabResultMessage, DocCollabSetMessage,
    DocThreadActMessage, DocThreadActResultMessage,
};
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::{From, Refusal};
use attn_session_monitor::{Delivery, Stage};

use crate::commands_doc::{new_thread_id, wire};
use crate::prelude::*;
use attnd_base::documents::commands_doc::AgentEditPolicy;
use attnd_base::documents::doc_collab::NOT_OPENED;
use attnd_base::documents::live_doc::{DAEMON_CLIENT, new_id};
use attnd_base::documents::live_docs::Holder;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::documents::doc_backing::DocBacking;
use attnd_state::documents::live_doc::{Actor, Entry, EntryKind, LiveDoc};

const CLOSED: &str = "the document closed";

const LOOKUP_APP_ONLY: &str = "document collab lookup requires the authenticated attn app client";

fn wire_host(host: &str) -> Option<String> {
    (!host.is_empty()).then(|| host.to_owned())
}

fn trimmed(value: Option<&String>) -> &str {
    value.map_or("", |value| value.trim())
}

struct Drafts {
    backing: DocBacking,
    collaborators: Vec<Author>,
    threads: Vec<DraftThread>,
}

struct DraftThread {
    id: String,
    quote: String,
    orphan: bool,
    messages: Vec<ThreadMessage>,
}

impl Drafts {
    fn message_ids(&self) -> Vec<String> {
        let messages = self.threads.iter().flat_map(|thread| &thread.messages);
        messages.map(|message| message.id.clone()).collect()
    }
}

/// What became of drafts that some collaborator got.
pub struct Published {
    delivered: usize,
    warning: String,
}

/// What a thread action did before it failed or ended.
#[derive(Default)]
pub struct Acted {
    thread_id: String,
    sequenced: bool,
    delivered: Option<usize>,
    error: String,
}

#[methods]
impl Actor {
    /// Takes the drafts that wait for a collaborator, so that no other delivery takes them too.
    fn take_drafts(
        &mut self,
        client_id: &str,
        profile_id: &str,
        thread_ids: &[String],
        message_ids: &[String],
    ) -> Result<Drafts, String> {
        self.check_thread_client(client_id, profile_id)?;
        let collab = self.document.collab.as_ref();
        let Some(collab) =
            collab.filter(|collab| collab.active && !collab.collaborators.is_empty())
        else {
            return Err("start Collab and invite a session before sending drafts".to_owned());
        };
        let is_asked = |asked: &[String], id: &String| asked.is_empty() || asked.contains(id);
        let is_draft = |message: &&ThreadMessage| {
            message.pending
                && !self.publishing.contains(&message.id)
                && is_asked(message_ids, &message.id)
        };
        let threads = self.document.threads.iter();
        let threads = threads
            .filter(|thread| is_asked(thread_ids, &thread.id))
            .map(|thread| DraftThread {
                id: thread.id.clone(),
                quote: thread.quote.clone(),
                orphan: thread.orphan,
                messages: thread.messages.iter().filter(is_draft).cloned().collect(),
            })
            .filter(|thread| !thread.messages.is_empty())
            .collect::<Vec<_>>();
        if threads.is_empty() {
            return Err("no draft comments or replies to send".to_owned());
        }
        let drafts = Drafts {
            backing: self.backing().clone(),
            collaborators: collab.collaborators.clone(),
            threads,
        };
        self.publishing.extend(drafts.message_ids());
        Ok(drafts)
    }
}

#[methods]
impl Daemon {
    pub async fn doc_collab_get(self: Arc<Self>, from: From<Self>, msg: DocCollabGetMessage) {
        let (client, profile_id) = (from.client, from.profile);
        let host = trimmed(msg.host.as_ref()).to_owned();
        let found = self.find_collab(&client, &profile_id, &host, msg.path.trim());
        let answer = match found.await {
            Ok((backing, collab)) => DocCollabResultMessage {
                request_id: msg.request_id,
                ok: true,
                path: backing.path(),
                host: wire_host(backing.host()),
                collab: Some(wire(&collab)),
                ..DocCollabResultMessage::default()
            },
            Err(err) => DocCollabResultMessage {
                request_id: msg.request_id,
                path: msg.path,
                host: wire_host(&host),
                error: Some(err),
                ..DocCollabResultMessage::default()
            },
        };
        self.send_to_client(&client, &answer);
    }

    async fn find_collab(
        self: &Arc<Self>,
        client: &WsClient,
        profile_id: &str,
        host: &str,
        path: &str,
    ) -> Result<(DocBacking, Collab), String> {
        let trusted = client.is_trusted();
        if !trusted && (!host.is_empty() || filepath::is_abs(path)) {
            return Err(LOOKUP_APP_ONLY.to_owned());
        }
        let backing = self.resolve_doc_backing(profile_id, host, path, "").await?;
        if !trusted && !backing.is_notebook() {
            return Err(LOOKUP_APP_ONLY.to_owned());
        }
        let active = self.active_doc_collab(&backing).await;
        let active = active.filter(|collab| collab.profile_id == profile_id);
        Ok((backing, active.unwrap_or_default()))
    }

    pub async fn doc_collab_set(self: Arc<Self>, from: From<Self>, msg: DocCollabSetMessage) {
        let (client, profile_id) = (from.client, from.profile);
        if let Err(err) = self.set_collab(&client, &profile_id, &msg).await {
            let refusal = DocCollabResultMessage {
                request_id: msg.request_id,
                path: msg.path,
                host: msg.host.filter(|host| !host.is_empty()),
                error: Some(err),
                ..DocCollabResultMessage::default()
            };
            self.send_to_client(&client, &refusal);
        }
    }

    async fn asked_collab(
        &self,
        profile_id: &str,
        msg: &DocCollabSetMessage,
    ) -> Result<Collab, String> {
        if !msg.active {
            return Ok(Collab::default());
        }
        let policy = match trimmed(msg.policy.as_ref()) {
            "" => self.agent_edit_policy(),
            asked => AgentEditPolicy::parse(asked)?,
        };
        let store = self.store.for_profile(profile_id);
        let mut seen = HashSet::new();
        let mut collaborators = Vec::new();
        for session in msg.collaborators.iter().flatten() {
            let session = session.trim();
            if session.is_empty() || seen.contains(session) {
                continue;
            }
            if store.session(session).await.is_none() {
                return Err(format!("session {session} is not open in this profile"));
            }
            seen.insert(session);
            let mut author = self.session_author(session).await;
            let member = self.crew_member_bound_to_session(session).await;
            if let Some(key) = member.and_then(|member| member.key) {
                author.member = key.as_str().to_owned();
            }
            collaborators.push(author);
        }
        if collaborators.is_empty() {
            return Err("invite at least one session to start collab".to_owned());
        }
        Ok(Collab {
            active: true,
            profile_id: profile_id.to_owned(),
            policy: policy.name().to_owned(),
            collaborators,
        })
    }

    /// The crew members in a document's Collab whose session has ended. The app could not show them, so their absence
    /// from what it asks for does not mean that the user removed them.
    async fn members_without_a_shown_session(
        &self,
        profile_id: &str,
        backing: &DocBacking,
        asked: &Collab,
    ) -> Vec<Author> {
        let before = self.active_doc_collab(backing).await;
        let before = before.filter(|before| before.profile_id == profile_id);
        let store = self.store.for_profile(profile_id);
        let mut unshown = Vec::new();
        for mut author in before.unwrap_or_default().collaborators {
            let Ok(member) = MemberKey::parse(&author.member) else {
                continue;
            };
            let is_asked = asked
                .collaborators
                .iter()
                .any(|asked| asked.member == author.member);
            if is_asked || store.session(&author.session_id).await.is_some() {
                continue;
            }
            let session = self.live_session_of(&Party::member(member)).await;
            author.session_id = session.map_or_else(String::new, |session| session.to_string());
            unshown.push(author);
        }
        unshown
    }

    async fn set_collab(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        profile_id: &str,
        msg: &DocCollabSetMessage,
    ) -> Result<(), String> {
        if !client.is_trusted() {
            return Err("document collab requires the authenticated attn app client".to_owned());
        }
        let host = msg.host.as_deref().unwrap_or_default();
        let backing = self.resolve_doc_backing(profile_id, host, &msg.path, "");
        let backing = backing.await?;
        let mut next = self.asked_collab(profile_id, msg).await?;
        if next.active {
            let unshown = self.members_without_a_shown_session(profile_id, &backing, &next);
            next.collaborators.extend(unshown.await);
        }
        let opens = if msg.active {
            true
        } else {
            let kept = self.store.has_live_doc(&backing.key()).await;
            kept.map_err(|err| err.to_string())?
        };
        let (profile, collab) = (profile_id.to_owned(), next.clone());
        let changed = self.change_live_doc_for_agent(&backing, opens, !msg.active, move |actor| {
            Box::pin(async move {
                actor.check_collab_profile(&profile)?;
                let before = actor
                    .document
                    .collab
                    .as_ref()
                    .filter(|before| before.active);
                let before = before.map_or(&[][..], |before| &before.collaborators);
                let is_invited = |author: &&Author| {
                    !before.iter().any(|before| {
                        before.session_id == author.session_id
                            || (!author.member.is_empty() && before.member == author.member)
                    })
                };
                let invited = collab.collaborators.iter().filter(is_invited);
                let invited: Vec<String> =
                    invited.map(|author| author.session_id.clone()).collect();
                let change = Entry {
                    collab: Some(collab),
                    ..Entry::new(EntryKind::Collab)
                };
                actor.sequence(change, DAEMON_CLIENT).await?;
                Ok(invited)
            })
        });
        let changed: Result<Option<(Vec<String>, String)>, String> = changed.await;
        let changed = match changed {
            Err(err) if !msg.active && err.ends_with(" does not exist") => None,
            changed => changed?,
        };
        if changed.is_none() && !msg.active {
            self.open_documents.live.set_collab(&backing, None);
        }
        let (invited, hash) = changed.unwrap_or_default();
        let hash = (!msg.active && !hash.is_empty()).then_some(hash);
        let answer = DocCollabResultMessage {
            request_id: msg.request_id.clone(),
            ok: true,
            path: backing.path(),
            host: wire_host(backing.host()),
            collab: Some(wire(&next)),
            hash: hash.clone(),
            ..DocCollabResultMessage::default()
        };
        self.send_to_client(client, &answer);
        self.broadcast_doc_collab_changed(profile_id, &backing, &next, hash);
        if !invited.is_empty() {
            let invite = self.collab_invite(&backing, &next.policy).await;
            for session in invited {
                let _ = self.place_composed(&session, "doc-collab", &invite).await;
            }
        }
        Ok(())
    }

    async fn place_composed(
        self: &Arc<Self>,
        session: &str,
        name: &str,
        text: &str,
    ) -> Result<(), Option<String>> {
        let delivery = Delivery::composed(&format!("{name}-{}", new_id()), text);
        let ctx = self.life.ctx();
        let attempt = self.place_delivery(ctx, session, &delivery).await;
        match attempt.stage {
            Stage::Placed => Ok(()),
            _ => Err(attempt.err.map(|err| err.to_string())),
        }
    }

    fn broadcast_doc_collab_changed(
        &self,
        profile_id: &str,
        backing: &DocBacking,
        collab: &Collab,
        hash: Option<String>,
    ) {
        let changed = DocCollabChangedMessage {
            path: backing.path(),
            host: wire_host(backing.host()),
            collab: wire(collab),
            hash,
            ..DocCollabChangedMessage::default()
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "only the trusted apps that show the document's profile get it"
        )]
        let clients = self.hub.clients();
        for client in clients {
            if client.is_trusted() && client.selected_profile() == profile_id {
                self.send_to_client(&client, &changed);
            }
        }
    }

    async fn collab_invite(self: &Arc<Self>, backing: &DocBacking, policy: &str) -> String {
        let location = match backing.host() {
            "" => backing.path(),
            host => {
                let machine = self.outpost_name(host).await;
                format!("{} (on {machine})", backing.path())
            }
        };
        format!(
            "Invited you to collaborate on {location} (edit policy: {policy}).\nUse `doc_edit` (optional `note` and `mode: \"suggest\"`), `doc_comment`, `doc_reply`, and `doc_threads` while Collab is active. Wait for directions or check `doc_threads` when ready."
        )
    }

    pub async fn doc_thread_act(self: Arc<Self>, from: From<Self>, msg: DocThreadActMessage) {
        let (client, profile_id) = (from.client, from.profile);
        let request_id = msg.request_id.clone();
        let acted = self.act_on_thread(&client, &profile_id, msg).await;
        let some = |text: String| (!text.is_empty()).then_some(text);
        let (ok, acted) = match acted {
            Ok(acted) => (true, acted),
            Err(acted) => (false, acted),
        };
        let answer = DocThreadActResultMessage {
            request_id,
            ok,
            delivered: acted.delivered.map(|delivered| delivered as i64),
            thread_id: some(acted.thread_id),
            sequenced: acted.sequenced.then_some(true),
            error: some(acted.error),
            ..DocThreadActResultMessage::default()
        };
        self.send_to_client(&client, &answer);
    }

    async fn act_on_thread(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        profile_id: &str,
        msg: DocThreadActMessage,
    ) -> Result<Acted, Acted> {
        let refused = |error: &str| Acted {
            error: error.to_owned(),
            ..Acted::default()
        };
        if !client.is_trusted() {
            return Err(refused(
                "document threads require the authenticated attn app client",
            ));
        }
        let live = &self.open_documents.live;
        let Some(doc) = live.hold_member_doc(client, &msg.doc, &msg.client) else {
            return Err(refused(NOT_OPENED));
        };
        let acted = self.act_on_thread_of(&doc, profile_id, msg).await;
        self.release_live_doc(&doc, Holder::Daemon).await;
        acted
    }

    async fn act_on_thread_of(
        self: &Arc<Self>,
        doc: &LiveDoc,
        profile_id: &str,
        msg: DocThreadActMessage,
    ) -> Result<Acted, Acted> {
        let refused = |error: String| Acted {
            error,
            ..Acted::default()
        };
        let send_now = msg.send_now.unwrap_or_default();
        let text = trimmed(msg.text.as_ref()).to_owned();
        let named = trimmed(msg.thread_id.as_ref()).to_owned();
        let message = ThreadMessage {
            id: new_id(),
            author: Author {
                kind: AuthorKind::User,
                ..Author::default()
            },
            text,
            created_at: self.clock.wall().into(),
            pending: send_now || msg.pending.unwrap_or(true),
        };
        let message_id = message.id.clone();
        let (member, profile) = (msg.client.clone(), profile_id.to_owned());
        let sequenced = |thread_id: String| Acted {
            thread_id,
            sequenced: true,
            ..Acted::default()
        };
        let (thread_id, sequence) = match msg.act.as_str() {
            "open" => {
                if message.text.is_empty() {
                    return Err(refused("a comment needs text".to_owned()));
                }
                let id = match named.is_empty() {
                    true => new_thread_id(),
                    false => named,
                };
                let thread = Thread {
                    id: id.clone(),
                    start: msg.start.unwrap_or_default(),
                    end: msg.end.unwrap_or_default(),
                    quote: msg.quote.unwrap_or_default(),
                    kind: match to_lower(trimmed(msg.kind.as_ref())).as_str() {
                        "question" => ThreadKind::Question,
                        _ => ThreadKind::Comment,
                    },
                    messages: vec![message],
                    ..Thread::default()
                };
                let opened = doc.call(move |actor| {
                    Box::pin(
                        async move { actor.open_thread(&member, &profile, msg.base, thread).await },
                    )
                });
                (id, opened.await)
            }
            "reply" => {
                if named.is_empty() || message.text.is_empty() {
                    return Err(refused("a reply needs a thread id and text".to_owned()));
                }
                let reply = Entry {
                    thread_id: named.clone(),
                    message: Some(message),
                    ..Entry::new(EntryKind::ThreadReply)
                };
                (named, sequence_as_member(doc, member, profile, reply).await)
            }
            "resolve" => {
                if named.is_empty() {
                    return Err(refused("thread id is required".to_owned()));
                }
                let resolve = Entry {
                    thread_id: named.clone(),
                    resolved: Some(msg.resolved.unwrap_or_default()),
                    ..Entry::new(EntryKind::ThreadResolve)
                };
                let resolved = sequence_as_member(doc, member, profile, resolve).await;
                return match resolved.unwrap_or_else(|| Err(CLOSED.to_owned())) {
                    Ok(()) => Ok(sequenced(named)),
                    Err(err) => Err(refused(err)),
                };
            }
            "publish" => {
                let asked = msg.thread_ids.unwrap_or_default();
                let published = self.publish_doc_threads(doc, member, profile, asked, Vec::new());
                let published = published.await.map_err(refused)?;
                return Ok(Acted {
                    sequenced: true,
                    delivered: Some(published.delivered),
                    error: published.warning,
                    ..Acted::default()
                });
            }
            other => {
                return Err(refused(format!(
                    "{} is not a document thread action",
                    quote(other)
                )));
            }
        };
        sequence
            .unwrap_or_else(|| Err(CLOSED.to_owned()))
            .map_err(refused)?;
        if !send_now {
            return Ok(sequenced(thread_id));
        }
        let (member, profile) = (msg.client, profile_id.to_owned());
        let (threads, messages) = (vec![thread_id.clone()], vec![message_id]);
        let published = self.publish_doc_threads(doc, member, profile, threads, messages);
        match published.await {
            Ok(published) => Ok(Acted {
                delivered: Some(published.delivered),
                error: published.warning,
                ..sequenced(thread_id)
            }),
            Err(error) => Err(Acted {
                error,
                ..sequenced(thread_id)
            }),
        }
    }

    async fn publish_doc_threads(
        self: &Arc<Self>,
        doc: &LiveDoc,
        member: String,
        profile_id: String,
        thread_ids: Vec<String>,
        asked: Vec<String>,
    ) -> Result<Published, String> {
        let (client_id, asked_threads) = (member.clone(), thread_ids.clone());
        let drafts = doc.call(move |actor| {
            Box::pin(
                async move { actor.take_drafts(&client_id, &profile_id, &asked_threads, &asked) },
            )
        });
        let drafts = drafts.await.ok_or(CLOSED)??;
        let message_ids = drafts.message_ids();
        let published = self.deliver_drafts(doc, member, thread_ids, drafts).await;
        doc.call(move |actor| {
            Box::pin(async move {
                for id in &message_ids {
                    actor.publishing.remove(id);
                }
            })
        })
        .await;
        published
    }

    async fn deliver_drafts(
        self: &Arc<Self>,
        doc: &LiveDoc,
        member: String,
        thread_ids: Vec<String>,
        drafts: Drafts,
    ) -> Result<Published, String> {
        let payload = self.doc_thread_batch(&drafts).await;
        let (mut delivered, mut last_error) = (0, None);
        for author in &drafts.collaborators {
            let now_in = match MemberKey::parse(&author.member) {
                Ok(member) => self.live_session_of(&Party::member(member)).await,
                Err(_) => None,
            };
            let session = now_in.as_deref().unwrap_or(&author.session_id);
            let Ok(owner) = self.store.session_profile_id(session).await else {
                continue;
            };
            if self
                .store
                .for_profile(&owner)
                .session(session)
                .await
                .is_none()
            {
                continue;
            }
            match self.place_composed(session, "doc-threads", &payload).await {
                Ok(()) => delivered += 1,
                Err(err) => last_error = err.or(last_error),
            }
        }
        if delivered == 0 {
            return Err(last_error.unwrap_or_else(|| {
                "no invited collaborator session is available to receive drafts".to_owned()
            }));
        }
        let publish = Entry {
            thread_ids,
            message_ids: drafts.message_ids(),
            ..Entry::new(EntryKind::ThreadsPublish)
        };
        let sequenced =
            doc.call(move |actor| Box::pin(async move { actor.sequence(publish, &member).await }));
        sequenced.await.ok_or(CLOSED)??;
        let asked = drafts.collaborators.len();
        let mut warning = String::new();
        if delivered < asked {
            warning = format!("delivered to {delivered} of {asked} collaborators");
            if let Some(err) = last_error {
                let _ = write!(warning, ": {err}");
            }
        }
        Ok(Published { delivered, warning })
    }

    async fn doc_thread_batch(self: &Arc<Self>, drafts: &Drafts) -> String {
        let backing = &drafts.backing;
        let mut out = format!("Markdown Annotations\n\nFile: {}\n", backing.path());
        if !backing.host().is_empty() {
            let machine = self.outpost_name(backing.host()).await;
            let _ = writeln!(out, "Machine: {machine}");
        }
        for (i, thread) in drafts.threads.iter().enumerate() {
            let _ = write!(out, "\n{}. [{}] ", i + 1, thread.id);
            match (thread.quote.as_str(), thread.orphan) {
                ("", _) => out.push_str("Overall note"),
                (quoted, true) => {
                    let _ = write!(out, "Unanchored quote: {}", quote(quoted));
                }
                (quoted, false) => {
                    let _ = write!(out, "Quote: {}", quote(quoted));
                }
            }
            for message in &thread.messages {
                out.push_str("\n   - ");
                out.push_str(&message.text.replace('\n', "\n     "));
            }
            out.push('\n');
        }
        out.push_str("\nReply inline with `doc_reply` using the `[thread_id]` above, or propose edits with `doc_edit`.");
        out
    }

    pub fn refuse_doc_collab_set(
        &self,
        client: &Arc<WsClient>,
        m: &DocCollabSetMessage,
        refusal: &Refusal,
    ) {
        let answer = DocCollabResultMessage {
            request_id: m.request_id.clone(),
            path: m.path.clone(),
            host: wire_host(m.host.as_deref().unwrap_or_default()),
            error: Some(refusal.reason().to_owned()),
            ..DocCollabResultMessage::default()
        };
        self.send_to_client(client, &answer);
    }
}

async fn sequence_as_member(
    doc: &LiveDoc,
    member: String,
    profile_id: String,
    entry: Entry,
) -> Option<Result<(), String>> {
    doc.call(move |actor| {
        Box::pin(async move {
            actor.check_thread_client(&member, &profile_id)?;
            actor.sequence(entry, &member).await
        })
    })
    .await
}
