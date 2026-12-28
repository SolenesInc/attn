use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_harness::Error;
use attn_harness::chatlog::{
    Add, Batch, Change, Data, GoBack, Head, Input, InputChange, InputState, Notice, NoticeEvent,
    Ready, SessionRef, Withdrawn,
};
use attn_rt::{CancelCtx, pausepoint};

use super::checkout::Moved;
use super::{Chat, moved};
use crate::points;

const LEFT: &str = "the chat went back";

impl Chat {
    /// Takes the chat back, or brings turns back, when an input waits for that, and says whether one did. The chat has no
    /// agent, and the caller has the state. What cannot be done gives the input's words back to the person.
    pub(super) async fn go_back(self: &Arc<Self>, ctx: &CancelCtx) -> Result<bool, Error> {
        let Some(input) = self.log.going_back().await? else {
            return Ok(false);
        };
        let asked = input.go_back.clone().unwrap_or_default();
        let head = self.log.head().await?;
        if head.harness != *self.h.id() {
            return Ok(false);
        }
        let turned = match self.log.has_tree() {
            true => self.go_to_place(ctx, &input, &asked).await,
            false => self.turn_back(ctx, &input, &asked, &head).await,
        };
        if let Err(err) = turned {
            if ctx.err().is_some() {
                return Err(err);
            }
            self.logf(&format!("go back: {err}"));
            self.stay(&input, &asked, &err).await?;
        }
        Ok(true)
    }

    async fn turn_back(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        input: &Input,
        asked: &GoBack,
        head: &Head,
    ) -> Result<(), Error> {
        if !asked.begun {
            self.begin(ctx, input, head).await?;
        }
        let Moved { files, told } = self.move_files(ctx, input, asked).await?;
        let turned = async {
            let open = match asked.swap {
                true => self.restore(ctx, asked).await?,
                false => self.cut_before(ctx, asked).await?,
            };
            pausepoint::at(points::CHAT_GOING_BACK).await;
            crashpoint::at(points::CHAT_GOING_BACK).await;
            let ready = Ready {
                open,
                files: files.clone(),
                told_files: told,
            };
            let turned = self.log.turn(&input.id, self.h.id(), ready, self.now());
            turned.await
        }
        .await;
        let turned = match (turned, &files) {
            (Err(err), Some(files)) if ctx.err().is_none() => {
                return Err(self.return_files(ctx, input, files, err).await);
            }
            (turned, _) => turned?,
        };
        let Some(turned) = turned else {
            return Ok(());
        };
        pausepoint::at(points::CHAT_WENT_BACK).await;
        crashpoint::at(points::CHAT_WENT_BACK).await;
        self.remove_journal(&turned.left.host).await;
        let withdrawn = turned.withdrawn.iter();
        for compact in withdrawn.filter(|input| !input.compact.is_empty()) {
            self.compaction_failed(&compact.id, LEFT).await;
        }
        Ok(())
    }

    /// Stored before the cut, so that a daemon that dies between the two does not keep a session that was cut already.
    async fn begin(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        input: &Input,
        head: &Head,
    ) -> Result<(), Error> {
        let session = match &head.open_from {
            Some(from) if head.agent_session.is_empty() => &from.session,
            _ => &head.agent_session,
        };
        let kept = match session.is_empty() {
            true => None,
            false => self.mapper().keep(ctx, session).await?,
        };
        let id = input.id.clone();
        self.note_kept(InputChange::Keep { id, kept }).await
    }

    async fn note_kept(&self, kept: InputChange) -> Result<(), Error> {
        let batch = Batch {
            inputs: vec![kept],
            ..Batch::default()
        };
        self.log.commit(batch).await?;
        Ok(())
    }

