//! Opens an ask, and adds to one that is open.

use std::io;
use std::sync::Arc;

use attn_asks::ask;
use attn_asks::ask::Place;
use attn_documents::bot::Bot;
use attn_foundation::command;
use attn_foundation::command::{CommandError, RefusalCode};
use attn_foundation::protocol::RefusedError;
use attn_foundation::setting::ASKS_ENABLED;
use attn_foundation::who::Address;
use attn_garden::inbox::Message;
use attn_protocol::go_values::ASK_MAX_MARKDOWN_BYTES;
use attn_protocol::{
    AskAmendMessage, AskOpenMessage, AskThread, ProfileErrorCode, Response, Session, SessionID,
};
use attn_rt::bus::Event;
use attn_rt::golang::rfc3339_nano;
use attn_rt::pausepoint;
use attn_rt::receive::{Recovery, within_profile};
use attn_store::{Ask, AskAmendment, Kind};
use uuid::Uuid;

use crate::ask_images::parse_ask_images;
use crate::prelude::*;
use crate::reach::Reach;
use attnd_base::asks::ASK_GONE;
use attnd_base::daemon::facts::{ASK_AMENDED, ASK_OPENED};
use attnd_base::pausepoints::ASK_AMENDMENT_IMAGES_WRITTEN;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.socket(
        |d: Arc<Daemon>, _, m: AskOpenMessage| async move {
            answer(d.ask_open(m).await, |opened, response| {
                response.ask_open_result = Some(opened);
            })
        },
        within_profile(|d: &Daemon, profile, m: &AskOpenMessage| {
            Box::pin(async move {
                d.require_session_in_profile(profile, m.session_id.as_str())
                    .await?;
                d.require_seed_ref_in_profile(profile, m.seed_id.as_deref(), false)
                    .await
            })
        }),
        Recovery::Served,
    );
    f.commands.socket(
        |d: Arc<Daemon>, _, m: AskAmendMessage| async move {
            answer(d.ask_amend(m).await, |amended, response| {
                response.ask_amend_result = Some(amended);
            })
        },
        within_profile(|d: &Daemon, profile, m: &AskAmendMessage| {
            Box::pin(async move {
                d.require_session_in_profile(profile, m.session_id.as_str())
                    .await?;
                d.require_ask_in_profile(profile, &m.ask_id).await
            })
        }),
        Recovery::Served,
    );
}

fn answer(
    asked: Result<attn_protocol::Ask, CommandError>,
    put: impl FnOnce(attn_protocol::Ask, &mut Response),
) -> Response {
    match asked {
        Ok(ask) => {
            let mut response = Response {
                ok: true,
                ..Response::default()
            };
            put(ask, &mut response);
            response
        }
        Err(err) => command::refused(err.to_refusal()),
    }
}

pub(super) fn refused<T>(reason: RefusalCode, text: impl Into<String>) -> Result<T, CommandError> {
    Err(RefusedError::new(reason.as_str(), text).into())
}

pub(super) fn session_not_live(session: &str) -> CommandError {
    CommandError::internal(
        "",
        io::Error::other(format!(
            "session {} is not live in attn",
            attn_rt::golang::quote(session)
        )),
    )
}

#[methods]
impl Daemon {
    pub async fn launched_with_asks(&self, session: &str) -> bool {
        match self.store.launch_intent(session).await {
            Some(intent) => intent.asks,
            None => self.is_on(&ASKS_ENABLED),
        }
    }

    async fn asking_session(&self, id: &str) -> Result<Session, CommandError> {
        let profile = self.store.session_profile_id(id).await;
        let session = match profile {
            Ok(profile) if !id.is_empty() => {
                self.store.for_profile(profile.as_str()).session(id).await
            }
            _ => None,
        };
        let session = session.ok_or_else(|| session_not_live(id))?;
        if !self.launched_with_asks(id).await {
            return refused(
                RefusalCode::WrongState,
                "asks are off for this session because it launched without them; ask in the conversation instead, and run `{attn turn open}` if a notification started your run",
            );
        }
        Ok(session)
    }

