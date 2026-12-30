#![expect(
    deprecated,
    reason = "compatibility handler for legacy phone API versions"
)]

use std::collections::{BTreeMap, HashMap, HashSet};

use attn_foundation::command::HandlerError;
use attn_links::homegateway::{
    HomeGatewayAskSeedMentions, HomeGatewayAskSeedMentionsResult, HomeGatewaySeedMention,
};
use attn_network::cloudlink::MAX_MESSAGE_BYTES;

use crate::prelude::*;
use attnd_base::phones::home_gateway_commands::{Address, frame_of};
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

const ASK_SEED_MENTIONS_UNTIL_API: i64 = 54;

pub(crate) fn register(f: &mut Features) {
    super::gateway::<ASK_SEED_MENTIONS_UNTIL_API, _, _>(
        f,
        "ask_seed_mentions",
        ask_seed_mentions_unread,
        |d, conn, asked| async move { handle(&d, &conn, asked).await },
    );
}

fn ask_seed_mentions_unread(to: Address, why: String) -> Option<Vec<u8>> {
    frame_of(&HomeGatewayAskSeedMentionsResult {
        request_id: to.request_id.0,
        error: Some(why),
        ..HomeGatewayAskSeedMentionsResult::new()
    })
    .ok()
}

fn is_no_word(c: char) -> bool {
    !(c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_hyphenated_slug(slug: &str) -> bool {
    slug.contains('-') && slug.split('-').all(|word| !word.is_empty())
}

async fn resolve_ask_seed_mentions(
    d: &Daemon,
    ask: &str,
    profile: &str,
) -> Result<Vec<HomeGatewaySeedMention>, HandlerError> {
    let stored = d.ask_shown_to(ask, profile).await?;
    let all = d.remembered_garden_seeds().await?;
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
        if is_hyphenated_slug(&seed.step_slug) && words.contains(&seed.step_slug[..]) {
            by_slug
                .entry(&seed.step_slug)
                .and_modify(|only| *only = None)
                .or_insert(Some(&seed.id));
        }
    }
    let only = by_slug.into_iter();
    named.extend(only.filter_map(|(slug, seed)| Some((slug, seed?))));
    named.extend(ids.into_iter().map(|id| (&id[..], id)));
    Ok(named
        .into_iter()
        .map(|(word, seed)| HomeGatewaySeedMention {
            text: word.into(),
            seed_id: seed.clone(),
        })
        .collect())
}

async fn handle(
    d: &Daemon,
    conn: &PhoneConn,
    asked: HomeGatewayAskSeedMentions,
) -> Result<(), String> {
    let mut result = HomeGatewayAskSeedMentionsResult {
        request_id: asked.request_id,
        ..HomeGatewayAskSeedMentionsResult::new()
    };
    match resolve_ask_seed_mentions(d, &asked.ask_id, &conn.phone.profile_id).await {
        Err(err) => result.error = Some(err.to_string()),
        Ok(mentions) => result.mentions = mentions,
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
