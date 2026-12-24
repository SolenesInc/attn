use std::collections::HashMap;

use attn_protocol::PR;
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use serde::Deserialize;

use crate::Result;
use crate::github::answer;
use crate::github::client::Client;
use crate::github::readiness::{QueryTransport, Variables};

#[derive(Default, Deserialize)]
#[serde(default)]
struct Entry {
    state: String,
    position: i64,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PullRequest {
    merge_queue_entry: Option<Entry>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Repository {
    pull_request: Option<PullRequest>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Queues {
    data: HashMap<String, Repository>,
}

pub(super) fn merge_queue_query(prs: &[PR]) -> String {
    let asked = prs.iter().enumerate().map(|(at, pr)| {
        let (owner, name) = pr.repo.split_once('/').unwrap_or((&pr.repo, ""));
        format!(
            "p{at}:repository(owner:{},name:{}){{pullRequest(number:{}){{mergeQueueEntry{{state position}}}}}}",
            quote(owner),
            quote(name),
            pr.number
        )
    });
    format!(
        "query PullRequestMergeQueue{{{}}}",
        asked.collect::<String>()
    )
}

impl Client {
    pub(super) async fn set_merge_queue_entries(&self, prs: &mut [PR]) -> Result<()> {
        if prs.is_empty() {
            return Ok(());
        }
        let (ctx, query) = (CancelCtx::background(), merge_queue_query(prs));
        let body = self.graphql(&ctx, &query, Variables::new()).await;
        let body = body.map_err(|err| err.within("fetch merge queue entries"))?;
        let mut queues: Queues =
            answer::parse(&body).map_err(|err| err.within("parse merge queue entries"))?;
        for (at, pr) in prs.iter_mut().enumerate() {
            let found = queues.data.remove(&format!("p{at}"));
            let entry = found.and_then(|repository| repository.pull_request?.merge_queue_entry);
            if let Some(entry) = entry {
                pr.merge_queue_state = Some(entry.state.to_uppercase());
                pr.merge_queue_position = Some(entry.position);
            }
        }
        Ok(())
    }
}
