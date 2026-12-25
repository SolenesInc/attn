use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_protocol::{Command, ResponseField};
use serde::de::DeserializeOwned;
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use serde_json::Value;
use serde_json::value::RawValue;

use crate::socket::Conn;
use crate::{Answered, BoxFuture, CancelCtx, KeyedOrder, Lifetime, golang};

type Borrowed<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the receiving of commands asks of the daemon.
pub trait Host: Sized + Send + Sync + 'static {
    type Client: Client;

    fn commands(&self) -> &Commands<Self>;
    fn life(&self) -> &Lifetime;
    fn logf(&self, line: &str);
    fn recovering(&self) -> bool;
    /// Whether this daemon serves its whole machine, as an outpost does, so that no command is held to a profile.
    fn serves_whole_machine(&self) -> bool;
    fn command_error(&self, client: &Arc<Self::Client>, cmd: &str, error: &str);
    fn hang_up_unannounced(&self, client: &Arc<Self::Client>, reason: &str);
    fn socket_caller<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        frame: &'a [u8],
    ) -> Borrowed<'a, SocketCaller>;
    /// Go's sessionProfileOwner: the profile of the session, or empty when there is none.
    fn session_profile<'a>(&'a self, session: &'a str) -> Borrowed<'a, String>;
    /// Serves a connection whose first frame opens a conversation instead of being a command. None once it has.
    fn converse<'a>(
        self: &'a Arc<Self>,
        _frame: &'a [u8],
        conn: Conn,
    ) -> Borrowed<'a, Option<Conn>> {
        Box::pin(async move { Some(conn) })
    }
    /// Whether the command's place is another machine, which then has answered it, or this daemon has refused it.
    fn forward_socket<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        cmd: &'a str,
        frame: &'a [u8],
        conn: &'a mut Conn,
    ) -> Borrowed<'a, bool>;
}

pub trait Client: Send + Sync + 'static {
    fn announced(&self) -> bool;
    fn arrival(&self) -> Arrival;
    fn order(&self) -> &KeyedOrder<String>;

    /// Why this client may not make the command, whatever it shows.
    fn refusal(&self, _cmd: &str, _frame: &[u8]) -> Option<String> {
        None
    }

    /// Whether the client shows the whole machine, so that no profile bounds its commands.
    fn shows_whole_machine(&self) -> bool {
        false
    }
}

/// What the client was when the command arrived. A handler that runs beside its client reads these and never the client,
/// which may have moved on.
#[derive(Clone)]
pub struct Arrival {
    pub profile: String,
    pub ctx: CancelCtx,
}

pub struct From<D: Host> {
    pub client: Arc<D::Client>,
    pub profile: String,
    pub ctx: CancelCtx,
}

#[derive(Clone)]
pub struct SocketCaller {
    pub session: String,
    pub profile: String,
    /// What the command runs in. It ends with the daemon, and for a caller on another machine with the bridge to it.
    pub ctx: CancelCtx,
}

/// How a command runs relative to the client's other commands.
pub enum Way {
    /// The client's next command waits for this one. A handler that starts work which outlives it does so itself, with
    /// `in_order`, `in_order_beside` or the lifetime.
    Holds,
    /// In no order with anything.
    Beside,
    /// Behind the client's earlier commands under the key, and the client never waits.
    InOrderBeside(String),
}

pub trait Chooses<D: ?Sized, M>: Send + Sync + 'static {
    fn way(&self, d: &D, message: &M) -> Way;
}

macro_rules! always {
    ($name:ident) => {
        pub struct $name;

        impl<D: ?Sized, M> Chooses<D, M> for $name {
            fn way(&self, _: &D, _: &M) -> Way {
                Way::$name
            }
        }
    };
}

always!(Holds);
always!(Beside);

