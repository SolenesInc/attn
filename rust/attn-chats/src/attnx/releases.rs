use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use attn_adapters::chatdef::Download;
use attn_foundation::http::Proxies;
use attn_foundation::setting::{self, ATTNX_SERVER_ENABLED};
use attn_harness::Error;
use attn_harness::harness::{Host, Installation};
use attn_network::download::Archive;
use attn_network::http::{client, innermost, status_line, unanswered};
use attn_network::json;
use attn_rt::CancelCtx;
use attn_rt::gojson::from_json;
use attn_rt::golang::quote;
use parking_lot::Mutex;

use super::Harness;
use super::wire::PROTOCOL_VERSION;
use super::wire_v2::PROTOCOL_V2;
use crate::chat::{Newest, doing};

const LATEST_RELEASE: &str =
    "https://github.com/SolenesInc/attnx/releases/latest/download/attnx.json";
const LATEST_RELEASE_ENV: &str = "ATTN_ATTNX_LATEST_RELEASE";

/// A tripwire on a GitHub that never answers. Receipt (2026-12-23): it answered such an address in 0.03 to 0.47 s.
const RELEASE_LIMIT: Duration = Duration::from_secs(10);

const RELEASE_CHECK_KIND: &str = "attnx_release_check";
/// Receipt (2026-12-23): one check is three requests, two of them redirects, and 13 KB in all.
const RELEASE_CHECK_EVERY: Duration = Duration::from_hours(6);

from_json! {
    #[derive(Clone)]
    struct Release {
        version: String,
        archives: BTreeMap<String, Archive>,
        npm: Vec<String>,
        protocol: i64,
    }
}

/// Looks up the newest release, and keeps one that attn can take for a caller that does not ask to look again.
/// attn takes one of protocol 2 only while chats may run on a server.
pub(super) fn newest(host: Arc<dyn Host>) -> Newest {
    let known: Arc<Mutex<Option<Release>>> = Arc::default();
    Arc::new(move |ctx, look_again| {
        let (known, host) = (known.clone(), host.clone());
        Box::pin(async move {
            let last = known.lock().clone().filter(|_| !look_again);
            let latest = match last {
                Some(last) => last,
                None => {
                    let address = std::env::var(LATEST_RELEASE_ENV).unwrap_or_default();
                    let address = match address.is_empty() {
                        true => LATEST_RELEASE,
                        false => &address,
                    };
                    let (within, _limit) = ctx.with_timeout(RELEASE_LIMIT);
                    let latest = look_up(&within, address).await;
                    latest.map_err(|err| doing("look up the newest attnx", err))?
                }
            };
            let has_server = setting::parse_bool(&host.setting(&ATTNX_SERVER_ENABLED).await);
            if latest.protocol != PROTOCOL_VERSION
                && !(has_server && latest.protocol == PROTOCOL_V2)
            {
                let version = latest.version;
                return Err(format!("attnx {version} needs another version of attn").into());
            }
            *known.lock() = Some(latest.clone());
            Ok(Download {
                version: latest.version,
                archives: latest.archives,
                npm: latest.npm,
            })
        })
    })
}

async fn look_up(ctx: &CancelCtx, address: &str) -> Result<Release, Error> {
    let client = client(Proxies::of_environment()).await?;
    let failed = |why: &dyn std::fmt::Display| Error::from(format!("read {address}: {why}"));
    let answer = ctx.wait(client.get(address).send()).await;
    let answer = answer.map_err(|ended| format!("Get {}: {ended}", quote(address)))?;
    let answer = answer.map_err(|err| unanswered("Get", address, &err))?;
    if answer.status() != 200 {
        return Err(format!("{address} answered {}", status_line(&answer)).into());
    }
    let read = ctx
        .wait(answer.bytes())
        .await
        .map_err(|ended| failed(&ended))?;
    let read = read.map_err(|err| failed(&innermost(&err)))?;
    json::read_first_object(&read).map_err(|err| failed(&err))
}

impl Harness {
    pub(super) fn check_releases(&self) {
        let harness = self.clone();
        let first = AtomicBool::new(true);
        let check = Arc::new(move |ctx| -> attn_rt::BoxFuture<Result<(), Error>> {
            let harness = harness.clone();
            let startup = first.swap(false, Ordering::Relaxed);
            Box::pin(async move { harness.keep_newest(&ctx, startup).await })
        });
        let host = self.chats.host();
        host.register_cron(RELEASE_CHECK_KIND, RELEASE_CHECK_EVERY, true, check);
    }

    async fn keep_newest(&self, ctx: &CancelCtx, startup: bool) -> Result<(), Error> {
        if !self.chats.enabled().await {
            return Ok(());
        }
        let updated = self.attnx.program.update(ctx).await;
        if matches!(updated, Ok(true)) {
            self.attnx.refresh_after_change().await;
        } else if startup && self.chats.health().await.installation == Installation::Installed {
            self.attnx.enqueue_refresh().await;
        }
        updated.map(|_| ())
    }
}
