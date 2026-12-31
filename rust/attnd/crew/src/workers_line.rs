//! The workers' line: the card of a bot's chat for the agents that work on one request.

use std::sync::Arc;

use attn_documents::bot::Bot;
use attn_garden::garden::parent_of;
use attn_protocol::SessionState;
use serde_json::json;

use crate::bots::BOT_WORKERS_SCREEN;
use crate::prelude::*;
use crate::routine_cards::BotCard;
use attnd_base::garden::error::Result;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const WORKERS_CARDS: &str = "workers/";

#[methods]
impl Daemon {
    /// Shows the worker in its bot's chat, unless the bot is in a run: the line then stands under what the run says,
    /// and the end of the run places it.
    pub async fn worker_started(self: &Arc<Self>, worker: &str) {
        let Some(bot) = self.bot_of_worker(worker).await else {
            return;
        };
        let rests = self
            .session_runtime_view(&bot.session_id)
            .await
            .is_some_and(|view| {
                matches!(
                    view.record.core.state,
                    SessionState::Idle | SessionState::WaitingInput
                )
            });
        if rests {
            self.place_workers_lines(&bot).await;
        }
    }

    /// Places the line of each request that an open worker of the bot works on. One that is there stays as it is.
    pub(super) async fn place_workers_lines(self: &Arc<Self>, bot: &Bot) {
        let started_by = format!("session:{}", bot.session_id);
        let dispatches = self.dispatches().await;
        let store = self.store.for_profile(&bot.profile_id);
        for (worker, seed) in &dispatches.records.crowns {
            let above = dispatches
                .records
                .dispatchers
                .get(worker)
                .map(ToString::to_string);
            if above.as_ref() != Some(&started_by) || store.session(worker.as_str()).await.is_none()
            {
                continue;
            }
            if let Err(err) = self.place_workers_line(bot, seed, &started_by).await {
                let id = &bot.id;
                self.logf(&format!(
                    "bots: place the line of the workers on {seed} of {id}: {err}"
                ));
            }
        }
    }

    async fn place_workers_line(
        self: &Arc<Self>,
        bot: &Bot,
        seed: &str,
        bot_session: &str,
    ) -> Result<()> {
        let (mut request, _) = self.read_seed(seed).await?;
        if let Some(plot) = parent_of(&request) {
            let (plot, _) = self.read_seed(plot).await?;
            let planter = plot.planter.as_ref().map(ToString::to_string);
            if planter.as_deref() == Some(bot_session) {
                request = plot;
            }
        }
        let card = BotCard {
            screen: BOT_WORKERS_SCREEN,
            key: format!("{WORKERS_CARDS}{}", request.id),
            subject: json!({"seed": request.id, "session": bot.session_id}),
            text: request.title.clone(),
            by_agent: false,
        };
        let placed = self.place_bot_card(bot, card).await;
        placed.map_err(|err| attnd_base::garden::error::Error::Other(err.to_string()))
    }
}