impl<D: ?Sized, M, F: Fn(&D, &M) -> Way + Send + Sync + 'static> Chooses<D, M> for F {
    fn way(&self, d: &D, message: &M) -> Way {
        self(d, message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denied {
    pub reason: String,
    /// The kind that a socket's caller is told beside the reason: one of attn_protocol's REFUSAL constants.
    pub refusal: Option<&'static str>,
}

pub enum Refusal {
    Recovering,
    Denied(Denied),
}

impl Refusal {
    pub fn reason(&self) -> &str {
        match self {
            Refusal::Recovering => "daemon_recovering",
            Refusal::Denied(denied) => &denied.reason,
        }
    }
}

type Check<D, M> = Box<
    dyn for<'a> Fn(&'a Arc<D>, &'a str, &'a M) -> Borrowed<'a, Result<(), Denied>> + Send + Sync,
>;

/// Whom a command answers. There is no default, so every registration says it.
pub struct Scope<D: ?Sized, M> {
    check: Option<Check<D, M>>,
    caller: Option<fn(&M) -> Option<&str>>,
}

/// For a command that touches no profile's items. The reason is for the reader of the registration.
pub fn everyone<D: ?Sized, M>(_reason: &'static str) -> Scope<D, M> {
    Scope {
        check: None,
        caller: None,
    }
}

/// For a command whose handler answers with what the caller's profile holds. A client that shows no profile is refused.
pub fn own_view<D: ?Sized + 'static, M: 'static>() -> Scope<D, M> {
    within_profile(|_, _, _| Box::pin(async { Ok(()) }))
}

/// For a command about one profile's items: the check gets the caller's profile.
pub fn within_profile<D: ?Sized, M>(
    check: impl for<'a> Fn(&'a D, &'a str, &'a M) -> Borrowed<'a, Result<(), Denied>>
    + Send
    + Sync
    + 'static,
) -> Scope<D, M> {
    within_profile_shared(move |d, profile, message| check(d, profile, message))
}

/// The same for a check that calls a machine's part, for which it needs the daemon as its owners hold it.
pub fn within_profile_shared<D: ?Sized, M>(
    check: impl for<'a> Fn(&'a Arc<D>, &'a str, &'a M) -> Borrowed<'a, Result<(), Denied>>
    + Send
    + Sync
    + 'static,
) -> Scope<D, M> {
    Scope {
        check: Some(Box::new(check)),
        caller: None,
    }
}

impl<D: ?Sized, M> Scope<D, M> {
    /// For a socket command that names its caller's session in a field of its own: when the connection tells of no
    /// caller, the check gets that session's profile.
    pub fn caller_in(self, field: fn(&M) -> Option<&str>) -> Scope<D, M> {
        Scope {
            caller: Some(field),
            ..self
        }
    }
}

type Refuses<D, M> = fn(&D, &Arc<<D as Host>::Client>, &M, &Refusal);

type RefusesAfterReading<D, M> =
    for<'a> fn(&'a D, &'a Arc<<D as Host>::Client>, &'a M, &'a Refusal) -> Borrowed<'a, ()>;

struct App<D: Host, M> {
    handler: Box<dyn Fn(Arc<D>, From<D>, M) -> BoxFuture<()> + Send + Sync>,
    way: Box<dyn Chooses<D, M>>,
    scope: Scope<D, M>,
    recovery: Recovery,
    rules: Rules<D, M>,
}

/// What a command gets while the daemon still recovers its terminals. There is no default, so every registration says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    Served,
    Refused,
}

/// What a registration may add. Without them a command is logged, needs the client to have announced itself, and is
/// refused with a command error.
pub struct Rules<D: Host, M> {
    pub unlogged: bool,
    pub announces: bool,
    pub refuses: Option<Refuses<D, M>>,
    /// As `refuses`, for an answer that has to be read first.
    pub refuses_after_reading: Option<RefusesAfterReading<D, M>>,
}

impl<D: Host, M> Default for Rules<D, M> {
    fn default() -> Self {
        Rules {
            unlogged: false,
            announces: false,
            refuses: None,
            refuses_after_reading: None,
        }
    }
}

trait AppCommand<D: Host>: Send + Sync {
    fn receive<'a>(
        &'a self,
        d: &'a Arc<D>,
        client: &'a Arc<D::Client>,
        frame: &'a str,
    ) -> Borrowed<'a, ()>;
}

fn parse<M: Command + DeserializeOwned>(frame: &[u8]) -> Result<M, String> {
    serde_json::from_slice(frame).map_err(|err| format!("unmarshal {}: {err}", M::CMD))
}

fn logs_parse_error<D: Host>(d: &Arc<D>, client: &Arc<D::Client>, cmd: &str, error: &str) {
    d.logf(&format!("WebSocket parse error for cmd={cmd}: {error}"));
    d.command_error(client, cmd, error);
}

