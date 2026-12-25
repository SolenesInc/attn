use attn_foundation::setting::CHAT_EXECUTABLE;
use attn_harness::Error;
use attn_harness::harness::{Health, Installation, Models};
use attn_protocol::HarnessModel;
use attn_rt::{CancelCtx, gojson};
use futures_util::future::BoxFuture;

use super::Harness;
use super::keys::{PROVIDERS, Provider, cannot_answer};
use super::wire::Offer;
use crate::chat::{self, Protocol, doing};

const MODELS_DETAIL: &str = "The models attnx knows, with those of your ChatGPT account when you are signed in. Which of them an API key may use, its provider says when a chat asks one.";

impl Harness {
    async fn offered_models(&self, ctx: &CancelCtx) -> Result<Models, Error> {
        let (executable, said) = self.attnx.run(ctx, "models").await?;
        let offers: Option<Vec<Offer>> = gojson::parse(&said)
            .map_err(|err| doing(format!("read the models of {executable}"), err))?;
        let offers = offers.unwrap_or_default();
        let account = self.attnx.account(ctx, true).await?;
        let mut first = 0;
        for (i, offer) in offers.iter().enumerate() {
            let provider = Provider::of(&offer.model().to_string());
            if let Some(provider) = provider
                && self.attnx.starts_on(provider, &account).await
            {
                first = i;
                break;
            }
        }
        let list = offers.into_iter().enumerate().map(|(i, offer)| {
            let id = offer.model().to_string();
            let effort_support = match offer.efforts.is_empty() {
                true => "unsupported",
                false => "supported",
            };
            HarnessModel {
                default: (i == first).then_some(true),
                harness: self.chats.id().clone(),
                provider: offer.provider,
                family: Some(id.clone()),
                id,
                name: offer.name,
                effort_support: effort_support.into(),
                effort_levels: offer.efforts,
                access: "unknown".into(),
                one_shot: "unsupported".into(),
                ..HarnessModel::default()
            }
        });
        Ok(Models {
            list: list.collect(),
            detail: MODELS_DETAIL.into(),
        })
    }
}

impl Protocol for Harness {
    fn chats(&self) -> &chat::Harness {
        &self.chats
    }

    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        Box::pin(self.offered_models(ctx))
    }

    fn health<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Health> {
        Box::pin(async move {
            let mut health = self.chats.health().await;
            if health.installation != Installation::Installed || !self.chats.enabled().await {
                return health;
            }
            match self.attnx.account(ctx, false).await {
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
    }

    fn setting_changed<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ()> {
        let (attnx, key) = (self.attnx.clone(), key.to_string());
        self.chats.to_the_end(|chats| async move {
            chats.setting_changed(&key).await;
            if key == CHAT_EXECUTABLE.named(chats.id()).key {
                *attnx.known.lock().await = None;
            }
            if PROVIDERS.iter().any(|provider| provider.key.key == key) {
                attnx.forget_models().await;
            }
        })
    }
}