    /// Makes the branch live that the input goes on from, or begins one there.
    async fn go_to_place(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        input: &Input,
        asked: &GoBack,
    ) -> Result<(), Error> {
        let mut way = self.log.way(asked.to).await?;
        let mut kept = asked.kept.clone();
        if !asked.begun {
            if let Some(session) = &way.keeps {
                kept = self.mapper().keep(ctx, session).await?;
            }
            let id = input.id.clone();
            let kept = kept.clone();
            self.note_kept(InputChange::Keep { id, kept }).await?;
        }
        self.keep_files_of_place(ctx).await;
        let Moved { files, told } = self.move_files(ctx, input, asked).await?;
        let restores = way.restores.take_if(|_| !asked.restored);
        let mut restored = None;
        let turned = async {
            if let Some(copy) = restores {
                let copy = self.mapper().restore(ctx, copy, asked.begun).await?;
                restored = Some(copy);
            }
            let open = match &way.cuts {
                Some(cut) => {
                    if let Some(copy) = &restored {
                        self.keep_restored(ctx, input, copy).await?;
                    }
                    let mut mapper = self.mapper();
                    let cut = mapper.cut(ctx, &cut.session, &cut.at, asked.begun);
                    Some(cut.await?)
                }
                None => restored.clone(),
            };
            pausepoint::at(points::CHAT_GOING_BACK).await;
            crashpoint::at(points::CHAT_GOING_BACK).await;
            let ready = Ready {
                open,
                files: files.clone(),
                told_files: told,
            };
            let turned = self.log.turn(&input.id, self.h.id(), ready, self.now());
            turned.await
        }
        .await;
        let turned = match turned {
            Err(err) if ctx.err().is_none() => {
                let returned = async {
                    if let Some(copy) = restored.as_ref().filter(|_| way.cuts.is_none()) {
                        self.keep_restored(ctx, input, copy).await?;
                    }
                    match kept.filter(|kept| !kept.at.is_empty()) {
                        Some(kept) => self.mapper().restore(ctx, kept, true).await.map(drop),
                        None => Ok(()),
                    }
                };
                if let Err(err) = returned.await {
                    self.logf(&format!("return the live branch to its session: {err}"));
                }
                return Err(match &files {
                    Some(files) => self.return_files(ctx, input, files, err).await,
                    None => err,
                });
            }
            turned => turned?,
        };
        if let Some(turned) = turned {
            pausepoint::at(points::CHAT_WENT_BACK).await;
            crashpoint::at(points::CHAT_WENT_BACK).await;
            self.remove_journal(&turned.left.host).await;
        }
        Ok(())
    }

    /// Keeps the turns of the branch that the chat goes on from, which are in their session again.
    async fn keep_restored(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        input: &Input,
        restored: &SessionRef,
    ) -> Result<(), Error> {
        let kept = self.mapper().keep(ctx, &restored.session).await?;
        let id = input.id.clone();
        self.note_kept(InputChange::KeepRestored { id, kept }).await
    }

    async fn cut_before(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: &GoBack,
    ) -> Result<Option<SessionRef>, Error> {
        let Some(mark) = self.log.mark_before(asked.to).await? else {
            return Ok(None);
        };
        let (place, mut mapper) = (&mark.place, self.mapper());
        let cut = mapper.cut(ctx, &place.session, &place.at, asked.begun);
        Ok(Some(cut.await?))
    }

    async fn restore(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: &GoBack,
    ) -> Result<Option<SessionRef>, Error> {
        let Some(kept) = self.log.kept_turns(asked.to, self.h.id()).await? else {
            return Ok(None);
        };
        let restored = self.mapper().restore(ctx, kept, asked.begun).await?;
        Ok(Some(restored))
    }

    async fn stay(&self, input: &Input, asked: &GoBack, why: &Error) -> Result<(), Error> {
        let words = !input.text.is_empty() || !input.pictures.is_empty();
        let withdrawn = words.then(|| Withdrawn {
            input: input.id.clone(),
            author: input.author.clone(),
            text: input.text.clone(),
            pictures: input.pictures.clone(),
        });
        let notice = Notice {
            event: NoticeEvent::INTERRUPTED,
            text: match self.log.has_tree() {
                true => format!("The chat did not go on from there: {why}"),
                false => format!("The chat did not go back: {why}"),
            },
            author: Some(input.author.clone()),
            request_id: asked.request_id.clone(),
            withdrawn: withdrawn.into_iter().collect(),
            at: self.now(),
            ..Notice::default()
        };
        let batch = Batch {
            inputs: vec![moved(input, InputState::WITHDRAWN)],
            entries: vec![Change::Add(Add {
                id: format!("stay/{}", input.id),
                data: Data::Notice(notice),
            })],
            ..Batch::default()
        };
        self.log.commit(batch).await?;
        Ok(())
    }
}
