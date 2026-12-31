//! Brout inside the daemon: when it reads its document, and the address at which every machine serves its API.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use attn_adapters::brout_document::parse_document;
use attn_foundation::http::Proxies;
use attn_foundation::setting::{RETIRED_BROUT_TYPESAFE_KEY, SECRET_IN_KEYCHAIN};
use attn_foundation::{config, setting};
use attn_links::bridge::{Channel, Conn, NewChannel, RejectReason};
use attn_network::answers::serve_answers;
use attn_network::enrollment::Status;
use attn_rt::golang::quote;
use attn_rt::golang::text::os_error;
use attn_rt::{BoxFuture, CancelCtx};
use attn_store::read_secret_in_keychain;
use brout::decision::Request as Question;
use brout::gateway::Gateway;
use brout::router::Decided;
use brout::server::{Server, split_host_port};
use brout::{decision, gateway, provider, server};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{CONTENT_TYPE, HeaderValue, TRANSFER_ENCODING};
use hyper::{Request, Response, StatusCode, Uri, Version};
use hyper_util::rt::TokioIo;
use reqwest::redirect::Policy;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, UnixStream};
use tokio::sync::oneshot;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::prelude::*;
use attnd_api::home::brout_manage::HomeStore;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::home::brout::{BroutClock, splice};
use attnd_base::machines::awaited::home_name;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{End, Features};
use attnd_state::daemon::steps::Step;
use attnd_state::home::brout::{Brout, Endpoint, EndpointState, Listening, Running};

const LISTEN_OFF: &str = "off";

const BRIDGE_BROUT: &str = "brout";

const NOT_READ_YET: &str = "brout.config is not read yet";

// As the client of Brout itself, whose number this is.
const CONNECT_WITHIN: Duration = Duration::from_secs(30);

pub fn register(f: &mut Features) {
    f.step(Step::InitBrout, |d, _| async move {
        d.init_brout();
        Ok(())
    });
    f.step(Step::ReloadBrout, |d, _| async move {
        d.reload_brout().await;
        Ok(())
    });
    f.setting_check(&setting::BROUT_LISTEN, |_, _, value| async move {
        check_brout_listen(&value)
    });
    f.setting_changed(
        [&setting::BROUT_LISTEN, &setting::BROUT_CONFIG],
        |d, _| async move { d.configure_brout_endpoint().await },
    );
    f.bridge_channel(End::Home, BRIDGE_BROUT, Daemon::serve_brout_channel);
}

/// What the keychain answered, for each secret that it was asked for.
#[derive(Default)]
pub struct Fetched {
    typesafe_key: Option<Result<String, String>>,
    secrets: Option<Result<String, String>>,
}

#[methods]
impl Brout {
    pub(super) fn gateway(&self) -> &Arc<Gateway> {
        &self.running().gateway
    }

    fn running(&self) -> &Running {
        self.running
            .get()
            .expect("the daemon makes Brout before anything else starts")
    }

    fn is_generation(&self, generation: u64) -> bool {
        self.load.lock().generation == generation
    }

    /// Why the document does not serve, as the last load left it.
    fn load_failure(&self) -> Option<String> {
        let load = self.load.lock();
        match load.read {
            false => Some(NOT_READ_YET.into()),
            true => load.err.clone(),
        }
    }

    /// Takes the place of the load that runs, if one does.
    pub(super) fn cancel_load(&self) -> u64 {
        let (generation, running) = {
            let mut load = self.load.lock();
            load.generation += 1;
            load.read = true;
            load.loading = false;
            load.err = None;
            (load.generation, load.cancel.take())
        };
        drop(running);
        generation
    }
}

