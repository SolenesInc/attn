use std::sync::Arc;

use attn_asks::ask;
use attn_foundation::command::{
    AskAmendArgs, AskAnswerArgs, AskArgs, AskCloseArgs, AskListArgs, AskShowArgs, CODE_NOT_ALLOWED,
    Caller, HandlerError, Refusal, TellArgs, Then, refuse, usage,
};
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::Actor;
use attn_protocol::go_values::{ASK_MAX_IMAGE_BYTES, REFUSAL_WRONG_STATE};
use attn_protocol::{
    AskAmendMessage, AskAnswer, AskAnswerCommandResult, AskAnswerMessage, AskImage, AskOpenMessage,
    AskPart, Response, SessionID,
};
use attn_rt::files::Fs;
use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, files};
use base64::prelude::{BASE64_STANDARD, Engine};
use serde::Serialize;

use crate::prelude::*;
use attnd_base::asks::ASK_GONE;
use attnd_base::asks::answering::{AnswerError, Answerer};
use attnd_base::asks::reading::some_text;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy(
        "ask",
        |d: Arc<Daemon>, ctx, caller, args: AskArgs| async move {
            d.run_ask(&ctx, &caller, args, refuse_without_questions)
                .await
        },
    );
    f.catalog_legacy(
        "tell",
        |d: Arc<Daemon>, ctx, caller, args: TellArgs| async move {
            let args = AskArgs {
                markdown: args.markdown,
                subject: args.subject,
                seed: args.seed,
                re: args.re,
                base_dir: args.base_dir,
            };
            d.run_ask(&ctx, &caller, args, refuse_questions).await
        },
    );
    f.catalog_legacy(
        "ask list",
        |d: Arc<Daemon>, _, caller: Caller, _: AskListArgs| async move {
            Then::answer(&match caller.client {
                Some(_) => d.ask_list_in(&caller.profile).await?,
                None => d.ask_list(&caller.session).await?,
            })
        },
    );
    f.catalog_legacy(
        "ask show",
        |d: Arc<Daemon>, _, caller: Caller, args: AskShowArgs| async move {
            Then::answer(&match caller.client {
                Some(_) => d.ask_show_in(&caller.profile, &args.ask).await?,
                None => d.ask_show(&caller.session, &args.ask).await?,
            })
        },
    );
    f.catalog_legacy(
        "ask amend",
        |d: Arc<Daemon>, ctx, caller, args: AskAmendArgs| async move {
            d.run_ask_amend(&ctx, &caller, args).await
        },
    );
    f.catalog_legacy("ask answer", Daemon::run_ask_answer);
    f.catalog_legacy(
        "ask close",
        |d: Arc<Daemon>, _, caller: Caller, args: AskCloseArgs| async move {
            let (ask, reason) = (&args.ask[..], &args.reason[..]);
            let closed = match &caller.client {
                Some(client) => {
                    let by = Actor::client(&client.id[..]);
                    d.ask_close_in(&caller.profile, ask, reason, by).await?
                }
                None => d.ask_close(&caller.session, ask, reason).await?,
            };
            Then::answer(&closed)
        },
    );
}

fn refuse_without_questions(parts: &[AskPart]) -> Result<(), HandlerError> {
    match ask::awaits_answer(parts) {
        true => Ok(()),
        false => Err(usage("this ask has no question block, so the user cannot tell what you need. If you need notes or an answer, add a `:::question-text` block. If you only want to inform them, use `{attn tell}`").into()),
    }
}

fn refuse_questions(parts: &[AskPart]) -> Result<(), HandlerError> {
    match ask::awaits_answer(parts) {
        false => Ok(()),
        true => Err(usage("this holds a question block, and the user can dismiss what you tell them without an answer. To ask them something, use `{attn ask}`").into()),
    }
}

fn read_ask_images(fs: &Fs, paths: &[String]) -> Result<Vec<AskImage>, String> {
    let mut total = 0;
    for path in paths {
        let info = fs.metadata(path).map_err(|err| {
            let err = os_error(&err);
            format!("the ask shows the image {path}, which cannot be read: {err}")
        })?;
        if !info.is_file() {
            return Err(format!(
                "the ask shows the image {path}, which is not a file"
            ));
        }
        total += info.len();
    }
    if total > ASK_MAX_IMAGE_BYTES as u64 {
        return Err(format!(
            "an ask's images are copied with it and hold at most max_ask_image_bytes={} ({} MiB) together; these {} images hold {total} bytes. Show fewer or smaller images",
            ASK_MAX_IMAGE_BYTES,
            ASK_MAX_IMAGE_BYTES >> 20,
            paths.len()
        ));
    }
    let images = paths.iter().map(|path| {
        let data = fs.read(path).map_err(|err| {
            let err = os_error(&err);
            format!("the ask shows the image {path}, which cannot be read: open {path}: {err}")
        })?;
        Ok(AskImage {
            path: path.clone(),
            data_base64: BASE64_STANDARD.encode(data),
        })
    });
    images.collect()
}

#[methods]
impl Daemon {
    /// The ask's images as its caller's machine has them now. They travel with the ask.
    async fn images_shown(
        &self,
        subject: &str,
        parts: &[AskPart],
        base_dir: &str,
    ) -> Result<Option<Vec<AskImage>>, HandlerError> {
        let paths = ask::shown_images(subject, parts, base_dir)?;
        let images = files::outside(move |fs| read_ask_images(fs, &paths)).await?;
        Ok(Some(images).filter(|images| !images.is_empty()))
    }

