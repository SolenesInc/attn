//! The hosts that gh is signed in to.

use std::collections::BTreeMap;

use attn_rt::CancelCtx;
use attn_rt::golang::text::to_lower;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::Result;
use crate::error::{Cause, Error};
use crate::process::{self, Answer, Process};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostInfo {
    pub host: String,
    pub api_url: String,
    pub login: String,
    pub active: bool,
    pub usable: bool,
}

/// What gh prints. A context that ends kills it.
pub(super) async fn gh(ctx: &CancelCtx, args: &[&str]) -> Result<String> {
    let process = Process {
        program: "gh",
        args: args.iter().map(|arg| (*arg).into()).collect(),
        dir: None,
        env: None,
        stdin: None,
        answer: Answer::Stdout,
    };
    match process::run(ctx, &|| {}, process).await {
        (_, Some(err)) => Err(err),
        (printed, None) => Ok(String::from_utf8_lossy(&printed).into_owned()),
    }
}

pub async fn discover_hosts(ctx: &CancelCtx) -> Result<Vec<HostInfo>> {
    let printed = gh(ctx, &["auth", "status", "--json", "hosts"]).await;
    let printed = printed.map_err(|err| err.within("gh auth status --json hosts failed"))?;
    let mut hosts = parse_auth_status_hosts(&printed)?;
    for host in &mut hosts {
        if !host.usable || host.host.is_empty() {
            continue;
        }
        let api_host = gh(ctx, &["config", "get", "api_host", "-h", &host.host]).await;
        let api_host = match (api_host, ctx.err()) {
            (Ok(api_host), _) => api_host.trim().to_string(),
            (Err(_), Some(ended)) => return Err(Error::ended(ended)),
            (Err(_), None) => continue,
        };
        if !api_host.is_empty() {
            host.api_url = map_host_to_api_url(&host.host, &api_host);
        }
    }
    Ok(hosts)
}

pub async fn get_token_for_host(ctx: &CancelCtx, host: &str) -> Result<String> {
    let token = gh(ctx, &["auth", "token", "-h", host]).await;
    let token = token.map_err(|err| err.within(&format!("gh auth token -h {host} failed")))?;
    Ok(token.trim().into())
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AuthStatus {
    hosts: Option<BTreeMap<String, Option<Vec<Option<Map<String, Value>>>>>>,
}

/// One entry for each host: its active account, or else the first one that works.
pub(super) fn parse_auth_status_hosts(printed: &str) -> Result<Vec<HostInfo>> {
    let status: Option<AuthStatus> = serde_json::from_str(&attn_rt::golang::tolerant_json(
        printed.as_bytes(),
    ))
    .map_err(|err| Error::caused(format!("parse gh auth status output: {err}"), Cause::Other))?;
    let hosts = status.unwrap_or_default().hosts.unwrap_or_default();
    let hosts = hosts.into_iter().map(|(host, accounts)| {
        let mut selected = HostInfo {
            api_url: map_host_to_api_url(&host, ""),
            host,
            ..HostInfo::default()
        };
        for account in accounts.into_iter().flatten().flatten() {
            if account.get("state").and_then(Value::as_str) != Some("success") {
                continue;
            }
            let active = account.get("active").and_then(Value::as_bool);
            let active = active.unwrap_or_default();
            if !selected.usable || (active && !selected.active) {
                selected.login = login_of(&account);
                (selected.active, selected.usable) = (active, true);
            }
        }
        selected
    });
    Ok(hosts.collect())
}

fn login_of(account: &Map<String, Value>) -> String {
    let user = account.get("user");
    let login = user.and_then(Value::as_str);
    let login = login.or_else(|| account.get("login")?.as_str());
    let login = login.or_else(|| user?.get("login")?.as_str());
    login.unwrap_or_default().into()
}

pub(super) fn map_host_to_api_url(host: &str, api_host: &str) -> String {
    let (host, api_host) = (host.trim(), api_host.trim().trim_end_matches('/'));
    let lower = to_lower(host);
    let on_subdomain = lower == "github.com"
        || lower
            .strip_suffix(".ghe.com")
            .is_some_and(|name| !name.is_empty());
    match (on_subdomain, api_host) {
        (true, "") => format!("https://api.{lower}"),
        (true, api_host) => format!("https://{api_host}"),
        (false, "") => format!("https://{host}/api/v3"),
        (false, api_host) => format!("https://{api_host}/api/v3"),
    }
}