/// The client of the calls to providers. With a proxy setting that is no URL Go fails each call that would take the proxy.
/// Here every call fails, because none may go out past the proxy that the user asked for. On a machine without
/// certificates only the calls that need them fail.
fn provider_client() -> Result<reqwest::Client, (reqwest::Client, String)> {
    provider::client().map_err(|why| {
        let has_certificates = reqwest::Client::builder().no_proxy().build().is_ok();
        let proxy = match has_certificates {
            true => reqwest::Proxy::all("http://127.0.0.1:0").expect("the address is a URL"),
            false => {
                let proxies = Proxies::of_environment();
                reqwest::Proxy::custom(move |url| proxies.proxy_of(url).cloned())
            }
        };
        let trusting_nobody = reqwest::Client::builder()
            .user_agent("brout")
            .redirect(Policy::none())
            .connect_timeout(CONNECT_WITHIN)
            .proxy(proxy)
            .tls_certs_only([])
            .build();
        let client = trusting_nobody.expect("it reads nothing of the machine");
        (client, why)
    })
}

#[methods]
impl Daemon {
    fn init_brout(self: &Arc<Self>) {
        let client = provider_client().unwrap_or_else(|(client, why)| {
            self.logf(&format!("brout: calls to providers can fail: {why}"));
            client
        });
        let gateway = Arc::new(Gateway::new(gateway::Options {
            store: Some(Arc::new(HomeStore(Arc::downgrade(self)))),
            client: Some(client),
            clock: Some(Arc::new(BroutClock(self.clock.clone()))),
            ..gateway::Options::default()
        }));
        let server = Server::new(server::Options::new(gateway.clone()));
        let _ = self.home.brout.running.set(Running { gateway, server });
    }

    /// Reads the document again. What it needs from the keychain it reads beside its caller.
    pub async fn reload_brout(self: &Arc<Self>) {
        self.start_brout_load(true).await;
    }

    /// Reads the document again when the last time failed. A caller that goes away does not end it.
    pub fn retry_failed_brout_load(self: &Arc<Self>) -> BoxFuture<()> {
        let (d, held) = (self.clone(), self.clock.hold());
        let (ended, retried) = oneshot::channel::<()>();
        self.life.go("broutRetry", async move {
            d.start_brout_load(false).await;
            drop((held, ended));
        });
        Box::pin(async move {
            let _ = retried.await;
        })
    }

    async fn start_brout_load(self: &Arc<Self>, force: bool) {
        let brout = &self.home.brout;
        if !self.role.active() {
            if force {
                self.empty_brout().await;
            }
            return;
        }
        let typesafe_key = self.store.setting(RETIRED_BROUT_TYPESAFE_KEY);
        let document = self.store.setting(&setting::BROUT_CONFIG.key);
        let key_in_keychain = typesafe_key == SECRET_IN_KEYCHAIN && document.trim().is_empty();
        let secrets_in_keychain =
            self.store.setting(&setting::BROUT_SECRETS.key) == SECRET_IN_KEYCHAIN;
        let nothing_to_fetch = typesafe_key.is_empty() && !secrets_in_keychain;

        let mut waits = None;
        let (generation, replaced) = {
            let mut load = brout.load.lock();
            if !force && (!load.read || load.err.is_none() || load.loading) {
                return;
            }
            load.generation += 1;
            let mut replaced = None;
            if nothing_to_fetch {
                replaced = load.cancel.take();
                load.loading = false;
            } else if let Some(home) = self.role.context() {
                let (ctx, cancel) = home.with_cancel();
                replaced = load.cancel.replace(cancel);
                load.loading = true;
                if force {
                    load.read = false;
                    load.err = None;
                }
                waits = Some(ctx);
            }
            (load.generation, replaced)
        };
        drop(replaced);
        if nothing_to_fetch {
            let nothing = Fetched::default();
            return self.finish_brout_load(generation, nothing).await;
        }
        let Some(ctx) = waits else {
            return;
        };
        self.configure_brout_endpoint().await;
        let (d, held) = (self.clone(), self.clock.hold());
        let started = self.life.go("broutReload", async move {
            // The keychain may never answer, so only the end of the home or a newer load bounds the wait.
            let fetching = d.fetch_brout_secrets(key_in_keychain, secrets_in_keychain);
            if let Ok(fetched) = ctx.wait(fetching).await {
                d.finish_brout_load(generation, fetched).await;
            }
            drop(held);
        });
        if !started {
            let mut load = brout.load.lock();
            if load.generation == generation {
                load.loading = false;
                load.cancel = None;
            }
        }
    }

