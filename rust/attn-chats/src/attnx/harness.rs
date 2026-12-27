use attn_foundation::setting::{ATTNX_CHAT_ENABLED, CHAT_AGENTS_ENABLED, CHAT_EXECUTABLE};
use attn_harness::Error;
use attn_harness::harness::{Health, Installation, Models};
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;

use super::Harness;
use super::accounts::ReadAccount;
use super::keys::{PROVIDERS, Provider, cannot_answer};
use crate::chat::{self, Protocol};

impl Protocol for Harness {
    fn chats(&self) -> &chat::Harness {
        &self.chats
    }

    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        _: &'a str,
        refresh: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        Box::pin(self.attnx.offered_models(ctx, refresh))
    }

    fn health<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Health> {
        Box::pin(async move {
            let mut health = self.chats.health().await;
            if health.installation != Installation::Installed || !self.chats.enabled().await {
                return health;
            }
            match self.attnx.account(ctx, ReadAccount::Cached).await {
                Err(err) => health.reason = err.to_string(),
                Ok(account) => {
                    if self.attnx.answering(&account).await.is_empty() {
                        health.reason = cannot_answer(&account, &PROVIDERS);
                    }
                }
            }
            health
        })
    }

    fn start(&self) {
        self.check_releases();
        self.refresh_catalog();
    }

    fn setting_changed<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ()> {
        let (attnx, key) = (self.attnx.clone(), key.to_string());
        self.chats.to_the_end(|chats| async move {
            chats.setting_changed(&key).await;
            let executable = key == CHAT_EXECUTABLE.named(chats.id()).key;
            let provider = Provider::for_key(&key);
            let enabled = key == ATTNX_CHAT_ENABLED.key || key == CHAT_AGENTS_ENABLED.key;
            if !executable && provider.is_none() && !enabled {
                return;
            }
            if executable {
                *attnx.known.lock().await = None;
                for provider in &PROVIDERS {
                    attnx.connections.changed(provider.id);
                }
            }
            if let Some(provider) = provider {
                attnx.key_changed(provider).await;
            }
            if chats.enabled().await {
                attnx.refresh_after_change().await;
            } else {
                attnx.forget_models().await;
            }
        })
    }
}
