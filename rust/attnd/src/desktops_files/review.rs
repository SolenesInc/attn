//! The reviews that documents guide: resolved against their repository, and answered to the commands and the app's reader.

use std::path::Path;
use std::sync::Arc;

use attn_asks::review::{self, is_review};
use attn_foundation::command::{
    CODE_NO_QUESTION, Caller, HandlerError, ReviewAnswerArgs, ReviewCheckArgs, ReviewStartArgs,
    Then, refuse, usage,
};
use attn_git::git::Client;
use attn_protocol::{
    ReviewAnswerResult, ReviewBundle, ReviewCheckResult, ReviewEditMessage,
    ReviewEditResultMessage, ReviewFileMessage, ReviewFileResultMessage, ReviewSearchMessage,
    ReviewSearchResultMessage, ReviewSentMessage,
};
use attn_rt::CancelCtx;
use attn_rt::files::outside;
use attn_rt::golang::{self, filepath};
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules};
use attn_store::Kind;
use serde_json::{Value, json};

use super::caller_paths::{caller_destination, caller_file, explain};
use super::fs::of_shown_profile;
use super::tile_documents::read_markdown_file;
use crate::daemon::{Daemon, Features};
use crate::repositories::git_executor::{GitTask, GitTaskKind};

pub(super) const REVIEW: GitTask = GitTask::interactive(GitTaskKind::Review);

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::review_file,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::review_search,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::review_edit,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.machine(true, Daemon::read_review_file);
    f.commands.machine(true, Daemon::search_review);
    f.commands.machine(false, Daemon::edit_review_file);
    f.commands.machine(false, Daemon::mark_review_sent);
    f.catalog("review start", Daemon::run_review_start);
    f.catalog("review check", Daemon::run_review_check);
    f.catalog("review answer", Daemon::run_review_answer);
}

impl Daemon {
    /// Runs the work with git, in turn with the daemon's other uses of it.
    pub(super) async fn in_review<T, F>(
        &self,
        ctx: &CancelCtx,
        work: impl FnOnce(CancelCtx, Client) -> F,
    ) -> Result<T, String>
    where
        F: Future<Output = Result<T, String>> + Send,
    {
        let run = self.repositories.git.run(ctx, REVIEW, |ctx, client| {
            let work = work(ctx, client);
            async move { Ok(work.await) }
        });
        run.await.map_err(|err| err.to_string())?
    }

    pub(super) async fn resolve_review(
        &self,
        ctx: &CancelCtx,
        document: &str,
        content: &str,
    ) -> Result<ReviewBundle, String> {
        self.in_review(ctx, |ctx, client| async move {
            Ok(review::resolve(&ctx, &client, document, content).await)
        })
        .await
    }

    async fn run_review_start(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: ReviewStartArgs,
    ) -> Result<Then, HandlerError> {
        let repository = self
            .caller_repository(&ctx, &caller, &args.repository)
            .await?;
        let asked = caller_destination("document", &args.document);
        let (document, _) = self.caller_path(&ctx, &caller, asked).await?;
        let document = filepath::clean(&document);
        let (named, base) = (&document, &args.base);
        let started = self.in_review(&ctx, |ctx, client| async move {
            review::start(&ctx, &client, named, &repository, base).await
        });
        let started = started.await;
        let started = started.map_err(|err| format!("review start: {err}"))?;
        Ok(Then {
            after: Some(Box::pin(async move {
                self.warm_code_navigation(caller.session, document);
            })),
            ..Then::answer(&started)?
        })
    }

    async fn run_review_check(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: ReviewCheckArgs,
    ) -> Result<Then, HandlerError> {
        let asked = caller_file("document", &args.document);
        let (document, found) = self.caller_path(&ctx, &caller, asked).await?;
        let document = filepath::clean(&document);
        let failed = |err: String| HandlerError::from(format!("review check: {err}"));
        let content = if caller.session.is_empty() {
            read_markdown_file(&document).await
        } else {
            let profile = self.session_notebook_profile(&caller.session).await;
            let profile = profile.map_err(failed)?;
            self.read_markdown_for(&profile, &document).await
        };
        let content = explain(&found, content.map_err(failed))?;
        let content = golang::tolerant_text(&content);
        let bundle = self.resolve_review(&ctx, &document, &content).await;
        Then::answer(&ReviewCheckResult {
            problems: bundle.map_err(failed)?.problems,
        })
    }

    pub(super) async fn review_document_here(
        &self,
        profile: &str,
        document: &str,
    ) -> Result<String, String> {
        let clean = filepath::clean(document);
        let content = self.read_markdown_for(profile, &clean).await?;
        let content = golang::tolerant_text(&content).into_owned();
        if !is_review(&content) {
            return Err(format!(
                "{document} is not a review document: its frontmatter has no `attn: review`"
            ));
        }
        Ok(content)
    }

    async fn read_review_file(
        self: Arc<Self>,
        ctx: CancelCtx,
        msg: ReviewFileMessage,
    ) -> Result<ReviewFileResultMessage, PartError> {
        let reading = self.review_document_here(&msg.profile_id, &msg.document);
        let content = reading.await?;
        let path = filepath::clean(&msg.path);
        let outside = &self.desktops_files.code_nav.outside;
        if Path::new(&msg.path).is_absolute()
            && outside.allowed(&filepath::clean(&msg.document), &path)
        {
            return Ok(review::outside_file(&path).await?);
        }
        let file = self.in_review(&ctx, |ctx, client| async move {
            review::file(&ctx, &client, &content, &msg.path).await
        });
        Ok(file.await?)
    }