    /// A machine that is not the active home keeps no document.
    async fn empty_brout(self: &Arc<Self>) {
        let brout = &self.home.brout;
        let generation = brout.cancel_load();
        {
            let _reloading = brout.reloading.lock().await;
            if brout.is_generation(generation)
                && let Err(why) = brout.gateway().reload().await
            {
                self.logf(&format!("brout: clearing config: {why}"));
            }
        }
        self.configure_brout_endpoint().await;
    }

    async fn fetch_brout_secrets(&self, typesafe_key: bool, secrets: bool) -> Fetched {
        let read = async |wanted: bool, key: &str| match wanted {
            false => None,
            true => {
                let value = read_secret_in_keychain(self.secrets.keychain_daemon_id(), key).await;
                Some(value.map_err(|err| err.to_string()))
            }
        };
        Fetched {
            typesafe_key: read(typesafe_key, RETIRED_BROUT_TYPESAFE_KEY).await,
            secrets: read(secrets, &setting::BROUT_SECRETS.key).await,
        }
    }

    async fn finish_brout_load(self: &Arc<Self>, generation: u64, fetched: Fetched) {
        let brout = &self.home.brout;
        let _reloading = brout.reloading.lock().await;
        if !brout.is_generation(generation) {
            return;
        }
        let (converted, conversion) = self.convert_typesafe_key(fetched.typesafe_key).await;
        {
            let mut load = brout.load.lock();
            if load.generation != generation {
                return;
            }
            load.secrets = converted.map(Ok).or(fetched.secrets);
        }
        let reloaded = brout.gateway().reload().await;
        let mut said = Vec::new();
        {
            let mut load = brout.load.lock();
            load.secrets = None;
            if load.generation != generation {
                return;
            }
            let mut failed = Vec::new();
            if let Err(why) = conversion {
                let why = format!("{RETIRED_BROUT_TYPESAFE_KEY}: {why}");
                match brout.gateway().routing().is_empty() {
                    true => failed.push(why),
                    false => said.push(format!("brout: serving the document while {why}")),
                }
            }
            if let Err(why) = reloaded {
                failed.push(format!("{}: {why}", setting::BROUT_CONFIG.key));
            }
            load.err = (!failed.is_empty()).then(|| failed.join("; "));
            if let Some(err) = &load.err {
                said.push(format!("brout: load: {err}"));
            }
            load.read = true;
            load.loading = false;
            load.cancel = None;
        }
        for line in said {
            self.logf(&line);
        }
        self.configure_brout_endpoint().await;
    }

    /// Why the home cannot say whether Brout decides. None when it can, and on a machine that is not the home.
    pub fn brout_unavailable_reason(&self) -> Option<String> {
        match self.role.active() {
            true => self.home.brout.load_failure(),
            false => None,
        }
    }

    fn brout_home_off(&self) -> Option<EndpointState> {
        if let Some(idle) = self.role.idle_reason() {
            return Some(EndpointState::Error {
                detail: idle.into(),
            });
        }
        let brout = &self.home.brout;
        if let Some(err) = brout.load_failure() {
            return Some(EndpointState::Error { detail: err });
        }
        brout
            .gateway()
            .routing()
            .is_empty()
            .then(|| EndpointState::NoRouting {
                detail: "no routing entry".into(),
            })
    }

    pub fn brout_decides(&self) -> bool {
        self.role.active() && self.brout_home_off().is_none()
    }

    /// Asks the models of the routing list. Cancel `ctx` to end it and still get the attempts that were made.
    pub async fn brout_decide(&self, ctx: &CancellationToken, asked: &Question) -> Decided {
        self.home.brout.gateway().decide(ctx, asked).await
    }

