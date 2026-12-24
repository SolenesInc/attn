//! Go's http.Client as attn uses it. One pool of connections serves every client of the process, as in Go.

use std::cell::Cell;
use std::error::Error as _;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime};

use attn_rt::golang::quote;
use attn_rt::golang::text::os_error;
use attn_rt::golang::url;
use attn_rt::{CancelCtx, CtxError, clock, files};
use reqwest::header::{HOST, HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::redirect::Policy;
use reqwest::{Method, Request, Response, Url};
use tokio::sync::{Mutex, OnceCell};
use tokio::time::Instant;
use tower_layer::Layer;
use tower_service::Service;

use crate::error::{Cause, Error};

/// The address of a stand-in for every GitHub host, for tests of the whole daemon.
pub const MOCK_GATEWAY_ENV: &str = "ATTN_MOCK_GH_GATEWAY";

/// From the first byte sent to the last one read, over every connection that a request is sent on.
pub const REQUEST_LIMIT: Duration = Duration::from_secs(30);

/// Go gives up after ten requests.
const REDIRECTS: usize = 9;

/// How long Go keeps a connection that nothing uses.
const UNUSED_LIMIT: Duration = Duration::from_secs(90);

static SHARED: Mutex<Option<Shared>> = Mutex::const_new(None);
static GATEWAY: OnceCell<reqwest::Client> = OnceCell::const_new();

/// GitHub refuses a request without one.
const USER_AGENT: &str = "attn";

const X_FORWARDED_PROTO: HeaderName = HeaderName::from_static("x-forwarded-proto");

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    Pooled,
    Fresh,
}

#[derive(Debug)]
pub struct Fault {
    pub error: Error,
    /// The connection had served an earlier request and the other side reset it.
    pub reset_when_reused: bool,
}

impl From<Error> for Fault {
    fn from(error: Error) -> Fault {
        Fault {
            error,
            reset_when_reused: false,
        }
    }
}

impl From<Fault> for Error {
    fn from(fault: Fault) -> Error {
        fault.error
    }
}

/// The pool counts how long a connection is unused with a clock that stands still while the computer sleeps. The time of
/// the day does not, so after a sleep a new pool replaces the one whose connections may be dead.
struct Shared {
    client: reqwest::Client,
    last_used: SystemTime,
}

async fn shared() -> Result<reqwest::Client, Error> {
    let mut shared = SHARED.lock().await;
    let now = clock::process().wall();
    let client = match shared.take().filter(|kept| kept.is_alive(now)) {
        Some(kept) => kept.client,
        None => build(false).await?,
    };
    *shared = Some(Shared {
        client: client.clone(),
        last_used: now,
    });
    Ok(client)
}

impl Shared {
    fn is_alive(&self, now: SystemTime) -> bool {
        let unused_for = now.duration_since(self.last_used).unwrap_or_default();
        unused_for <= UNUSED_LIMIT
    }
}

tokio::task_local! {
    static CONNECTED: Cell<bool>;
}

/// Tells a request that a connection was opened for it. One that is still being opened when another becomes free does
/// not count.
#[derive(Clone)]
struct Noticed<S>(S);

impl<S, R> Service<R> for Noticed<S>
where
    S: Service<R, Future: Send + 'static>,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<S::Response, S::Error>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), S::Error>> {
        self.0.poll_ready(context)
    }

    fn call(&mut self, address: R) -> Self::Future {
        let opening = self.0.call(address);
        Box::pin(async {
            let opened = opening.await;
            let _ = CONNECTED.try_with(|connected| connected.set(true));
            opened
        })
    }
}

#[derive(Clone)]
struct Notice;

impl<S> Layer<S> for Notice {
    type Service = Noticed<S>;

    fn layer(&self, connector: S) -> Noticed<S> {
        Noticed(connector)
    }
}

/// Reads the certificates of the system.
async fn build(gateway: bool) -> Result<reqwest::Client, Error> {
    let built = files::run(move |_| {
        let mut builder = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connector_layer(Notice)
            .redirect(Policy::limited(REDIRECTS));
        if gateway {
            builder = builder.redirect(Policy::none()).no_proxy();
        }
        builder.build()
    });
    let failed = |err: reqwest::Error| Error::new(format!("create request: {}", innermost(&err)));
    built.await.map_err(failed)
}

pub struct Transport {
    gateway: Option<String>,
}

pub struct Answered {
    pub status: u16,
    pub headers: HeaderMap,
    response: Response,
    reused: bool,
}

impl Transport {
    pub fn from_env() -> Transport {
        let gateway = std::env::var(MOCK_GATEWAY_ENV).ok();
        Transport {
            gateway: gateway.filter(|address| !address.is_empty()),
        }
    }

    pub fn has_gateway(&self) -> bool {
        self.gateway.is_some()
    }

