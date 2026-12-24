//! What attn spends of the requests that GitHub allows in one window.

use std::time::{Duration, SystemTime};

use attn_rt::golang::rfc3339_local;

const ENDPOINTS: [&str; 5] = ["pulls", "reviews", "search", "graphql", "other"];
const STATUSES: [&str; 3] = ["200", "304", "error"];

#[derive(Default)]
pub struct SpendWindow {
    /// When it ends, in seconds since 1970. Zero until GitHub says it.
    pub reset: i64,
    /// By everyone who uses the account.
    pub account_used: Option<i64>,
    requests: [[u64; STATUSES.len()]; ENDPOINTS.len()],
}

pub fn endpoint_of(path: &str) -> &'static str {
    let parts: Vec<&str> = path.split('/').collect();
    let numbered = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let pulls_at = |at: &usize| {
        parts[at - 3] == "repos"
            && !parts[at - 2].is_empty()
            && !parts[at - 1].is_empty()
            && parts[*at] == "pulls"
    };
    let mut pulls = (4..parts.len()).filter(pulls_at).peekable();
    let searched = path.strip_prefix("/api/v3").unwrap_or(path);
    if path.ends_with("/graphql") {
        "graphql"
    } else if searched.starts_with("/search/") {
        "search"
    } else if pulls.peek().is_none() {
        "other"
    } else if pulls.any(|at| matches!(parts[at + 1..], [number, "reviews"] if numbered(number))) {
        "reviews"
    } else {
        "pulls"
    }
}

fn status_of(code: u16) -> usize {
    match code {
        304 => 1,
        ..300 => 0,
        _ => 2,
    }
}

pub fn at(unix: i64) -> SystemTime {
    let seconds = Duration::from_secs(unix.unsigned_abs());
    let moment = if unix < 0 {
        SystemTime::UNIX_EPOCH.checked_sub(seconds)
    } else {
        SystemTime::UNIX_EPOCH.checked_add(seconds)
    };
    moment.unwrap_or(SystemTime::UNIX_EPOCH)
}

impl SpendWindow {
    pub fn count(&mut self, path: &str, code: u16) {
        let endpoint = endpoint_of(path);
        let row = ENDPOINTS.iter().position(|name| *name == endpoint);
        self.requests[row.unwrap_or(ENDPOINTS.len() - 1)][status_of(code)] += 1;
    }

    pub fn line(&self, host: &str, resource: &str) -> String {
        let groups = ENDPOINTS
            .iter()
            .zip(&self.requests)
            .map(|(endpoint, counts)| {
                let counts = STATUSES.iter().zip(counts).filter(|(_, count)| **count > 0);
                let counts: String = counts
                    .map(|(status, count)| format!(" {status}={count}"))
                    .collect();
                format!(
                    "{endpoint}{}",
                    if counts.is_empty() { " 0" } else { &counts }
                )
            });
        let groups: Vec<String> = groups.collect();
        let used = self.account_used.map(|used| used.to_string());
        format!(
            "GitHub spend: host={host} resource={resource} window_end={} account_used={} attn={} ({})",
            rfc3339_local(at(self.reset)),
            used.unwrap_or_else(|| "unknown".into()),
            self.requests.as_flattened().iter().sum::<u64>(),
            groups.join(", ")
        )
    }
}