    pub(super) async fn ask_open(
        self: &Arc<Self>,
        m: AskOpenMessage,
    ) -> Result<attn_protocol::Ask, CommandError> {
        let session = self.asking_session(m.session_id.as_str().trim()).await?;
        let opened_at = self.clock.wall();
        let parts = ask::parse(&m.markdown, opened_at).map_err(CommandError::usage)?;
        let images = parse_ask_images(m.images.as_deref().unwrap_or_default())?;
        let to = self
            .ask_address_of(&session, m.seed_id.as_deref().unwrap_or_default().trim())
            .await?;
        if let Some(member) = to.as_member()
            && let Ok(member) = self.crew_member(member.as_str()).await
            && member.retired
        {
            return refused(
                RefusalCode::WrongState,
                "you are retired, so the user takes no new asks from you; file your letter with `{attn handoff}`",
            );
        }
        let earlier = m.re.as_deref().unwrap_or_default().trim();
        let re = self.ask_thread(session.id.as_str(), earlier).await?;
        let host = self.store.stored_host(session.host.as_deref());
        let given = m.subject.as_deref().unwrap_or_default();
        let subject = ask::subject(given, &parts);
        let written_subject = match given.trim() {
            "" => "",
            _ => &subject,
        };
        let place = Place {
            host: &host,
            base_dir: &m.base_dir,
        };
        let references = self
            .ask_references(written_subject, &m.markdown, place, &m.base_dir, "")
            .await?;
        let awaits_answer = ask::awaits_answer(&parts);
        let works_for = self.bot_of_worker(session.id.as_str()).await;
        let works_for = works_for.filter(|_| self.bots_on());
        let stored = Ask {
            id: ask::new_id(),
            session_id: session.id.clone(),
            to: to.clone(),
            subject,
            markdown: m.markdown,
            base_dir: m.base_dir,
            host,
            cwd: session.directory,
            created_at: rfc3339_nano(opened_at),
            re,
            amendments: Vec::new(),
            references,
            reply: None,
            bot: works_for
                .as_ref()
                .map(|bot| bot.id.clone())
                .unwrap_or_default(),
            passed_at: String::new(),
        };
        let opened = self.describe_ask(stored, parts).await?;
        if let Some(bot) = works_for.as_ref().filter(|_| !awaits_answer) {
            self.tell_bot(
                bot,
                session.id.as_str(),
                given.trim(),
                &opened.stored.markdown,
            )
            .await?;
            return Ok(opened.wire);
        }
        let id = opened.stored.id.clone();
        self.write_ask_images(&id, images).await.map_err(|err| {
            CommandError::internal("keep the ask's images", io::Error::other(err))
        })?;
        let fact = Event::new(ASK_OPENED, &id);
        let due_at = ask::default_due_at(&opened.wire.parts).filter(|_| works_for.is_none());
        if let Err(err) = self.store.add_ask(opened.stored, due_at, vec![fact]).await {
            self.forget_ask_images(&[id]).await;
            return Err(match err.kind() {
                Kind::AskerGone => session_not_live(session.id.as_str()),
                Kind::AskSeedClosed => {
                    let seed = to.as_tender_of().unwrap_or_default();
                    CommandError::internal(
                        "",
                        io::Error::other(format!(
                            "{seed} closed before the ask was saved; ask again"
                        )),
                    )
                }
                _ => CommandError::internal("save ask", err),
            });
        }
        self.announce_committed().await;
        if let Some(bot) = works_for {
            self.settle_worker_questions(&bot.id);
        } else if awaits_answer && let Some(bot) = self.bot_running(session.id.as_str()).await {
            self.place_bot_question(&bot, &opened.wire).await;
        }
        Ok(opened.wire)
    }

