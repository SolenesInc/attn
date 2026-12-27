use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_harness::Error;
use attn_harness::chatlog::{
    Add, Batch, Change, Data, GoBack, Head, Input, InputChange, InputState, Notice, NoticeEvent,
    SessionRef, Withdrawn,
};
use attn_rt::{CancelCtx, pausepoint};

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
        if let Err(err) = self.turn_back(ctx, &input, &asked, &head).await {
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
        let open = match asked.swap {
            true => self.restore(ctx, asked).await?,
            false => self.cut_before(ctx, asked).await?,
        };
        pausepoint::at(points::CHAT_GOING_BACK).await;
        crashpoint::at(points::CHAT_GOING_BACK).await;
        let (id, now) = (self.h.id(), self.now());
        let Some(turned) = self.log.turn(&input.id, id, open, now).await? else {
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
        let batch = Batch {
            inputs: vec![InputChange::Keep {
                id: input.id.clone(),
                kept,
            }],
            ..Batch::default()
        };
        self.log.commit(batch).await?;
        Ok(())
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
            text: format!("The chat did not go back: {why}"),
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
