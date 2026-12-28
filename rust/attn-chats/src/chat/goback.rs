use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_harness::Error;
use attn_harness::chatlog::{
    Add, Batch, Change, Data, GoBack, Input, InputChange, InputState, Notice, NoticeEvent, Ready,
    SessionRef, Withdrawn,
};
use attn_rt::{CancelCtx, pausepoint};

use super::checkout::Moved;
use super::{Chat, moved};
use crate::points;

impl Chat {
    /// Takes the chat to another place when an input waits for that, and says whether one did. The chat has no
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
        if let Err(err) = self.go_to_place(ctx, &input, &asked).await {
            if ctx.err().is_some() {
                return Err(err);
            }
            self.logf(&format!("go back: {err}"));
            self.stay(&input, &asked, &err).await?;
        }
        Ok(true)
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
            let turned = self.log.turn(&input.id, self.h.id(), ready);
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
            text: format!("The chat did not go on from there: {why}"),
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