    /// Brings what a worker tells the user to the chat above it, as the worker's message.
    async fn tell_bot(
        &self,
        bot: &Bot,
        worker: &str,
        subject: &str,
        markdown: &str,
    ) -> Result<(), CommandError> {
        let before_save = self.clock.now();
        let said = [subject, markdown]
            .into_iter()
            .filter(|part| !part.is_empty());
        let message = Message {
            id: Uuid::new_v4().to_string(),
            sender: Some(self.party_of_session(worker).await.actor()),
            body: said.collect::<Vec<_>>().join("\n\n"),
            created_at: rfc3339_nano(self.clock.wall()),
            ..Message::default()
        };
        let above = self.chat_above_worker(worker).await;
        let chat = above.unwrap_or_else(|| SessionID::new(&bot.session_id));
        let (to, item) = (
            self.inbox_address_of(chat.as_str()).await,
            message.id.clone(),
        );
        self.store
            .put_peer_message(message, &to)
            .await
            .map_err(|err| CommandError::internal("deliver tell to bot", err))?;
        self.deliver_saved_inbox(&to, &item, before_save).await;
        Ok(())
    }

    async fn ask_thread(
        &self,
        session: &str,
        earlier: &str,
    ) -> Result<Option<AskThread>, CommandError> {
        if earlier.is_empty() {
            return Ok(None);
        }
        let not_reached = || {
            refused(
                RefusalCode::InvalidInput,
                format!(
                    "{earlier} is not an ask of this session or of an agent it oversees, so a new ask cannot follow it; ask without naming an earlier ask"
                ),
            )
        };
        let profile = self.store.session_profile_id(session).await;
        let profile = profile.map_err(|_| session_not_live(session))?;
        let stored = match self
            .store
            .for_profile(profile.as_str())
            .get_ask(earlier)
            .await
        {
            Err(err) if err.is(Kind::AskGone) => {
                return Ok(Some(AskThread {
                    ask_id: earlier.into(),
                    ..AskThread::default()
                }));
            }
            Err(err) if err.is(Kind::Profile(ProfileErrorCode::CrossProfile)) => {
                return not_reached();
            }
            Err(err) => return Err(CommandError::internal("read earlier ask", err)),
            Ok(stored) => stored,
        };
        let earlier = self.read_ask(stored).await?;
        let held = self.asks_held_by(session).await;
        if self.ask_reach(session, &held, &earlier).await == Reach::None {
            return not_reached();
        }
        let mut thread = AskThread {
            ask_id: earlier.stored.id,
            subject: Some(earlier.stored.subject),
            ..AskThread::default()
        };
        if let Some(reply) = &earlier.wire.reply
            && reply.dismissed != Some(true)
        {
            let answered = ask::answered(&earlier.wire).map_err(|err| {
                CommandError::internal("format earlier answer", io::Error::other(err))
            })?;
            thread.answer = Some(answered);
            thread.answered_at = Some(reply.answered_at.clone());
            thread.answered_by = reply.answered_by.clone();
        }
        Ok(Some(thread))
    }

    /// Where the answer goes: to the tender of the seed that the session names or was dispatched on, or to the session.
    async fn ask_address_of(
        &self,
        session: &Session,
        named: &str,
    ) -> Result<Address, CommandError> {
        let profile = &session.profile_id;
        if named.is_empty() {
            if let Some(stake) = self.dispatch_crown(session.id.as_str()).await {
                let to = Address::tender_of(stake);
                if self.holds_inbox(session.id.as_str(), &to).await {
                    return Ok(to);
                }
            }
            return Ok(self.inbox_address_of(session.id.as_str()).await);
        }
        let id = self.resolve_seed_ref(named, profile.as_str()).await?;
        let (seed, _) = self.read_seed(&id).await?;
        let to = Address::tender_of(&seed.id);
        if seed.profile_id != profile.as_str() {
            self.require_seed_in_profile(&seed.id, profile.as_str(), false)
                .await?;
            return Ok(to);
        }
        if self.holds_inbox(session.id.as_str(), &to).await {
            return Ok(to);
        }
        let id = &seed.id;
        match &seed.tender {
            Some(tender) => {
                let tender = self.party_name(tender).await;
                Err(CommandError::internal(
                    "",
                    io::Error::other(format!(
                        "{id} is being tended by {tender}, and an ask is about a seed you tend; ask without naming a seed"
                    )),
                ))
            }
            None => refused(
                RefusalCode::WrongState,
                format!(
                    "nobody is tending {id}, and an ask is about a seed you tend; tend it first ({{attn seed tend {id}}}), or ask without naming a seed"
                ),
            ),
        }
    }

