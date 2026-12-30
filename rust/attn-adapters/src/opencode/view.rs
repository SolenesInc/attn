use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::unixsock::{self, SocketDirKind};
use attn_harness::Error;
use attn_harness::harness::{Move, Reporter, TerminalID, TerminalView};
use attn_rt::files;
use attn_rt::gojson::{self, from_json};
use attn_rt::golang::filepath::{dir, join};
use attn_rt::golang::text::PathError;
use attn_rt::golang::tolerant_json;
use attn_rt::{CancelCtx, random};
use bytes::Bytes;
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{CONTENT_TYPE, HeaderValue, X_CONTENT_TYPE_OPTIONS};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::value::RawValue;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::harness::{Runtime, digest, profile_label};
use super::server::{CALL_LIMIT, write_whole};
use super::{Known, doing, is};

pub(super) const LINK_KIND: &str = "opencode-server";
const LAUNCH_HEADER: &str = "X-Attn-Launch";
/// maxParents in Go: a tripwire, as OpenCode nests a subagent one level under the conversation that started it.
pub(super) const MAX_PARENTS: usize = 8;
const MAX_ROUTE: usize = 1 << 16;
// Not measured: a pause so that a daemon out of file descriptors does not spin.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

/// The socket on which OpenCode's interface in one terminal says what it shows.
pub(super) struct View {
    pub terminal: TerminalID,
    pub socket: String,
    /// Ends the socket and each connection to it.
    pub closed: CancellationToken,
    /// Held while a report is applied, so that the reports of a view are applied in order.
    reports: tokio::sync::Mutex<()>,
}

/// A view with what changes while it is open.
pub(super) struct OpenView {
    pub view: Arc<View>,
    pub profile: String,
    /// The secret of the launch whose reports count.
    pub launch: String,
    /// The conversation that the terminal shows, or empty.
    pub shows: String,
}

from_json! {
    pub(super) struct Route {
        #[serde(rename = "type")]
        pub kind: String,
        #[serde(rename = "sessionID")]
        pub session: String,
    }
}

/// As deep as Go reads JSON.
const MAX_NESTING: usize = 10_000;

/// Whether the text begins with a value that nests deeper than Go reads. It looks no further than to that depth, since an
/// answer of a model is read from each of its brackets on.
fn begins_too_deep(text: &str) -> bool {
    let (mut depth, mut in_string, mut escaped) = (0, false, false);
    for byte in text.trim_start().bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            b'{' | b'[' if !in_string => depth += 1,
            b'}' | b']' if !in_string && depth > 0 => depth -= 1,
            _ => {}
        }
        if depth == 0 || depth > MAX_NESTING {
            break;
        }
    }
    depth > MAX_NESTING
}

/// Go's json.Decoder on a text: the first value in it, and not what follows.
pub(super) fn first_value(text: &str) -> serde_json::Result<&str> {
    if begins_too_deep(text) {
        return Err(serde::de::Error::custom("exceeded max depth"));
    }
    let mut from = serde_json::Deserializer::from_str(text);
    <&RawValue>::deserialize(&mut from).map(RawValue::get)
}

pub(super) fn read_route(body: &[u8]) -> serde_json::Result<Route> {
    gojson::parse(first_value(&tolerant_json(body))?.as_bytes())
}

fn answer(status: StatusCode, said: &str) -> Response<Full<Bytes>> {
    let mut answer = Response::new(Full::new(Bytes::from(format!("{said}\n"))));
    *answer.status_mut() = status;
    let headers = answer.headers_mut();
    let text = HeaderValue::from_static("text/plain; charset=utf-8");
    headers.insert(CONTENT_TYPE, text);
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    answer
}

/// The start of a request's body, or why it did not come.
async fn read_body(mut body: Incoming) -> Result<Vec<u8>, String> {
    let mut read = Vec::new();
    while read.len() < MAX_ROUTE
        && let Some(frame) = body.frame().await
    {
        let frame = frame.map_err(|err| err.to_string())?;
        if let Ok(data) = frame.into_data() {
            read.extend_from_slice(&data);
        }
    }
    read.truncate(MAX_ROUTE);
    Ok(read)
}