    async fn run_ask(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        args: AskArgs,
        refuse: fn(&[AskPart]) -> Result<(), HandlerError>,
    ) -> Result<Then, HandlerError> {
        if args.markdown.trim().is_empty() {
            return Err(usage("there is no markdown; write it in {markdown}").into());
        }
        let base_dir = self.ask_base_dir(caller, &args.base_dir).await?;
        let parts = ask::parse(&args.markdown, self.clock.wall())?;
        refuse(&parts)?;
        let message = AskOpenMessage {
            session_id: SessionID::new(&caller.session),
            images: self.images_shown(&args.subject, &parts, &base_dir).await?,
            markdown: args.markdown,
            base_dir,
            seed_id: some_text(args.seed.trim()),
            re: some_text(args.re.trim()),
            subject: some_text(args.subject.trim()),
            ..AskOpenMessage::new()
        };
        if self.role.active() {
            return Then::answer(&self.ask_open(message).await?);
        }
        self.refuse_ask_while_idle()?;
        let answer = self.ask_on_home(ctx, &caller.session, &message).await?;
        Then::answer(
            &answer
                .ask_open_result
                .ok_or(answer.error.unwrap_or_default())?,
        )
    }

    async fn run_ask_answer(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AskAnswerArgs,
    ) -> Result<Then, HandlerError> {
        let Some(client) = &caller.client else {
            let refusal =
                "only external clients answer asks with a command; the user answers in the app";
            return Err(refuse(CODE_NOT_ALLOWED, refusal).into());
        };
        let id = args.ask.trim();
        if id.is_empty() {
            return Err(usage("{ask} is required").into());
        }
        let answers: Option<Vec<AskAnswer>> = match &args.answers {
            Some(answers) => serde_json::from_str(answers.get())
                .map_err(|err| usage(format!("{{answers}}: {err}")))?,
            None => None,
        };
        let message = AskAnswerMessage {
            ask_id: id.into(),
            answers: answers.unwrap_or_default(),
            note: Some(args.note).filter(|note| !note.trim().is_empty()),
            to_chief: args.to_chief.then_some(true),
            ..AskAnswerMessage::new()
        };
        let by = Actor::client(&client.id[..]);
        let answerer = Answerer {
            actor: &by,
            as_user: args.as_user,
        };
        let answered = self
            .answer_ask(&message, &caller.profile, Some(answerer))
            .await;
        match answered {
            Ok(()) => Then::answer(&AskAnswerCommandResult { id: id.into() }),
            Err(AnswerError::Gone) => Err(refuse("ask_not_open", ASK_GONE).into()),
            Err(AnswerError::Invalid(why)) => Err(usage(why).into()),
            Err(AnswerError::Failed(err)) => Err(err),
        }
    }

    async fn run_ask_amend(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        args: AskAmendArgs,
    ) -> Result<Then, HandlerError> {
        if args.markdown.trim().is_empty() {
            return Err(usage("the amendment has no markdown; write it in {markdown}").into());
        }
        let base_dir = self.ask_base_dir(caller, &args.base_dir).await?;
        let parts = ask::parse(&args.markdown, self.clock.wall())?;
        let message = AskAmendMessage {
            session_id: SessionID::new(&caller.session),
            ask_id: args.ask.trim().into(),
            images: self.images_shown("", &parts, &base_dir).await?,
            markdown: args.markdown,
            base_dir,
            ..AskAmendMessage::new()
        };
        if self.role.active() {
            return Then::answer(&self.ask_amend(message).await?);
        }
        self.refuse_ask_while_idle()?;
        let answer = self.ask_on_home(ctx, &caller.session, &message).await?;
        Then::answer(
            &answer
                .ask_amend_result
                .ok_or(answer.error.unwrap_or_default())?,
        )
    }

    /// The home's answer to an ask of an agent on this outpost. A refusal comes back as the caller's own.
    async fn ask_on_home<M: Serialize + Sync>(
        &self,
        ctx: &CancelCtx,
        session: &str,
        message: &M,
    ) -> Result<Response, HandlerError> {
        let answer = self.ask_home(ctx, session, message).await?;
        match answer.command_refusal {
            Some(refusal) if !answer.ok => Err(Refusal {
                code: refusal.code,
                message: refusal.message,
                fix: refusal.fix.unwrap_or_default(),
                arguments: false,
            }
            .into()),
            _ if !answer.ok => Err(answer.error.unwrap_or_default().into()),
            _ => Ok(answer),
        }
    }

    fn refuse_ask_while_idle(&self) -> Result<(), HandlerError> {
        match self.role.idle_reason() {
            Some(idle) => Err(RefusedError::new(REFUSAL_WRONG_STATE, idle).into()),
            None => Ok(()),
        }
    }

    async fn ask_base_dir(&self, caller: &Caller, given: &str) -> Result<String, HandlerError> {
        if !given.is_empty() {
            return Ok(given.into());
        }
        if !caller.session.is_empty() {
            let profile = match &caller.profile[..] {
                "" => self.store.session_profile_id(&caller.session).await,
                profile => Ok(profile.into()),
            };
            let store = self.store.for_profile(&profile.unwrap_or_default());
            if let Some(session) = store.session(&caller.session).await
                && let Some(local) = self.local_directory(&session).await
            {
                return Ok(local.into_string());
            }
        }
        Err("this caller has no session folder to resolve the ask's images against; name each image by its absolute path".into())
    }
}