    pub(super) async fn ask_amend(
        self: &Arc<Self>,
        m: AskAmendMessage,
    ) -> Result<attn_protocol::Ask, CommandError> {
        let (shown, _) = self
            .reachable_open_ask(m.session_id.as_str().trim(), &m.ask_id)
            .await?;
        let asked = shown.stored;
        let id = &asked.id;
        if m.markdown.trim().is_empty() {
            return refused(
                RefusalCode::InvalidInput,
                "the amendment has no markdown; write what changed",
            );
        }
        let parts = ask::parse(&m.markdown, self.clock.wall()).map_err(CommandError::usage)?;
        if ask::awaits_answer(&parts) {
            return refused(
                RefusalCode::InvalidInput,
                format!(
                    "an amendment adds markdown and cannot hold a question block, so {id} keeps the questions the user is answering; to ask something new, open another ask with `{{attn ask}}`"
                ),
            );
        }
        if ask::image_paths(&parts, &m.base_dir) != ask::image_paths(&parts, &asked.base_dir) {
            return refused(
                RefusalCode::InvalidInput,
                format!(
                    "the user's view resolves the ask's images against {}, where {id} was opened; name each image of the amendment by its absolute path",
                    asked.base_dir
                ),
            );
        }
        let amendments = asked.amendments.iter();
        let amended: usize = amendments.map(|amended| amended.markdown.len()).sum();
        let held = asked.markdown.len() + amended;
        if held + m.markdown.len() > ASK_MAX_MARKDOWN_BYTES as usize {
            return refused(
                RefusalCode::InvalidInput,
                format!(
                    "an ask holds at most {} KiB of markdown, its amendments included; {id} holds {held} bytes, and this amendment adds {}. Close it and open another ask",
                    ASK_MAX_MARKDOWN_BYTES >> 10,
                    m.markdown.len()
                ),
            );
        }
        let place = Place {
            host: &asked.host,
            base_dir: &asked.base_dir,
        };
        let references = self
            .ask_references("", &m.markdown, place, &m.base_dir, id)
            .await?;
        let images = parse_ask_images(m.images.as_deref().unwrap_or_default())?;
        let added = (self.add_ask_images(id, images).await?).map_err(|err| {
            CommandError::internal("keep the amendment's images", io::Error::other(err))
        })?;
        pausepoint::at(ASK_AMENDMENT_IMAGES_WRITTEN).await;
        let store = self.store.for_profile(&shown.profile);
        let amendment = AskAmendment {
            markdown: m.markdown,
            amended_at: self.clock.wall(),
            references,
        };
        let fact = Event::new(ASK_AMENDED, id);
        match store.amend_ask(id, amendment, vec![fact]).await {
            Err(err) if err.is(Kind::AskNotOpen) => {
                if let Err(err) = self.remove_added_ask_images(id, added).await {
                    self.logf(&format!(
                        "asks: removing the images of an amendment that {id} no longer takes: {err}"
                    ));
                }
                return Err(CommandError::internal("", io::Error::other(ASK_GONE)));
            }
            Err(err) => return Err(CommandError::internal("amend ask", err)),
            Ok(_) => {}
        }
        self.announce_committed().await;
        let stored = store
            .get_ask(id)
            .await
            .map_err(|err| CommandError::internal("read amended ask", err))?;
        let amended = self.read_ask(stored).await?;
        Ok(amended.wire)
    }
}