fn refuses_unannounced<D: Host>(d: &Arc<D>, client: &Arc<D::Client>, cmd: &str) {
    const REFUSAL: &str = "client must send client_hello first";
    d.logf(&format!("rejecting websocket command {cmd}: {REFUSAL}"));
    d.command_error(client, cmd, REFUSAL);
    d.hang_up_unannounced(client, REFUSAL);
}

impl<D: Host, M: Command + DeserializeOwned + Send + Sync + 'static> App<D, M> {
    async fn refuse(&self, d: &D, client: &Arc<D::Client>, message: &M, refusal: &Refusal) {
        if let Some(refuses) = self.rules.refuses_after_reading {
            return refuses(d, client, message, refusal).await;
        }
        match self.rules.refuses {
            Some(refuses) => refuses(d, client, message, refusal),
            None => d.command_error(client, M::CMD, refusal.reason()),
        }
    }

    async fn run(&self, d: &Arc<D>, client: &Arc<D::Client>, frame: &str) {
        let message: M = match parse(frame.as_bytes()) {
            Ok(message) => message,
            Err(error) => return logs_parse_error(d, client, M::CMD, &error),
        };
        if !self.rules.unlogged {
            d.logf(&format!("WebSocket parsed cmd: {}", M::CMD));
        }
        if !self.rules.announces && !client.announced() {
            return refuses_unannounced(d, client, M::CMD);
        }
        if let Some(refusal) = client.refusal(M::CMD, frame.as_bytes()) {
            return d.command_error(client, M::CMD, &refusal);
        }
        if self.recovery == Recovery::Refused && d.recovering() {
            return self.refuse(d, client, &message, &Refusal::Recovering).await;
        }
        let Arrival { profile, ctx } = client.arrival();
        if let Some(check) = &self.scope.check
            && !client.shows_whole_machine()
            && !d.serves_whole_machine()
        {
            let checked = if profile.is_empty() {
                Err(Denied {
                    reason: format!(
                        "command {} requires a selected profile",
                        crate::golang::quote(M::CMD)
                    ),
                    refusal: None,
                })
            } else {
                check(d, &profile, &message).await
            };
            if let Err(denied) = checked {
                return self
                    .refuse(d, client, &message, &Refusal::Denied(denied))
                    .await;
            }
        }
        let way = self.way.way(d, &message);
        let handled = (self.handler)(
            d.clone(),
            From {
                client: client.clone(),
                profile,
                ctx,
            },
            message,
        );
        match way {
            Way::Holds => handled.await,
            Way::Beside => {
                d.life().go(M::CMD, handled);
            }
            Way::InOrderBeside(key) => in_order_beside(d.life(), client, &key, handled).await,
        }
    }
}

impl<D: Host, M: Command + DeserializeOwned + Send + Sync + 'static> AppCommand<D> for App<D, M> {
    fn receive<'a>(
        &'a self,
        d: &'a Arc<D>,
        client: &'a Arc<D::Client>,
        frame: &'a str,
    ) -> Borrowed<'a, ()> {
        Box::pin(self.run(d, client, frame))
    }
}

/// Runs the work in place unless earlier work under the key has not finished, then behind it. The caller waits for the
/// answers of sends that have none yet.
pub async fn in_order<C: Client>(
    client: &Arc<C>,
    key: &str,
    work: impl Future<Output = ()> + Send + 'static,
) {
    if let Some(work) = client
        .order()
        .queue_behind_running(&key.to_string(), Box::pin(work))
    {
        work.await;
    }
}

/// Runs the work behind earlier work under the key while the caller goes on. Refused by a lifetime that has ended, it runs
/// in place, so nothing queued under the key is lost.
pub async fn in_order_beside<C: Client>(
    life: &Lifetime,
    client: &Arc<C>,
    key: &str,
    work: impl Future<Output = ()> + Send + 'static,
) {
    let Some(runner) = client.order().queue(&key.to_string(), Box::pin(work)) else {
        return;
    };
    if let Err(refused) = life.go_or_hand_back("inOrder", runner.run()) {
        refused.await;
    }
}