    async fn search_review(
        self: Arc<Self>,
        ctx: CancelCtx,
        msg: ReviewSearchMessage,
    ) -> Result<ReviewSearchResultMessage, PartError> {
        let reading = self.review_document_here(&msg.profile_id, &msg.document);
        let content = reading.await?;
        let hits = self.in_review(&ctx, |ctx, client| async move {
            review::search(&ctx, &client, &content, &msg.query).await
        });
        Ok(hits.await?)
    }

    async fn edit_review_file(
        self: Arc<Self>,
        _: CancelCtx,
        msg: ReviewEditMessage,
    ) -> Result<ReviewEditResultMessage, PartError> {
        let reading = self.review_document_here(&msg.profile_id, &msg.document);
        let content = reading.await?;
        let d = self.clone();
        let edited =
            outside(move |fs| review::edit(fs, &content, &msg, |root| d.fs_store(root))).await;
        Ok(edited?)
    }

    async fn mark_review_sent(
        self: Arc<Self>,
        ctx: CancelCtx,
        msg: ReviewSentMessage,
    ) -> Result<Value, PartError> {
        let reading = self.review_document_here(&msg.profile_id, &msg.document);
        let content = reading.await?;
        let document = filepath::clean(&msg.document);
        let marking = self.in_review(&ctx, |ctx, client| async move {
            review::mark_sent(&ctx, &client, &document, &content).await
        });
        marking.await?;
        Ok(json!({}))
    }

    /// Has the machine of the document remember what the user has just reviewed.
    pub async fn review_sent(self: &Arc<Self>, msg: ReviewSentMessage) -> Result<(), String> {
        let marked = self.call::<_, Value>(self.life.ctx(), msg).await;
        marked.map(drop).map_err(|err| err.to_string())
    }

    async fn review_file(self: Arc<Self>, from: From<Self>, msg: ReviewFileMessage) {
        let (request_id, asked) = (msg.request_id.clone(), msg.profile_id.clone());
        let host = msg.host.clone().unwrap_or_default();
        let read = self.call_for_shown_profile(&from.profile, &asked, msg);
        let mut result: ReviewFileResultMessage = match read.await {
            Ok(result) => result,
            Err(err) => ReviewFileResultMessage {
                error: Some(self.tile_document_error(&host, &err).await),
                ..ReviewFileResultMessage::default()
            },
        };
        result.request_id = request_id;
        self.send_to_client(&from.client, &result);
    }

    async fn review_search(self: Arc<Self>, from: From<Self>, msg: ReviewSearchMessage) {
        let (request_id, asked) = (msg.request_id.clone(), msg.profile_id.clone());
        let host = msg.host.clone().unwrap_or_default();
        let searched = self.call_for_shown_profile(&from.profile, &asked, msg);
        let mut result: ReviewSearchResultMessage = match searched.await {
            Ok(result) => result,
            Err(err) => ReviewSearchResultMessage {
                error: Some(self.tile_document_error(&host, &err).await),
                ..ReviewSearchResultMessage::default()
            },
        };
        result.request_id = request_id;
        self.send_to_client(&from.client, &result);
    }

    async fn review_edit(self: Arc<Self>, from: From<Self>, msg: ReviewEditMessage) {
        let (request_id, made_in) = (msg.request_id.clone(), msg.profile_id.clone());
        let host = msg.host.clone().unwrap_or_default();
        let saved = self.call_for_save(&from, &made_in, msg).await;
        let mut result: ReviewEditResultMessage = match saved {
            Ok(result) => result,
            Err(err) => ReviewEditResultMessage {
                error: Some(self.tile_document_error(&host, &err).await),
                ..ReviewEditResultMessage::default()
            },
        };
        result.request_id = request_id;
        self.send_to_client(&from.client, &result);
    }

    async fn run_review_answer(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: ReviewAnswerArgs,
    ) -> Result<Then, HandlerError> {
        if args.document.is_empty() {
            return Err(usage("{document} <document> is required").into());
        }
        let text = args.text.trim();
        if text.is_empty() {
            let empty = "the answer is empty. Pass it with {text} \"<answer>\"";
            return Err(usage(empty).into());
        }
        let asked = caller_file("document", &args.document);
        let (document, found) = self.caller_path(&ctx, &caller, asked).await?;
        let host = self.machine_for(&self.origin_host(&ctx)).id().to_owned();
        let path = filepath::clean(&document);
        let question = &args.question;
        let now = self.clock.wall();
        let answering = self
            .store
            .answer_markdown_question(&host, &path, question, text, now);
        let generation = match answering.await {
            Err(err) if err.is(Kind::NoQuestion) => {
                let gone = format!(
                    "{path} has no open question {question}. The user may have removed it or sent the review"
                );
                return explain(&found, Err(refuse(CODE_NO_QUESTION, gone).into()));
            }
            answered => answered.map_err(|err| format!("review answer: {err}"))?,
        };
        self.annotations_changed(&host, &path, generation);
        Then::answer(&ReviewAnswerResult {
            document: path,
            question: args.question,
        })
    }
}
