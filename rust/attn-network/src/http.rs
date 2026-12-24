//! What the crate asks over HTTP, and the words for what goes wrong.

use std::error::Error;
use std::time::Duration;

use attn_foundation::http::Proxies;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{quote, tolerant_text};
use hyper::ext::ReasonPhrase;
use reqwest::{Client, ClientBuilder, Response};

/// The sum of what Go's client allows: 30 s to connect and 10 s for the TLS handshake.
const CONNECT_WITHIN: Duration = Duration::from_secs(40);

/// A client that opens a connection for each request.
pub async fn client(proxies: Proxies) -> Result<Client, String> {
    let settle = |builder: ClientBuilder| {
        builder
            .http1_only()
            .pool_max_idle_per_host(0)
            .connect_timeout(CONNECT_WITHIN)
    };
    let built = attn_foundation::http::client(proxies, settle).await;
    built.map_err(|err| innermost(&err))
}

/// The code of an answer and the reason its server gave: `404 Not Found`.
pub(crate) fn status_line(answer: &Response) -> String {
    let status = answer.status();
    let given = answer.extensions().get::<ReasonPhrase>();
    let given = given.map(|reason| tolerant_text(reason.as_bytes()).into_owned());
    let reason = given.or_else(|| status.canonical_reason().map(str::to_string));
    let line = format!("{} {}", status.as_u16(), reason.unwrap_or_default());
    line.trim().to_string()
}

/// Go's words for a request that got no answer: `Get "https://…": connection refused`.
pub(crate) fn unanswered(method: &str, url: &str, err: &reqwest::Error) -> String {
    format!("{method} {}: {}", quote(url), innermost(err))
}

pub(crate) fn innermost(err: &(dyn Error + 'static)) -> String {
    let mut last = err;
    loop {
        if let Some(system) = last.downcast_ref::<std::io::Error>()
            && system.raw_os_error().is_some()
        {
            return os_error(system);
        }
        match last.source() {
            Some(source) => last = source,
            None => return last.to_string(),
        }
    }
}

/// At most the first `limit` bytes of an answer.
pub(crate) async fn read_up_to(answer: &mut Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut read = Vec::new();
    while read.len() < limit {
        match answer.chunk().await {
            Ok(Some(chunk)) => read.extend_from_slice(&chunk),
            Ok(None) => break,
            Err(err) => return Err(innermost(&err)),
        }
    }
    read.truncate(limit);
    Ok(read)
}