/// Starts a send under the key once the work before it has started, while the caller goes on. The send holds its
/// `Answered` until the answer comes; work queued after it under the key waits for that. Refused by a lifetime that has
/// ended, it runs in place.
pub async fn send_in_order<C: Client, F: Future<Output = ()> + Send + 'static>(
    life: &Lifetime,
    client: &Arc<C>,
    key: &str,
    send: impl FnOnce(Answered<String>) -> F + Send + 'static,
) {
    let send = Box::new(move |answered| Box::pin(send(answered)) as BoxFuture<()>);
    let Some(runner) = client.order().send(&key.to_string(), send) else {
        return;
    };
    if let Err(refused) = life.go_or_hand_back("terminalOrder", runner.run()) {
        refused.await;
    }
}

trait SocketCommand<D: Host>: Send + Sync {
    fn receive<'a>(
        &'a self,
        d: &'a Arc<D>,
        caller: SocketCaller,
        frame: &'a [u8],
        conn: Conn,
    ) -> Borrowed<'a, ()>;
}

struct Socket<D: Host, M> {
    handler: Box<dyn Fn(Arc<D>, SocketCaller, M, Conn) -> BoxFuture<()> + Send + Sync>,
    scope: Scope<D, M>,
    recovery: Recovery,
}

pub type PartError = Box<dyn std::error::Error + Send + Sync>;

type RunPart<D, M, R> =
    Arc<dyn Fn(Arc<D>, CancelCtx, M) -> BoxFuture<Result<R, PartError>> + Send + Sync>;
type RunFrame<D> =
    Box<dyn Fn(Arc<D>, CancelCtx, &[u8]) -> BoxFuture<Result<Value, PartError>> + Send + Sync>;

/// Reads a call and its answer as this build does, and gives both as it writes them.
type Reread = fn(&str, &str) -> Result<(Value, Value), serde_json::Error>;

/// What one machine does for the home or for another part of the daemon: the same whether the call came over a bridge.
struct Part<D> {
    read_only: bool,
    reread: Reread,
    typed: Box<dyn Any + Send + Sync>,
    frame: RunFrame<D>,
}

/// The one answer of a socket command: its result under the result's own name, or what `E` says beside `ok: false`.
pub struct Reply<T, E>(pub Result<T, E>);

impl<T: ResponseField + Serialize, E: Serialize> Serialize for Reply<T, E> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Refused<'a, E> {
            ok: bool,
            #[serde(flatten)]
            refusal: &'a E,
        }
        match &self.0 {
            Ok(result) => {
                let mut answer = to.serialize_map(Some(2))?;
                answer.serialize_entry("ok", &true)?;
                answer.serialize_entry(T::FIELD, result)?;
                answer.end()
            }
            Err(refusal) => Refused { ok: false, refusal }.serialize(to),
        }
    }
}

#[derive(Serialize)]
struct SocketError<'a> {
    ok: bool,
    error: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    refusal: Option<&'static str>,
}

pub(crate) async fn refuse_frame(conn: &mut Conn, error: &str) {
    answer_refusal(conn, error, None).await;
}

async fn answer_refusal(conn: &mut Conn, error: &str, refusal: Option<&'static str>) {
    let ok = false;
    let _ = conn.send(&SocketError { ok, error, refusal }).await;
}

impl<D: Host, M: Command + DeserializeOwned + Send + Sync + 'static> Socket<D, M> {
    async fn run(&self, d: &Arc<D>, caller: SocketCaller, frame: &[u8], mut conn: Conn) {
        let message: M = match parse(frame) {
            Ok(message) => message,
            Err(error) => return refuse_frame(&mut conn, &error).await,
        };
        if let Some(check) = &self.scope.check
            && !d.serves_whole_machine()
        {
            let named = match self.scope.caller {
                Some(field) if caller.profile.is_empty() => {
                    d.session_profile(field(&message).unwrap_or_default().trim())
                        .await
                }
                _ => String::new(),
            };
            let profile = if caller.profile.is_empty() {
                &named
            } else {
                &caller.profile
            };
            if !profile.is_empty()
                && let Err(denied) = check(d, profile, &message).await
            {
                return answer_refusal(&mut conn, &denied.reason, denied.refusal).await;
            }
        }
        if self.recovery == Recovery::Refused && d.recovering() {
            return refuse_frame(&mut conn, Refusal::Recovering.reason()).await;
        }
        (self.handler)(d.clone(), caller, message, conn).await;
    }
}