impl View {
    #[expect(
        clippy::disallowed_methods,
        reason = "it paces retries of a socket that refuses to accept"
    )]
    async fn serve(self: Arc<Self>, r: Arc<Runtime>, listener: UnixListener) {
        let mut connections = FuturesUnordered::new();
        loop {
            tokio::select! {
                biased;
                () = self.closed.cancelled() => return,
                Some(()) = connections.next() => {}
                accepted = listener.accept() => match accepted {
                    Ok((conn, _)) => connections.push(self.connection(&r, conn)),
                    Err(err) => {
                        r.logf(&format!("the view of terminal {}: accept: {err}", self.terminal));
                        tokio::time::sleep(ACCEPT_RETRY).await;
                    }
                },
            }
        }
    }

    async fn connection(&self, r: &Arc<Runtime>, conn: UnixStream) {
        let service = hyper::service::service_fn(|request| async move {
            Ok::<_, Infallible>(r.answer(&self.terminal, request).await)
        });
        let connection = hyper::server::conn::http1::Builder::new()
            .serve_connection(TokioIo::new(conn), service);
        let _ = connection.await;
    }
}

impl Runtime {
    fn socket_dir(&self) -> String {
        unixsock::socket_dir(SocketDirKind::OpenCodeView, self.host.data_dir())
    }

    pub fn view_socket(&self, terminal: &str) -> String {
        let name = format!("v-{}.sock", digest(terminal, 8));
        join(&[&self.socket_dir(), &name])
    }

    pub fn launch_file(&self, terminal: &str) -> String {
        join(&[&self.dir(), "launches", &digest(terminal, 8)])
    }

    /// Names the launch, which the reports of its interface carry.
    pub async fn new_launch(&self, terminal: &str) -> Result<String, Error> {
        let (launch, file) = (random::hex(16), self.launch_file(terminal));
        files::run(move |fs| {
            unixsock::ensure_private_dir(fs, &dir(&file))?;
            write_whole(fs, &file, &launch)?;
            Ok(launch)
        })
        .await
    }

    pub async fn saved_launch(&self, terminal: &str) -> String {
        let file = self.launch_file(terminal);
        let read = files::run(move |fs| {
            fs.read_to_string(&file)
                .map_err(|err| PathError::new("open", &file, err))
        });
        read.await.unwrap_or_else(|err| {
            self.logf(&format!("the launch of terminal {terminal} is unknown ({err}); its reports are dropped until it relaunches"));
            String::new()
        })
    }

    /// The socket for the reports of the terminal's interface. An open one takes the launch, and moves to the profile.
    pub async fn open_view(
        self: &Arc<Self>,
        terminal: &str,
        profile: &str,
        conversation: &str,
        launch: &str,
    ) -> Result<String, Error> {
        let _changing = self.view_changes.lock().await;
        let records = self.host.records();
        let record = TerminalView {
            terminal: terminal.into(),
            kind: LINK_KIND.into(),
            profile: profile.into(),
        };
        let reused = {
            let mut views = self.views.lock();
            views.get_mut(terminal).map(|open| {
                let moved = open.profile != profile;
                (open.profile, open.launch) = (profile.into(), launch.into());
                if !conversation.is_empty() {
                    open.shows = conversation.into();
                }
                (open.view.socket.clone(), moved)
            })
        };
        if let Some((socket, moved)) = reused {
            if moved {
                records.save_terminal_view(record).await?;
            }
            return Ok(socket);
        }
        let (folder, socket) = (self.socket_dir(), self.view_socket(terminal));
        let at = socket.clone();
        let listener = files::run(move |fs| -> Result<_, Error> {
            unixsock::ensure_private_dir(fs, &folder)?;
            Ok(unixsock::listen_atomically(fs, &at))
        });
        let listener = listener
            .await?
            .and_then(|listener| UnixListener::from_std(listener).map_err(|err| err.to_string()));
        let listener = listener.map_err(|err| {
            doing(format!(
                "open the OpenCode view socket of terminal {terminal}"
            ))(err.into())
        })?;
        let view = Arc::new(View {
            terminal: terminal.into(),
            socket: socket.clone(),
            closed: CancellationToken::new(),
            reports: tokio::sync::Mutex::default(),
        });
        if let Err(err) = records.save_terminal_view(record).await {
            drop(listener);
            remove_file(&socket).await;
            return Err(err);
        }
        let serving = view.clone().serve(self.clone(), listener);
        if !self.host.life().go("opencodeView", serving) {
            remove_file(&socket).await;
            if let Err(err) = records.delete_terminal_view(terminal).await {
                self.logf(&format!("forget the view of terminal {terminal}: {err}"));
            }
            return Err(Known::Stopping.into());
        }
        let open = OpenView {
            view,
            profile: profile.into(),
            launch: launch.into(),
            shows: conversation.into(),
        };
        self.views.lock().insert(terminal.into(), open);
        Ok(socket)
    }

