use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_protocol::{AskSeedMention, AskSeedMentionsMessage, AskSeedMentionsResultMessage};
use attn_rt::receive::{Beside, From, Recovery, Refusal, Rules, within_profile};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::handle_ask_seed_mentions,
        Beside,
        within_profile(|d: &Daemon, profile, m: &AskSeedMentionsMessage| {
            Box::pin(d.require_ask_in_profile(profile, &m.ask_id))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            refuses: Some(|d, client, m, refusal| d.refuse_seed_mentions(client, m, refusal)),
            ..Rules::default()
        },
    );
}

fn is_no_word(c: char) -> bool {
    !(c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[methods]
impl Daemon {
    fn refuse_seed_mentions(
        &self,
        client: &Arc<WsClient>,
        m: &AskSeedMentionsMessage,
        refusal: &Refusal,
    ) {
        self.send_to_client(
            client,
            &AskSeedMentionsResultMessage {
                request_id: m.request_id.clone(),
                error: Some(refusal.reason().into()),
                ..AskSeedMentionsResultMessage::new()
            },
        );
    }

    async fn handle_ask_seed_mentions(
        self: Arc<Self>,
        from: From<Self>,
        m: AskSeedMentionsMessage,
    ) {
        let mut result = AskSeedMentionsResultMessage {
            request_id: m.request_id,
            ..AskSeedMentionsResultMessage::new()
        };
        match self.ask_seed_mentions(m.ask_id.trim(), &from.profile).await {
            Ok(mentions) => (result.success, result.mentions) = (true, mentions),
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
    }

    /// The words of an ask that name a seed of the profile, by its id or by a slug that only one seed has.
    pub async fn ask_seed_mentions(
        &self,
        ask: &str,
        profile: &str,
    ) -> Result<Vec<AskSeedMention>, HandlerError> {
        let stored = self.ask_shown_to(ask, profile).await?;
        let all = self.remembered_garden_seeds().await?;
        let text = format!("{}\n{}", stored.subject, stored.markdown);
        let words: HashSet<&str> = text
            .split(is_no_word)
            .filter(|word| !word.is_empty())
            .collect();
        let mut by_slug: HashMap<&str, Option<&String>> = HashMap::new();
        let mut named: BTreeMap<&str, &String> = BTreeMap::new();
        let mut ids: Vec<&String> = Vec::new();
        for seed in all.seeds.iter().filter(|seed| seed.profile_id == profile) {
            if words.contains(&seed.id[..]) {
                ids.push(&seed.id);
            }
            if words.contains(&seed.step_slug[..]) {
                by_slug
                    .entry(&seed.step_slug)
                    .and_modify(|only| *only = None)
                    .or_insert(Some(&seed.id));
            }
        }
        let only = by_slug.into_iter();
        named.extend(only.filter_map(|(slug, seed)| Some((slug, seed?))));
        named.extend(ids.into_iter().map(|id| (&id[..], id)));
        let mentions = named.into_iter().map(|(word, seed)| AskSeedMention {
            text: word.into(),
            seed_id: seed.clone(),
        });
        Ok(mentions.collect())
    }
}