    pub async fn configure_brout_endpoint(self: &Arc<Self>) {
        let endpoint = &self.home.brout.endpoint;
        let _configuring = endpoint.configuring.lock().await;
        let status = self.enrollment_status();
        let address = self.brout_endpoint_address(&status);
        let listens_at = |address: &String| {
            let listening = endpoint.listening.lock();
            listening
                .as_ref()
                .is_some_and(|now| now.address == *address)
        };
        if !address.as_ref().is_ok_and(listens_at) {
            endpoint.stop_listening().await;
        }
        let next = match address {
            Ok(address) => match self.listen_brout(&address).await {
                Ok(bound) if status.is_home() => EndpointState::Serving {
                    text: format!("serving {bound}"),
                },
                Ok(bound) => EndpointState::Serving {
                    text: format!("serving {bound}, forwarding to {}", home_name(&status)),
                },
                Err(detail) => EndpointState::Error { detail },
            },
            Err(off) => off,
        };
        let state = next.state_text();
        let before = std::mem::replace(&mut *endpoint.state.lock(), next.clone());
        if before != next {
            self.logf(&format!("brout endpoint: {state}"));
            self.publish_ephemeral(EphemeralFact::RuntimeSettingChanged {
                key: setting::BROUT_STATE.key.to_string(),
            })
            .await;
        }
    }

    /// Where this machine is to serve Brout's API, or why it does not.
    fn brout_endpoint_address(&self, status: &Status) -> Result<String, EndpointState> {
        if status.is_home() {
            if let Some(off) = self.brout_home_off() {
                return Err(off);
            }
        } else if !copied_brout_routes(&self.setting(&setting::BROUT_CONFIG)) {
            return Err(EndpointState::NoRouting {
                detail: format!("no routing entry at {}", home_name(status)),
            });
        }
        let address = self.brout_listen();
        match address == LISTEN_OFF {
            true => Err(EndpointState::ListenOff {
                detail: format!("{} is off", setting::BROUT_LISTEN.key),
            }),
            false => Ok(address),
        }
    }

    fn brout_listen(&self) -> String {
        let stored = self.store.setting(&setting::BROUT_LISTEN.key);
        let configured = config::brout_listen();
        [stored.trim(), configured.as_str()]
            .into_iter()
            .find(|address| !address.is_empty())
            .unwrap_or(setting::BROUT_LISTEN.default)
            .to_string()
    }

    async fn listen_brout(self: &Arc<Self>, address: &str) -> Result<String, String> {
        let endpoint = &self.home.brout.endpoint;
        if let Some(now) = &*endpoint.listening.lock() {
            return Ok(now.bound.clone());
        }
        let listener = bind(address).await?;
        let bound = listener.local_addr().map_err(|err| os_error(&err))?;
        let bound = SocketAddr::new(bound.ip().to_canonical(), bound.port());
        let listening = Listening {
            address: address.into(),
            bound: bound.to_string(),
            stop: CancellationToken::new(),
            closed: CancellationToken::new(),
        };
        let (stop, closed) = (
            listening.stop.clone(),
            listening.closed.clone().drop_guard(),
        );
        let accepting = self.clone().accept_brout(closed, listener, bound, stop);
        if !self.life.go("broutEndpoint", accepting) {
            return Err("the daemon is stopping".into());
        }
        *endpoint.listening.lock() = Some(listening);
        Ok(bound.to_string())
    }

    /// `closed` comes before the listener, so that it is dropped after it.
    async fn accept_brout(
        self: Arc<Self>,
        closed: DropGuard,
        listener: TcpListener,
        bound: SocketAddr,
        stop: CancellationToken,
    ) {
        loop {
            let accepted = tokio::select! {
                biased;
                () = stop.cancelled() => break,
                () = self.life.done().cancelled() => break,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((conn, _)) => {
                    let _ = conn.set_nodelay(true);
                    self.serve_brout(conn, Daemon::answer_brout_endpoint);
                }
                Err(err) if err.kind() == std::io::ErrorKind::ConnectionAborted => {}
                Err(err) => {
                    let why = os_error(&err);
                    self.logf(&format!(
                        "brout endpoint: stopped accepting at {bound}: accept tcp {bound}: accept: {why}"
                    ));
                    break;
                }
            }
        }
        drop(listener);
        drop(closed);
    }