    pub async fn send(
        &self,
        ctx: &CancelCtx,
        connection: Connection,
        method: &Method,
        address: &str,
        headers: &HeaderMap,
        body: Option<String>,
    ) -> Result<Answered, Fault> {
        let client = match (&self.gateway, connection) {
            (Some(_), _) => GATEWAY.get_or_try_init(|| build(true)).await?.clone(),
            (None, Connection::Pooled) => shared().await?,
            (None, Connection::Fresh) => build(false).await?,
        };
        let url = Url::parse(address).map_err(|err| {
            Error::new(format!("create request: parse {}: {err}", quote(address)))
        })?;
        let mut request = Request::new(method.clone(), url);
        *request.headers_mut() = headers.clone();
        *request.body_mut() = body.map(Into::into);
        if let Some(gateway) = &self.gateway {
            through(gateway, &mut request)?;
        }
        let deadline = Instant::now() + REQUEST_LIMIT;
        let asked =
            |address: &str| format!("request failed: {} {}", titled(method), quote(address));
        loop {
            let Some(mut again) = request.try_clone() else {
                return Err(Error::new("create request: its body cannot be sent twice").into());
            };
            *again.timeout_mut() = Some(deadline.saturating_duration_since(Instant::now()));
            let sent = CONNECTED.scope(Cell::new(false), async {
                let answered = client.execute(again).await;
                (answered, !CONNECTED.with(Cell::get))
            });
            let (answered, reused) = tokio::select! {
                biased;
                ended = ctx.done() => return Err(Error::ended(ended).into()),
                sent = sent => sent,
            };
            let err = match answered {
                Ok(response) => {
                    if self.gateway.is_none() {
                        followed(&response).map_err(|err| err.within(&asked(address)))?;
                    }
                    return Ok(Answered {
                        status: response.status().as_u16(),
                        headers: response.headers().clone(),
                        response,
                        reused,
                    });
                }
                Err(err) => err,
            };
            let reused = reused && !err.is_connect();
            if reused && err.is_request() && !is_late(&err) && *method == Method::GET {
                continue;
            }
            let failure = failure(&err, "Client.Timeout exceeded while awaiting headers");
            let last = err.url().filter(|last| **last != *request.url());
            return Err(Fault {
                error: failure.within(&asked(last.map_or(address, Url::as_str))),
                reset_when_reused: reused && reset(&err),
            });
        }
    }
}

impl Answered {
    pub async fn body(self, ctx: &CancelCtx) -> Result<Vec<u8>, Fault> {
        let read = tokio::select! {
            biased;
            ended = ctx.done() => return Err(Error::ended(ended).within("read response").into()),
            read = self.response.bytes() => read,
        };
        read.map(|body| body.to_vec()).map_err(|err| {
            let late = "Client.Timeout or context cancellation while reading body";
            Fault {
                error: failure(&err, late).within("read response"),
                reset_when_reused: self.reused && reset(&err),
            }
        })
    }
}

/// An answer that still sends the request elsewhere names an address that cannot be read.
fn followed(response: &Response) -> Result<(), Error> {
    let to = response.headers().get(LOCATION).map(HeaderValue::as_bytes);
    match (response.status().as_u16(), to) {
        (301 | 302 | 303 | 307 | 308, Some(to)) if !to.is_empty() => {
            let to = String::from_utf8_lossy(to);
            let why = url::Url::parse(&to).err();
            let why = why.unwrap_or_else(|| "it cannot be followed".into());
            let to = quote(&to);
            Err(Error::new(format!(
                "failed to parse Location header {to}: {why}"
            )))
        }
        _ => Ok(()),
    }
}

fn through(gateway: &str, request: &mut Request) -> Result<(), Error> {
    let refused = |what: &str| Error::new(format!("{MOCK_GATEWAY_ENV} is not an address: {what}"));
    let asked = request.url().clone();
    let mut host = asked.host_str().unwrap_or_default().to_string();
    if let Some(port) = asked.port() {
        host = format!("{host}:{port}");
    }
    let mut url =
        Url::parse(&format!("http://{gateway}")).map_err(|err| refused(&err.to_string()))?;
    url.set_path(asked.path());
    url.set_query(asked.query());
    *request.url_mut() = url;
    let header = |text: &str| HeaderValue::from_str(text).map_err(|err| refused(&err.to_string()));
    let headers = request.headers_mut();
    headers.insert(HOST, header(&host)?);
    headers.insert(X_FORWARDED_PROTO, header(asked.scheme())?);
    Ok(())
}

/// Go's urlErrorOp.
fn titled(method: &Method) -> String {
    let (first, rest) = method.as_str().split_at(1);
    first.to_string() + &rest.to_lowercase()
}

/// True when the request took too long, and not when the system gave up on the connection.
fn is_late(err: &reqwest::Error) -> bool {
    err.is_timeout() && system_error(err).is_none()
}

fn failure(err: &reqwest::Error, late: &str) -> Error {
    if is_late(err) {
        let ended = CtxError::DeadlineExceeded;
        return Error::caused(format!("{ended} ({late})"), Cause::Ended(ended));
    }
    Error::new(innermost(err))
}

fn causes(err: &reqwest::Error) -> impl Iterator<Item = &(dyn std::error::Error + 'static)> {
    std::iter::successors(err.source(), |err| (*err).source())
}

fn system_error(err: &reqwest::Error) -> Option<&std::io::Error> {
    let errors = causes(err).filter_map(|err| err.downcast_ref::<std::io::Error>());
    errors.filter(|err| err.raw_os_error().is_some()).last()
}

fn innermost(err: &reqwest::Error) -> String {
    match (system_error(err), causes(err).last()) {
        (Some(system), _) => os_error(system),
        (None, Some(cause)) => cause.to_string(),
        (None, None) => err.to_string(),
    }
}

fn reset(err: &reqwest::Error) -> bool {
    system_error(err).is_some_and(|err| err.raw_os_error() == Some(libc::ECONNRESET))
}