impl<D: Host, M: Command + DeserializeOwned + Send + Sync + 'static> SocketCommand<D>
    for Socket<D, M>
{
    fn receive<'a>(
        &'a self,
        d: &'a Arc<D>,
        caller: SocketCaller,
        frame: &'a [u8],
        conn: Conn,
    ) -> Borrowed<'a, ()> {
        Box::pin(self.run(d, caller, frame, conn))
    }
}

/// Every command the daemon serves, with the one line that says how. A second line for a command on the same route panics
/// at the start, so a daemon with two never runs.
pub struct Commands<D: Host> {
    app: HashMap<&'static str, Box<dyn AppCommand<D>>>,
    socket: HashMap<&'static str, Box<dyn SocketCommand<D>>>,
    parts: HashMap<&'static str, Part<D>>,
    left_out: HashMap<(Route, &'static str), &'static str>,
    /// Commands that a connection answers by itself, before the daemon's commands are open to it.
    by_connection: HashSet<&'static str>,
}

impl<D: Host> Default for Commands<D> {
    fn default() -> Self {
        Commands {
            app: HashMap::new(),
            socket: HashMap::new(),
            parts: HashMap::new(),
            left_out: HashMap::new(),
            by_connection: HashSet::new(),
        }
    }
}

/// Where a command arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Route {
    App,
    Socket,
    /// A part of the work that one machine does, for its own daemon or over a bridge.
    Machine,
}

#[derive(serde::Deserialize)]
struct Peek<'a> {
    #[serde(borrow, default)]
    cmd: Option<&'a RawValue>,
}

pub fn peek_cmd(frame: &[u8]) -> Result<String, String> {
    let peek: Peek = serde_json::from_slice(frame).map_err(|err| err.to_string())?;
    let cmd: Option<String> = peek
        .cmd
        .map_or(Ok(None), |raw| serde_json::from_str(raw.get()))
        .map_err(|err| err.to_string())?;
    cmd.filter(|cmd| !cmd.is_empty())
        .ok_or_else(|| "missing cmd field".into())
}

fn left_out(cmd: &str, instead: &str) -> String {
    format!("{cmd} is not converted: {instead}")
}

fn unserved(cmd: &str) -> String {
    if attn_protocol::COMMANDS.contains(&cmd) {
        format!("{cmd} is not converted: this daemon runs only the commands it has converted")
    } else {
        format!("unknown command: {cmd}")
    }
}

impl<D: Host> Commands<D> {
    pub fn app<M, F>(
        &mut self,
        handler: impl Fn(Arc<D>, From<D>, M) -> F + Send + Sync + 'static,
        way: impl Chooses<D, M>,
        scope: Scope<D, M>,
        recovery: Recovery,
        rules: Rules<D, M>,
    ) where
        M: Command + DeserializeOwned + Send + Sync + 'static,
        F: Future<Output = ()> + Send + 'static,
    {
        assert!(
            scope.caller.is_none(),
            "{} names a caller field, which only a socket command reads",
            M::CMD
        );
        let handler =
            Box::new(move |d, from, message| Box::pin(handler(d, from, message)) as BoxFuture<()>);
        let before = self.app.insert(
            M::CMD,
            Box::new(App {
                handler,
                way: Box::new(way),
                scope,
                recovery,
                rules,
            }),
        );
        assert!(
            before.is_none(),
            "{} is registered twice for the app",
            M::CMD
        );
        self.refuse_left_out_and_served(Route::App, M::CMD);
    }

    /// For a command whose handler returns its one answer.
    pub fn socket<M, A, F>(
        &mut self,
        handler: impl Fn(Arc<D>, SocketCaller, M) -> F + Send + Sync + 'static,
        scope: Scope<D, M>,
        recovery: Recovery,
    ) where
        M: Command + DeserializeOwned + Send + Sync + 'static,
        A: Serialize + Send + Sync + 'static,
        F: Future<Output = A> + Send + 'static,
    {
        let answering = move |d, caller, message, mut conn: Conn| {
            let handled = handler(d, caller, message);
            async move {
                let _ = conn.send(&handled.await).await;
            }
        };
        self.socket_conn(answering, scope, recovery);
    }

