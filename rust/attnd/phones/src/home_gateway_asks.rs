//! The asks that a phone shows, and what it answers.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_asks::ask;
use attn_documents::livedoc::Time;
use attn_foundation::command::HandlerError;
use attn_links::homegateway::*;
use attn_network::cloudlink::MAX_MESSAGE_BYTES;
use attn_protocol::{Ask, AskAnswer, AskAnswerArtifact, AskAnswerMessage, AskQuestion, Attachment};
use attn_rt::files;
use attn_rt::files::Fs;
use attn_rt::golang::parse_rfc3339;
use attn_rt::golang::text::os_error;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;

use crate::home_gateway::{ASK_CONDITIONAL_API, BOT_DETAILS_API, BOTS_API, Sent};
use crate::prelude::*;
use attnd_base::asks::ASK_GONE;
use attnd_base::phones::home_gateway_commands::{
    ask_answer_unread, ask_dismiss_unread, ask_image_unread, ask_seed_mentions_unread, frame_of,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

/// Keeps a chunk's base64 (54,616 bytes) and its fields inside one Home Gateway message.
pub const IMAGE_CHUNK_BYTES: usize = 40 << 10;

/// Keeps the stand-in for an ask too large for a frame within a few KiB, whatever escaping its subject needs.
const TOO_LARGE_SUBJECT_CHARS: usize = 200;

pub fn register(f: &mut Features) {
    f.gateway(
        "ask_answer",
        ask_answer_unread,
        |d, conn, asked| async move { d.home_gateway_answer_ask(&conn, asked).await },
    );
    f.gateway(
        "ask_dismiss",
        ask_dismiss_unread,
        |d, conn, asked| async move { d.home_gateway_dismiss_ask(&conn, asked).await },
    );
    f.gateway("ask_image", ask_image_unread, |d, conn, asked| async move {
        d.home_gateway_ask_image(&conn, asked).await
    });
    f.gateway(
        "ask_seed_mentions",
        ask_seed_mentions_unread,
        |d, conn, asked| async move { d.home_gateway_ask_seed_mentions(&conn, asked).await },
    );
}

/// A stored time as it goes to a phone. One that does not read is the zero time.
pub fn gateway_time(text: &str) -> Time {
    parse_rfc3339(text).map(Into::into).unwrap_or_default()
}

fn ask_frame(
    wire: Ask,
    machines: &HashMap<String, String>,
    bot: Option<String>,
    routine: Option<String>,
    api: i64,
) -> Result<Vec<u8>, String> {
    let of = |ask| {
        frame_of(&HomeGatewayAskEvent {
            ask,
            ..HomeGatewayAskEvent::new()
        })
    };
    let ask = HomeGatewayAsk {
        bot,
        routine,
        ..gateway_ask(wire, machines, api)
    };
    let frame = of(ask.clone())?;
    match frame.len() <= MAX_MESSAGE_BYTES {
        true => Ok(frame),
        false => of(too_large_ask(ask, frame.len())),
    }
}

fn too_large_ask(full: HomeGatewayAsk, size: usize) -> HomeGatewayAsk {
    let mut subject = full.subject;
    if subject.chars().count() > TOO_LARGE_SUBJECT_CHARS {
        subject = subject.chars().take(TOO_LARGE_SUBJECT_CHARS - 1).collect();
        subject.push('…');
    }
    HomeGatewayAsk {
        id: full.id,
        session_id: full.session_id,
        subject,
        created_at: full.created_at,
        seed_slug: full.seed_slug,
        crew_member: full.crew_member,
        stranded: full.stranded,
        bot: full.bot,
        routine: full.routine,
        too_large_bytes: Some(size as i64),
        max_frame_bytes: Some(MAX_MESSAGE_BYTES as i64),
        reply: full.reply.map(|reply| HomeGatewayAskReply {
            answered_at: reply.answered_at,
            dismissed: reply.dismissed,
            ..HomeGatewayAskReply::default()
        }),
        ..HomeGatewayAsk::default()
    }
}

fn gateway_ask(wire: Ask, machines: &HashMap<String, String>, api: i64) -> HomeGatewayAsk {
    let machine = |host: Option<&str>| {
        let name = machines.get(host.unwrap_or_default());
        name.cloned().unwrap_or_default()
    };
    let (mut files, mut commands) = (Vec::new(), Vec::new());
    for reference in wire.references.iter().flatten() {
        let placed = HomeGatewayAskFile {
            text: reference.text.clone(),
            machine: machine(reference.host.as_deref()),
            path: reference.path.clone(),
        };
        match &reference.kind[..] {
            "file" => files.push(placed),
            "command" => commands.push(placed),
            _ => {}
        }
    }
    let command_blocks = command_blocks(&wire, machines);
    let runs_at = HomeGatewayAskPlace {
        machine: machine(wire.host.as_deref()),
        path: wire
            .cwd
            .filter(|cwd| !cwd.is_empty())
            .unwrap_or(wire.base_dir),
    };
    let parts = wire.parts.into_iter().map(|part| HomeGatewayAskPart {
        markdown: part.markdown,
        question: part
            .question
            .map(|question| gateway_question(question, api)),
        amended_at: part.amended_at.as_deref().map(gateway_time),
    });
    HomeGatewayAsk {
        id: wire.id,
        session_id: wire.session_id.to_string(),
        subject: wire.subject,
        parts: parts.collect(),
        created_at: gateway_time(&wire.created_at),
        seed_slug: wire.seed_slug,
        seed_title: wire.seed_title,
        crew_member: wire.crew_member,
        stranded: wire.stranded,
        re: wire.re.map(|re| HomeGatewayAskThread {
            ask_id: re.ask_id,
            subject: re.subject,
            answer: re.answer,
            answered_at: re.answered_at.as_deref().map(gateway_time),
            answered_by: re.answered_by,
        }),
        files,
        commands,
        runs_at: Some(runs_at),
        command_blocks,
        reply: wire.reply.map(|reply| {
            let files = reply.attachments.unwrap_or_default();
            HomeGatewayAskReply {
                answers: gateway_answers(reply.answers, &files),
                note: reply.note,
                answered_at: gateway_time(&reply.answered_at),
                dismissed: reply.dismissed,
                attachment_names: files.into_iter().map(|file| file.name).collect(),
            }
        }),
        ..HomeGatewayAsk::default()
    }
}

fn gateway_question(question: AskQuestion, api: i64) -> HomeGatewayAskQuestion {
    let conditions = question.when.unwrap_or_default();
    if api < ASK_CONDITIONAL_API && !conditions.is_empty() {
        return HomeGatewayAskQuestion {
            key: question.key,
            kind: HOME_GATEWAY_ASK_QUESTION_KIND_UNKNOWN.into(),
            prompt: question.prompt,
            context: question.context,
            ..HomeGatewayAskQuestion::default()
        };
    }
    let choices = question
        .choices
        .into_iter()
        .map(|choice| HomeGatewayAskChoice {
            label: choice.label,
            description: choice.description,
        });
    let when = conditions.into_iter().map(|of| HomeGatewayAskWhen {
        key: of.key,
        op: of.op,
        value: of.value,
    });
    let number = question.number.filter(|_| api >= ASK_CONDITIONAL_API);
    HomeGatewayAskQuestion {
        key: question.key,
        kind: question.kind,
        prompt: question.prompt,
        context: question.context,
        choices: choices.collect(),
        recommended: question.recommended,
        default: question.default.map(|of| HomeGatewayAskDefault {
            due_at: gateway_time(&of.due_at),
            choice: of.choice,
        }),
        when: when.collect(),
        number: number.map(|of| HomeGatewayAskNumberSpec {
            integer: of.integer,
            min: of.min,
            max: of.max,
        }),
    }
}

fn gateway_answers(answers: Vec<AskAnswer>, files: &[Attachment]) -> Vec<HomeGatewayAskAnswer> {
    let (mut on_question, _) = ask::files_by_question(&answers, files);
    let shown = answers.into_iter().map(|answer| {
        let files = on_question.remove(&answer.key).unwrap_or_default();
        HomeGatewayAskAnswer {
            key: answer.key,
            picked: answer.picked,
            other: answer.other,
            text: answer.text,
            condition: answer.condition,
            attachment_names: files.into_iter().map(|file| file.name).collect(),
            ..HomeGatewayAskAnswer::default()
        }
    });
    shown.collect()
}

fn command_blocks(
    wire: &Ask,
    machines: &HashMap<String, String>,
) -> Vec<HomeGatewayAskCommandBlock> {
    let commands = wire.commands.as_deref().unwrap_or_default();
    if commands.is_empty() {
        return Vec::new();
    }
    let places = ask::commands(wire);
    if places.len() != commands.len() {
        return Vec::new();
    }
    let blocks = commands.iter().zip(places).map(|(command, place)| {
        let runs = command
            .runs
            .iter()
            .flatten()
            .map(|run| HomeGatewayAskCommandRun {
                run: run.run,
                machine: run.machine.clone(),
                state: run.state.clone(),
                exit_code: run.exit_code,
                duration_ms: run.duration_ms,
                why: run.why.clone(),
            });
        HomeGatewayAskCommandBlock {
            index: command.index,
            machine: machines.get(&place.host).cloned().unwrap_or_default(),
            path: place.folder,
            shell: command.shell.clone(),
            tail: command.tail,
            file: command.file.clone(),
            runs: runs.collect(),
        }
    });
    blocks.collect()
}

/// A part of a picture, and the size of the whole.
pub fn image_chunk(
    fs: &Fs,
    file: &Path,
    name: &str,
    offset: i64,
) -> Result<(Vec<u8>, i64), String> {
    let failed = |what: &str, err: &std::io::Error| {
        let path = file.display();
        format!("{what} {path}: {}", os_error(err))
    };
    let size = fs.metadata(file).map_err(|err| failed("stat", &err))?.len();
    let Some(from) = u64::try_from(offset).ok().filter(|from| *from <= size) else {
        return Err(format!(
            "offset {offset} is outside {name}, which holds {size} bytes"
        ));
    };
    let mut chunk = Vec::new();
    let mut opened = fs
        .open(OpenOptions::new().read(true), file)
        .map_err(|err| failed("open", &err))?;
    opened
        .seek(SeekFrom::Start(from))
        .and_then(|_| {
            opened
                .take(IMAGE_CHUNK_BYTES as u64)
                .read_to_end(&mut chunk)
        })
        .map_err(|err| failed("read", &err))?;
    Ok((chunk, size as i64))
}

/// The error of a refused answer, and whether the ask is gone.
fn refused(err: &impl ToString) -> (Option<String>, Option<bool>) {
    let why = err.to_string();
    let gone = (why == ASK_GONE).then_some(true);
    (Some(why), gone)
}

#[methods]
impl Daemon {
    pub async fn home_gateway_send_asks(
        &self,
        conn: &PhoneConn,
        sent: &mut Sent,
    ) -> Result<(), String> {
        let names = self.machine_names_by_host().await;
        let (mut ids, mut frames) = (Vec::new(), HashMap::new());
        for shown in self.shown_asks().await {
            if !shown.shown_in(&conn.phone.profile_id) || shown.stored.is_kept_from_user() {
                continue;
            }
            let id = shown.wire.id.clone();
            let asker = &shown.stored.session_id;
            let bot = match conn.api() >= BOTS_API {
                true => self.bot_that_asks(asker).await,
                false => None,
            };
            let routine = match bot.is_some() && conn.api() >= BOT_DETAILS_API {
                true => self.routine_chat_of_session(asker).await,
                false => None,
            };
            let routine = routine.map(|chat| chat.name);
            let frame = ask_frame(shown.wire, &names, bot, routine, conn.api())?;
            frames.insert(id.clone(), frame);
            ids.push(id);
        }
        let mut changed = sent.ask_ids.as_ref() != Some(&ids);
        for id in &ids {
            if sent.asks.get(id) != frames.get(id) {
                conn.send_frame(&frames[id]).await?;
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        conn.send(&HomeGatewayAsks {
            ids: ids.clone(),
            ..HomeGatewayAsks::new()
        })
        .await?;
        (sent.asks, sent.ask_ids) = (frames, Some(ids));
        Ok(())
    }

    /// The bot that brought the ask to the user: the one that runs in the asker's chat, or whose worker the asker is.
    async fn bot_that_asks(&self, asker: &str) -> Option<String> {
        if !self.bots_on() {
            return None;
        }
        let bot = match self.bot_running(asker).await {
            Some(bot) => Some(bot),
            None => self.bot_of_worker(asker).await,
        };
        bot.map(|bot| bot.id)
    }

    async fn home_gateway_answer_ask(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayAskAnswerCommand,
    ) -> Result<(), String> {
        let artifact = |seen: HomeGatewayAskAnswerArtifact| AskAnswerArtifact {
            artifact_id: seen.artifact_id,
            version: seen.version,
        };
        let answers = asked.answers.into_iter().map(|answer| AskAnswer {
            key: answer.key,
            picked: answer.picked,
            other: answer.other,
            text: answer.text,
            condition: answer.condition,
            attachments: Some(answer.attachments).filter(|files| !files.is_empty()),
            artifact: answer.artifact.map(artifact),
        });
        let message = AskAnswerMessage {
            ask_id: asked.ask_id.clone(),
            answers: answers.collect(),
            note: asked.note,
            to_chief: asked.to_chief,
            artifacts_seen: Some(asked.artifacts_seen.into_iter().map(artifact).collect()),
            attachments: Some(asked.attachments).filter(|files| !files.is_empty()),
            ..AskAnswerMessage::new()
        };
        let mut result = HomeGatewayAskAnswerResult {
            request_id: asked.request_id,
            ask_id: asked.ask_id,
            ..HomeGatewayAskAnswerResult::new()
        };
        if let Err(err) = self
            .answer_ask(&message, &conn.phone.profile_id, None)
            .await
        {
            self.logf(&format!(
                "asks: answer to {} from the phone refused: {err}",
                result.ask_id
            ));
            (result.error, result.gone) = refused(&err);
        }
        conn.send(&result).await
    }

    async fn home_gateway_dismiss_ask(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayAskDismissCommand,
    ) -> Result<(), String> {
        let mut result = HomeGatewayAskDismissResult {
            request_id: asked.request_id,
            ask_id: asked.ask_id,
            ..HomeGatewayAskDismissResult::new()
        };
        let dismissed = self.dismiss_ask(&result.ask_id, &conn.phone.profile_id);
        if let Err(err) = dismissed.await {
            self.logf(&format!(
                "asks: dismissing {} from the phone refused: {err}",
                result.ask_id
            ));
            (result.error, result.gone) = refused(&err);
        }
        conn.send(&result).await
    }

    async fn home_gateway_ask_seed_mentions(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayAskSeedMentions,
    ) -> Result<(), String> {
        let mut result = HomeGatewayAskSeedMentionsResult {
            request_id: asked.request_id,
            ..HomeGatewayAskSeedMentionsResult::new()
        };
        let mentions = self.ask_seed_mentions(&asked.ask_id, &conn.phone.profile_id);
        match mentions.await {
            Err(err) => result.error = Some(err.to_string()),
            Ok(mentions) => {
                let mentions = mentions.into_iter().map(|of| HomeGatewaySeedMention {
                    text: of.text,
                    seed_id: of.seed_id,
                });
                result.mentions = mentions.collect();
            }
        }
        let frame = frame_of(&result)?;
        if frame.len() > MAX_MESSAGE_BYTES {
            let needed = frame.len();
            result.mentions = Vec::new();
            result.error = Some(format!(
                "Seed mentions need {needed} bytes; the phone message limit is {MAX_MESSAGE_BYTES} bytes"
            ));
            return conn.send(&result).await;
        }
        conn.send_frame(&frame).await
    }

    async fn home_gateway_ask_image(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayAskImage,
    ) -> Result<(), String> {
        let (request_id, offset) = (asked.request_id, asked.offset);
        let read = async {
            let (mime_type, file) = self
                .home_gateway_ask_image_file(conn, asked.ask_id.trim(), &asked.src)
                .await?;
            let src = asked.src.clone();
            let read = files::run(move |fs| image_chunk(fs, &file, &src, offset));
            let (chunk, size) = read.await?;
            Ok::<_, HandlerError>((mime_type, chunk, size))
        };
        match read.await {
            Ok((mime_type, chunk, size)) => {
                conn.send(&HomeGatewayAskImageChunk {
                    request_id,
                    offset,
                    size,
                    mime_type: mime_type.into(),
                    data_base64: BASE64_STANDARD.encode(chunk),
                    ..HomeGatewayAskImageChunk::new()
                })
                .await
            }
            Err(err) => {
                conn.send(&HomeGatewayAskImageError {
                    request_id,
                    message: err.to_string(),
                    ..HomeGatewayAskImageError::new()
                })
                .await
            }
        }
    }

    async fn home_gateway_ask_image_file(
        &self,
        conn: &PhoneConn,
        ask: &str,
        src: &str,
    ) -> Result<(&'static str, PathBuf), HandlerError> {
        let stored = self.ask_shown_to(ask, &conn.phone.profile_id).await?;
        let image = ask::resolve_image(&stored.base_dir, src).ok_or_else(|| {
            format!("{src} is not a local image with one of the extensions an ask shows")
        })?;
        self.ask_image_copy(&stored.id, &image).await
    }
}