    async fn answer_brout_endpoint(self: Arc<Self>, asked: Request<Incoming>) -> Answer {
        match self.enrollment_status().is_home() {
            true => self.answer_brout(asked).await,
            false => self.forward_brout(asked).await,
        }
    }

    async fn forward_brout(self: Arc<Self>, asked: Request<Incoming>) -> Answer {
        let name = home_name(&self.enrollment_status());
        let home = match self.home_conn().await {
            Ok(home) => home,
            Err(err) => return unavailable(&err.to_string()),
        };
        let ctx = self.life.ctx();
        let (channel, _requests) = match home.open(ctx, BRIDGE_BROUT, b"").await {
            Ok(opened) => opened,
            Err(err) => {
                return unavailable(&match err.call_rejected() {
                    Some(refused) => format!("{name} refused brout's API: {}", refused.reason),
                    None => self.home_unreachable().message,
                });
            }
        };
        let answered = round_trip_over_channel(ctx, channel, asked).await;
        answered.unwrap_or_else(|_| {
            unavailable(&format!("lost {name} during this call; it may have run"))
        })
    }

    async fn serve_brout_channel(self: Arc<Self>, home: Conn, asked: NewChannel) {
        if self.life.ended() {
            return asked.reject(RejectReason::ResourceShortage, "daemon is stopping");
        }
        if home.ctx().err().is_some() {
            return asked.reject(RejectReason::ConnectionFailed, "bridge session ended");
        }
        let d = self.clone();
        self.life.go("broutStream", async move {
            let (server, relay) = match UnixStream::pair() {
                Ok(pair) => pair,
                Err(err) => return asked.reject(RejectReason::ResourceShortage, os_error(&err)),
            };
            let (channel, _requests) = asked.accept();
            d.serve_brout(server, Daemon::answer_brout);
            splice(home.ctx(), relay, channel).await;
        });
    }

    fn serve_brout<C, F>(
        self: &Arc<Self>,
        conn: C,
        answer: impl Fn(Arc<Daemon>, Request<Incoming>) -> F + Send + Sync + 'static,
    ) where
        C: AsyncRead + AsyncWrite + Unpin + Send + 'static,
        F: Future<Output = Answer> + Send + 'static,
    {
        let d = self.clone();
        self.life.go("broutConnection", async move {
            let serving = serve_answers(conn, |asked| {
                let answering = answer(d.clone(), asked);
                async {
                    answering
                        .await
                        .map(|body| body.map_err(Into::into).boxed_unsync())
                }
            });
            tokio::select! {
                biased;
                () = d.life.done().cancelled() => {}
                () = serving => {}
            }
        });
    }

    pub fn brout_endpoint_state(&self) -> String {
        self.home.brout.endpoint.state.lock().state_text()
    }

    pub fn brout_endpoint_state_json(&self) -> String {
        let state = self.home.brout.endpoint.state.lock().clone();
        if state == EndpointState::Unknown {
            return String::new();
        }
        serde_json::to_string(&state).unwrap_or_default()
    }

    async fn answer_brout(self: Arc<Self>, asked: Request<Incoming>) -> Answer {
        if !self.brout_decides() {
            let reason = self.brout_home_off().map(|off| off.detail().to_string());
            self.retry_failed_brout_load().await;
            let reason = reason
                .filter(|reason| !reason.is_empty())
                .unwrap_or_else(|| "this attn home has no routing entry".into());
            return unavailable(&reason);
        }
        let caller = CancellationToken::new();
        let server = &self.home.brout.running().server;
        server.handle(asked, None, &caller).await
    }
}