    /// Gives the profile of the view that it closed.
    pub async fn close_view(&self, terminal: &str) -> Option<String> {
        let _changing = self.view_changes.lock().await;
        let OpenView { view, profile, .. } = self.views.lock().remove(terminal)?;
        view.closed.cancel();
        remove_file(&view.socket).await;
        remove_file(&self.launch_file(terminal)).await;
        if let Err(err) = self.host.records().delete_terminal_view(terminal).await {
            self.logf(&format!("forget the view of terminal {terminal}: {err}"));
        }
        Some(profile)
    }

    pub fn views_of(&self, profile: &str) -> Vec<TerminalID> {
        let views = self.views.lock();
        let of_profile = views.iter().filter(|(_, open)| open.profile == profile);
        of_profile.map(|(terminal, _)| terminal.clone()).collect()
    }

    pub fn views_by_profile(&self) -> std::collections::BTreeMap<String, Vec<TerminalID>> {
        let mut by_profile = std::collections::BTreeMap::<_, Vec<_>>::new();
        for (terminal, open) in self.views.lock().iter() {
            let views = by_profile.entry(open.profile.clone()).or_default();
            views.push(terminal.clone());
        }
        by_profile
    }

    /// The terminal that shows the conversation, or empty.
    pub fn showing(&self, profile: &str, root: &str) -> TerminalID {
        let views = self.views.lock();
        let mut views = views.iter();
        let shown = views.find(|(_, open)| open.profile == profile && open.shows == root);
        shown.map_or(TerminalID::new(), |(terminal, _)| terminal.clone())
    }

    async fn answer(
        self: &Arc<Self>,
        terminal: &str,
        request: Request<Incoming>,
    ) -> Response<Full<Bytes>> {
        if request.method() != Method::POST || request.uri().path() != "/route" {
            return answer(StatusCode::NOT_FOUND, "404 page not found");
        }
        let launch = request.headers().get(LAUNCH_HEADER);
        let launch = launch.and_then(|launch| launch.to_str().ok());
        let launch = launch.unwrap_or_default().to_string();
        let route = match read_body(request.into_body()).await {
            Ok(body) => read_route(&body).map_err(|err| err.to_string()),
            Err(err) => Err(err),
        };
        match route {
            Ok(route) => self.report(terminal, launch, route).await,
            Err(err) => answer(StatusCode::BAD_REQUEST, &err),
        }
    }