    /// For a command whose handler keeps the connection, such as one that answers for as long as the caller listens.
    pub fn socket_conn<M, F>(
        &mut self,
        handler: impl Fn(Arc<D>, SocketCaller, M, Conn) -> F + Send + Sync + 'static,
        scope: Scope<D, M>,
        recovery: Recovery,
    ) where
        M: Command + DeserializeOwned + Send + Sync + 'static,
        F: Future<Output = ()> + Send + 'static,
    {
        let handler = Box::new(move |d, caller, message, conn| {
            Box::pin(handler(d, caller, message, conn)) as BoxFuture<()>
        });
        let before = self.socket.insert(
            M::CMD,
            Box::new(Socket {
                handler,
                scope,
                recovery,
            }),
        );
        assert!(
            before.is_none(),
            "{} is registered twice for the socket",
            M::CMD
        );
        self.refuse_left_out_and_served(Route::Socket, M::CMD);
    }

    /// For the part of a command that runs on the machine it names. A read-only one may be asked again when its bridge ends.
    pub fn machine<M, R, F>(
        &mut self,
        read_only: bool,
        handler: impl Fn(Arc<D>, CancelCtx, M) -> F + Send + Sync + 'static,
    ) where
        M: Command + Serialize + DeserializeOwned + Send + 'static,
        R: Serialize + DeserializeOwned + Send + 'static,
        F: Future<Output = Result<R, PartError>> + Send + 'static,
    {
        let run: RunPart<D, M, R> =
            Arc::new(move |d, ctx, message| Box::pin(handler(d, ctx, message)));
        let typed = run.clone();
        let frame: RunFrame<D> = Box::new(move |d, ctx, frame| {
            let message = parse::<M>(frame);
            let run = run.clone();
            Box::pin(async move { Ok(serde_json::to_value(run(d, ctx, message?).await?)?) })
        });
        let part = Part {
            read_only,
            reread: |call, answer| {
                let call: M = serde_json::from_str(call)?;
                let answer: R = serde_json::from_str(answer)?;
                Ok((serde_json::to_value(call)?, serde_json::to_value(answer)?))
            },
            typed: Box::new(typed),
            frame,
        };
        let before = self.parts.insert(M::CMD, part);
        assert!(before.is_none(), "{} has two machine parts", M::CMD);
        self.refuse_left_out_and_served(Route::Machine, M::CMD);
    }

