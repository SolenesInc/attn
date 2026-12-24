//! HTTP as Go's http.Client speaks it: the proxies of the environment, the certificates of the system, ten requests at most.

use attn_rt::files;
use reqwest::redirect::Policy;
use reqwest::{Client, ClientBuilder, Error, Proxy};

mod proxies;

pub use proxies::Proxies;

const MOST_REDIRECTS: usize = 9;

/// A client with what `settle` adds. Building one reads the certificates of the system. Where there are none, only a request
/// that needs them fails.
pub async fn client(
    proxies: Proxies,
    settle: impl Fn(ClientBuilder) -> ClientBuilder + Send + 'static,
) -> Result<Client, Error> {
    let builder = move || {
        let proxies = proxies.clone();
        let builder = Client::builder()
            .user_agent("attn")
            .redirect(Policy::limited(MOST_REDIRECTS))
            .proxy(Proxy::custom(move |url| {
                let mut proxy = proxies.proxy_of(url)?.clone();
                if proxy.scheme() == "socks5" {
                    proxy.set_scheme("socks5h").ok()?;
                }
                Some(proxy)
            }));
        settle(builder)
    };
    let built = files::run(move |_| {
        let trusting_nobody = |_| builder().tls_certs_only([]).build();
        builder().build().or_else(trusting_nobody)
    });
    built.await
}