    /// Applies a report to its end, also when the view closes meanwhile.
    pub(super) async fn report(
        self: &Arc<Self>,
        terminal: &str,
        launch: String,
        route: Route,
    ) -> Response<Full<Bytes>> {
        let stale = Known::Stale.to_string();
        let Some(view) = self.view_of_launch(terminal, &launch) else {
            return answer(StatusCode::CONFLICT, &stale);
        };
        let (done, applied) = oneshot::channel();
        let r = self.clone();
        let applying = async move {
            let shown = {
                let _in_order = view.reports.lock().await;
                r.shown(&view, &launch, route).await
            };
            let _ = done.send(r.outcome(&view, shown));
        };
        if !self.host.life().go("opencodeViewReport", applying) {
            let stopping = Known::Stopping.to_string();
            return answer(StatusCode::SERVICE_UNAVAILABLE, &stopping);
        }
        applied
            .await
            .unwrap_or_else(|_| answer(StatusCode::SERVICE_UNAVAILABLE, "the report was lost"))
    }

    fn outcome(&self, view: &View, shown: Result<(), Error>) -> Response<Full<Bytes>> {
        let Err(err) = shown else {
            let mut done = Response::new(Full::default());
            *done.status_mut() = StatusCode::NO_CONTENT;
            return done;
        };
        if is(&err, Known::Stale) {
            return answer(StatusCode::CONFLICT, &err.to_string());
        }
        self.logf(&format!("the view of terminal {}: {err}", view.terminal));
        let status = if is(&err, Known::NotFound) {
            StatusCode::NOT_FOUND
        } else if is(&err, Known::NestingTooDeep) {
            StatusCode::UNPROCESSABLE_ENTITY
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        answer(status, &err.to_string())
    }

    fn view_of_launch(&self, terminal: &str, launch: &str) -> Option<Arc<View>> {
        let views = self.views.lock();
        let open = views.get(terminal)?;
        let current = !launch.is_empty() && open.launch == launch;
        current.then(|| open.view.clone())
    }

    /// Notes what the interface shows, and tells the daemon when that is another conversation.
    async fn shown(&self, view: &Arc<View>, launch: &str, route: Route) -> Result<(), Error> {
        let current = |open: &&mut OpenView| {
            Arc::ptr_eq(&open.view, view) && !launch.is_empty() && open.launch == launch
        };
        let profile = {
            let mut views = self.views.lock();
            let open = views.get_mut(&view.terminal).filter(current);
            let open = open.ok_or(Known::Stale)?;
            if route.kind != "session" || route.session.is_empty() {
                open.shows.clear();
                return Ok(());
            }
            open.profile.clone()
        };
        let conversation = &route.session;
        let Some(at) = self.server(&profile).state.endpoint() else {
            let profile = profile_label(&profile);
            return Err(format!(
                "no server of profile {profile} answers for conversation {conversation}"
            )
            .into());
        };
        let (ctx, _limit) = CancelCtx::background().with_timeout(CALL_LIMIT);
        let unread = || doing(format!("read conversation {conversation}"));
        let mut info = at.session(&ctx, conversation).await.map_err(unread())?;
        let mut depth = 0;
        while !info.parent.is_empty() {
            if depth == MAX_PARENTS {
                return Err(doing(format!(
                    "conversation {conversation} nests deeper than {MAX_PARENTS}"
                ))(Known::NestingTooDeep.into()));
            }
            info = at.session(&ctx, &info.parent).await.map_err(unread())?;
            depth += 1;
        }
        let previous = {
            let mut views = self.views.lock();
            let open = views.get_mut(&view.terminal).filter(current);
            match open {
                Some(open) if open.shows != info.id => {
                    std::mem::replace(&mut open.shows, info.id.clone())
                }
                _ => return Ok(()),
            }
        };
        let forked = !previous.is_empty() && info.fork.is_some_and(|from| from.session == previous);
        let from = Reporter::Terminal(view.terminal.clone());
        let to = Move {
            conversation: info.id,
            server_confirmed: true,
            forked,
            ..Move::default()
        };
        match self.host.events().moved(&from, to).await {
            Some(settled) => settled(ctx).await,
            None => Ok(()),
        }
    }
}

async fn remove_file(path: &str) {
    let path = path.to_string();
    let _ = files::run(move |fs| fs.remove_file(&path)).await;
}