    pub fn parts(&self) -> impl Iterator<Item = &'static str> {
        self.parts.keys().copied()
    }

    /// The call and the answer of a machine part that another build wrote, as this build writes them again.
    pub fn reread_part(
        &self,
        cmd: &str,
        call: &str,
        answer: &str,
    ) -> Result<(Value, Value), PartError> {
        let part = self.parts.get(cmd).ok_or_else(|| self.no_part(cmd))?;
        Ok((part.reread)(call, answer)?)
    }

    /// Runs a machine part here, for a caller in this daemon.
    pub async fn run_part<M: Command + Send + 'static, R: Send + 'static>(
        &self,
        d: &Arc<D>,
        ctx: CancelCtx,
        message: M,
    ) -> Result<R, PartError> {
        let Some(part) = self.parts.get(M::CMD) else {
            return Err(self.no_part(M::CMD));
        };
        let Some(run) = part.typed.downcast_ref::<RunPart<D, M, R>>() else {
            return Err(format!("{} answers another type", M::CMD).into());
        };
        run(d.clone(), ctx, message).await
    }

    /// Runs a machine part here, for the machine at the other end of a bridge.
    pub async fn receive_part(
        &self,
        d: &Arc<D>,
        ctx: CancelCtx,
        frame: &[u8],
    ) -> Result<Value, PartError> {
        let cmd = peek_cmd(frame)?;
        match self.parts.get(cmd.as_str()) {
            Some(part) => (part.frame)(d.clone(), ctx, frame).await,
            None => Err(self.no_part(&cmd)),
        }
    }

    /// Why no part of this machine runs the command. None when one does.
    pub fn part_missing(&self, cmd: &str) -> Option<PartError> {
        (!self.parts.contains_key(cmd)).then(|| self.no_part(cmd))
    }

    /// Whether the command only reads, so that a call whose bridge ended may run again.
    pub fn part_only_reads(&self, cmd: &str) -> bool {
        self.parts.get(cmd).is_some_and(|part| part.read_only)
    }

    fn no_part(&self, cmd: &str) -> PartError {
        match self.left_out.get(&(Route::Machine, cmd)) {
            Some(instead) => left_out(cmd, instead).into(),
            None => format!("no machine part runs {cmd}").into(),
        }
    }

    /// Commands that a package leaves out on a route, refused with what happens in their place.
    pub fn left_out(&mut self, route: Route, commands: &[&'static str], instead: &'static str) {
        for &cmd in commands {
            let before = self.left_out.insert((route, cmd), instead);
            assert!(before.is_none(), "{cmd} is left out twice on {route:?}");
            self.refuse_left_out_and_served(route, cmd);
        }
    }

    fn refuse_left_out_and_served(&self, route: Route, cmd: &str) {
        let served = match route {
            Route::App => self.app.contains_key(cmd),
            Route::Socket => self.socket.contains_key(cmd),
            Route::Machine => self.parts.contains_key(cmd),
        };
        assert!(
            !(served && self.left_out.contains_key(&(route, cmd))),
            "{cmd} is both served and left out on {route:?}"
        );
    }

    /// A command that no route serves, because a connection answers it by itself.
    pub fn by_connection(&mut self, cmd: &'static str) {
        self.by_connection.insert(cmd);
    }

    /// Whether an app may send the command.
    pub fn takes_from_app(&self, cmd: &str) -> bool {
        self.app.contains_key(cmd) || self.left_out.contains_key(&(Route::App, cmd))
    }

    /// Panics naming every command of `all` that no route serves or leaves out, so a daemon that forgot one never runs.
    pub fn account_for(&self, all: &[&str]) {
        let forgotten: Vec<&str> = all
            .iter()
            .copied()
            .filter(|cmd| {
                !self.app.contains_key(cmd)
                    && !self.socket.contains_key(cmd)
                    && !self.parts.contains_key(cmd)
                    && !self.by_connection.contains(cmd)
                    && !self.left_out.keys().any(|(_, left)| left == cmd)
            })
            .collect();
        assert!(
            forgotten.is_empty(),
            "commands neither served nor left out: {forgotten:?}"
        );
    }

    /// Takes one frame of an app's connection and answers its command's name. The connection's pump awaits it before it
    /// takes the next frame, so everything before a handler starts happens in the order the frames arrived.
    pub async fn receive_app(&self, d: &Arc<D>, client: &Arc<D::Client>, frame: &str) -> String {
        let frame = &golang::tolerant_json(frame.as_bytes());
        let cmd = match peek_cmd(frame.as_bytes()) {
            Ok(cmd) => cmd,
            Err(error) => {
                logs_parse_error(d, client, "", &error);
                return String::new();
            }
        };
        match self.app.get(cmd.as_str()) {
            Some(command) => command.receive(d, client, frame).await,
            None if !client.announced() && attn_protocol::COMMANDS.contains(&cmd.as_str()) => {
                refuses_unannounced(d, client, &cmd)
            }
            None => match self.left_out.get(&(Route::App, cmd.as_str())) {
                Some(instead) => logs_parse_error(d, client, &cmd, &left_out(&cmd, instead)),
                None => logs_parse_error(d, client, &cmd, &unserved(&cmd)),
            },
        }
        cmd
    }

    pub(crate) async fn receive_socket(
        &self,
        d: &Arc<D>,
        ctx: &CancelCtx,
        frame: &[u8],
        mut conn: Conn,
    ) {
        let frame = golang::tolerant_json(frame);
        let frame = frame.as_bytes();
        let cmd = match peek_cmd(frame) {
            Ok(cmd) => cmd,
            Err(error) => return refuse_frame(&mut conn, &error).await,
        };
        if d.forward_socket(ctx, &cmd, frame, &mut conn).await {
            return;
        }
        let Some(command) = self.socket.get(cmd.as_str()) else {
            let refusal = match self.left_out.get(&(Route::Socket, cmd.as_str())) {
                Some(instead) => left_out(&cmd, instead),
                None => unserved(&cmd),
            };
            return refuse_frame(&mut conn, &refusal).await;
        };
        let caller = d.socket_caller(ctx, frame).await;
        command.receive(d, caller, frame, conn).await;
    }
}
