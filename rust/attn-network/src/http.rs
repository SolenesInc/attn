//! HTTP as Go's http.Client speaks it: the proxies of the environment, the certificates of the system, ten requests at most.

use std::error::Error;
use std::time::Duration;

use attn_rt::files;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{quote, tolerant_text};
use hyper::ext::ReasonPhrase;
use reqwest::redirect::Policy;
use reqwest::{Client, Proxy, Response};

mod proxies;

pub use proxies::Proxies;

/// The sum of what Go's client allows: 30 s to connect and 10 s for the TLS handshake.
const CONNECT_WITHIN: Duration = Duration::from_secs(40);

const MOST_REDIRECTS: usize = 9;

/// A client that opens a connection for each request. Building one reads the certificates of the system. Where there are
/// none, only a request that needs them fails.
pub async fn client(proxies: Proxies) -> Result<Client, String> {
    let builder = move || {
        let proxies = proxies.clone();
        Client::builder()
            .user_agent("attn")
            .http1_only()
            .redirect(Policy::limited(MOST_REDIRECTS))
            .pool_max_idle_per_host(0)
            .connect_timeout(CONNECT_WITHIN)
            .proxy(Proxy::custom(move |url| {
                let mut proxy = proxies.proxy_of(url)?.clone();
                if proxy.scheme() == "socks5" {
                    proxy.set_scheme("socks5h").ok()?;
                }
                Some(proxy)
            }))
    };
    let built = files::run(move |_| {
        let trusting_nobody = |_| builder().tls_certs_only([]).build();
        builder().build().or_else(trusting_nobody)
    });
    built.await.map_err(|err| innermost(&err))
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