#[methods]
impl Endpoint {
    /// Returns once the port is free.
    async fn stop_listening(&self) {
        let listening = self.listening.lock().take();
        if let Some(listening) = listening {
            listening.stop.cancel();
            listening.closed.cancelled().await;
        }
    }
}

pub type Answer = Response<Full<Bytes>>;

/// Binds the first address of the name, IPv4 before IPv6 as in Go.
async fn bind(address: &str) -> Result<TcpListener, String> {
    let found = tokio::net::lookup_host(address).await;
    let mut found: Vec<SocketAddr> = found
        .map_err(|err| format!("listen tcp: lookup {address}: {}", os_error(&err)))?
        .collect();
    found.sort_by_key(SocketAddr::is_ipv6);
    let at = found
        .first()
        .ok_or_else(|| format!("listen tcp: lookup {address}: no such host"))?;
    let bound = TcpListener::bind(at).await;
    bound.map_err(|err| format!("listen tcp {at}: bind: {}", os_error(&err)))
}

fn copied_brout_routes(document: &str) -> bool {
    parse_document(document).is_ok_and(|doc| !doc.routing.is_empty())
}

fn unavailable(reason: &str) -> Answer {
    let status = StatusCode::SERVICE_UNAVAILABLE;
    let err = decision::Error::new(status.as_u16(), "unavailable", reason);
    let mut answer = Response::new(Full::new(Bytes::from(decision::encode(&err))));
    *answer.status_mut() = status;
    let json = HeaderValue::from_static("application/json");
    answer.headers_mut().insert(CONTENT_TYPE, json);
    answer
}

/// Sends the request over the channel and reads the whole answer. Go passes an answer on while it arrives. Brout's is one
/// small JSON object, and reading it first lets a caller hear that the bridge broke in the middle.
async fn round_trip_over_channel(
    ctx: &CancelCtx,
    channel: Channel,
    asked: Request<Incoming>,
) -> Result<Answer, String> {
    let (mut head, body) = asked.into_parts();
    let path = head.uri.path_and_query().map_or("/", |path| path.as_str());
    head.uri = path.parse::<Uri>().map_err(|err| err.to_string())?;
    head.version = Version::HTTP_11;
    let (near, far) = UnixStream::pair().map_err(|err| os_error(&err))?;
    let carrying = splice(ctx, far, channel);
    let asking = async move {
        let (mut sender, link) = hyper::client::conn::http1::handshake(TokioIo::new(near)).await?;
        let answering = async move {
            let answer = sender.send_request(Request::from_parts(head, body)).await?;
            let (mut head, body) = answer.into_parts();
            let body = body.collect().await?.to_bytes();
            head.headers.remove(TRANSFER_ENCODING);
            Ok::<_, hyper::Error>(Response::from_parts(head, Full::new(body)))
        };
        tokio::pin!(answering);
        tokio::select! {
            biased;
            answer = &mut answering => answer,
            _ = link => answering.await,
        }
    };
    tokio::pin!(asking);
    let answer = tokio::select! {
        biased;
        answer = &mut asking => answer,
        () = carrying => asking.await,
    };
    answer.map_err(|err| err.to_string())
}

fn check_brout_listen(value: &str) -> Result<(), String> {
    let value = value.trim();
    let loopback = |host: &str| {
        let ip = host.parse::<IpAddr>();
        host == "localhost" || ip.is_ok_and(|ip| ip.to_canonical().is_loopback())
    };
    let fits = split_host_port(value).is_some_and(|(host, port)| {
        let port = port.parse::<i64>();
        loopback(host) && port.is_ok_and(|port| (0..=65535).contains(&port))
    });
    match fits || value == LISTEN_OFF {
        true => Ok(()),
        false => Err(format!(
            "{} must be a loopback address and port, such as 127.0.0.1:7979, or off: {} is not",
            setting::BROUT_LISTEN.key,
            quote(value)
        )),
    }
}
