use std::collections::HashMap;
use std::sync::Arc;

use attn_protocol::{Command, ResponseField};
use serde::de::DeserializeOwned;
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use serde_json::value::RawValue;

use crate::socket::Conn;
use crate::{BoxFuture, CancelCtx, KeyedOrder, Lifetime, golang};

type Borrowed<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the receiving of commands asks of the daemon.
pub trait Host: Sized + Send + Sync + 'static {
    type Client: Client;

    fn commands(&self) -> &Commands<Self>;
    fn life(&self) -> &Lifetime;
    fn logf(&self, line: &str);
    fn recovering(&self) -> bool;
    fn command_error(&self, client: &Arc<Self::Client>, cmd: &str, error: &str);
    fn hang_up_unannounced(&self, client: &Arc<Self::Client>, reason: &str);
    fn socket_caller<'a>(&'a self, frame: &'a [u8]) -> Borrowed<'a, SocketCaller>;
}

pub trait Client: Send + Sync + 'static {
    fn announced(&self) -> bool;
    fn arrival(&self) -> Arrival;
    fn order(&self) -> &KeyedOrder<String>;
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

#[derive(Debug, Clone, Default)]
pub struct SocketCaller {
    pub session: String,
    pub profile: String,
}

/// How a command runs relative to the client's other commands.
pub enum Way {
    /// The client's next command waits for this one. A handler that starts work which outlives it does so itself, with
    /// `in_order`, `in_order_beside` or the lifetime.
    Holds,
    /// In no order with anything.
    Beside,
    /// Behind the client's earlier commands under the key. With none ahead the client waits for it.
    InOrder(String),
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
    pub code: String,
    pub reason: String,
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

type Check<D, M> =
    Box<dyn for<'a> Fn(&'a D, &'a str, &'a M) -> Borrowed<'a, Result<(), Denied>> + Send + Sync>;

/// Whom a command answers. There is no default, so every registration says it.
pub struct Scope<D: ?Sized, M>(Option<Check<D, M>>);

/// For a command that touches no profile's items. The reason is for the reader of the registration.
pub fn everyone<D: ?Sized, M>(_reason: &'static str) -> Scope<D, M> {
    Scope(None)
}

/// For a command about one profile's items: the check gets the caller's profile.
pub fn within_profile<D: ?Sized, M>(
    check: impl for<'a> Fn(&'a D, &'a str, &'a M) -> Borrowed<'a, Result<(), Denied>>
    + Send
    + Sync
    + 'static,
) -> Scope<D, M> {
    Scope(Some(Box::new(check)))
}

type Refuses<D, M> = fn(&D, &Arc<<D as Host>::Client>, &M, &Refusal);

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
}

impl<D: Host, M> Default for Rules<D, M> {
    fn default() -> Self {
        Rules {
            unlogged: false,
            announces: false,
            refuses: None,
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
    fn refuse(&self, d: &D, client: &Arc<D::Client>, message: &M, refusal: &Refusal) {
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
        if self.recovery == Recovery::Refused && d.recovering() {
            return self.refuse(d, client, &message, &Refusal::Recovering);
        }
        let Arrival { profile, ctx } = client.arrival();
        if let Some(check) = &self.scope.0 {
            let checked = if profile.is_empty() {
                Err(Denied {
                    code: "cross_profile".into(),
                    reason: format!(
                        "command {} requires a selected profile",
                        crate::golang::quote(M::CMD)
                    ),
                })
            } else {
                check(d, &profile, &message).await
            };
            if let Err(denied) = checked {
                return self.refuse(d, client, &message, &Refusal::Denied(denied));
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
            Way::InOrder(key) => in_order(client, &key, handled).await,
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

/// Runs the work in place unless earlier work under the key has not finished, then behind it.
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
    refusal: Option<&'a str>,
}

pub(crate) async fn refuse_frame(conn: &mut Conn, error: &str, refusal: Option<&str>) {
    let _ = conn
        .send(&SocketError {
            ok: false,
            error,
            refusal,
        })
        .await;
}

impl<D: Host, M: Command + DeserializeOwned + Send + Sync + 'static> Socket<D, M> {
    async fn run(&self, d: &Arc<D>, caller: SocketCaller, frame: &[u8], mut conn: Conn) {
        let message: M = match parse(frame) {
            Ok(message) => message,
            Err(error) => return refuse_frame(&mut conn, &error, None).await,
        };
        if let Some(check) = &self.scope.0
            && !caller.profile.is_empty()
            && let Err(denied) = check(d, &caller.profile, &message).await
        {
            return refuse_frame(&mut conn, &denied.reason, Some(&denied.code)).await;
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
}

impl<D: Host> Default for Commands<D> {
    fn default() -> Self {
        Commands {
            app: HashMap::new(),
            socket: HashMap::new(),
        }
    }
}

#[derive(serde::Deserialize)]
struct Peek<'a> {
    #[serde(borrow, default)]
    cmd: Option<&'a RawValue>,
}

fn peek_cmd(frame: &[u8]) -> Result<String, String> {
    let peek: Peek = serde_json::from_slice(frame).map_err(|err| err.to_string())?;
    let cmd: Option<String> = peek
        .cmd
        .map_or(Ok(None), |raw| serde_json::from_str(raw.get()))
        .map_err(|err| err.to_string())?;
    cmd.filter(|cmd| !cmd.is_empty())
        .ok_or_else(|| "missing cmd field".into())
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
    }

    /// For a command whose handler returns its one answer.
    pub fn socket<M, A, F>(
        &mut self,
        handler: impl Fn(Arc<D>, SocketCaller, M) -> F + Send + Sync + 'static,
        scope: Scope<D, M>,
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
        self.socket_conn(answering, scope);
    }

    /// For a command whose handler keeps the connection, such as one that answers for as long as the caller listens.
    pub fn socket_conn<M, F>(
        &mut self,
        handler: impl Fn(Arc<D>, SocketCaller, M, Conn) -> F + Send + Sync + 'static,
        scope: Scope<D, M>,
    ) where
        M: Command + DeserializeOwned + Send + Sync + 'static,
        F: Future<Output = ()> + Send + 'static,
    {
        let handler = Box::new(move |d, caller, message, conn| {
            Box::pin(handler(d, caller, message, conn)) as BoxFuture<()>
        });
        let before = self
            .socket
            .insert(M::CMD, Box::new(Socket { handler, scope }));
        assert!(
            before.is_none(),
            "{} is registered twice for the socket",
            M::CMD
        );
    }

    pub fn names(&self) -> (Vec<&'static str>, Vec<&'static str>) {
        (
            self.app.keys().copied().collect(),
            self.socket.keys().copied().collect(),
        )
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
            None => logs_parse_error(d, client, &cmd, &unserved(&cmd)),
        }
        cmd
    }

    pub(crate) async fn receive_socket(&self, d: &Arc<D>, frame: &[u8], mut conn: Conn) {
        let frame = golang::tolerant_json(frame);
        let frame = frame.as_bytes();
        let cmd = match peek_cmd(frame) {
            Ok(cmd) => cmd,
            Err(error) => return refuse_frame(&mut conn, &error, None).await,
        };
        let Some(command) = self.socket.get(cmd.as_str()) else {
            return refuse_frame(&mut conn, &unserved(&cmd), None).await;
        };
        let caller = d.socket_caller(frame).await;
        command.receive(d, caller, frame, conn).await;
    }
}
