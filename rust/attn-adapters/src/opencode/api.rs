use std::collections::{BTreeMap, HashMap, HashSet};

use attn_harness::Error;
use attn_network::http::{innermost, read_up_to, unanswered};
use attn_rt::gojson::{self, Raw, from_json, to_json};
use attn_rt::golang::url::{path_escape, query_escape};
use attn_rt::{CancelCtx, golang};
use reqwest::{Client, Method, Response, StatusCode};
use serde::Serialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use tokio::sync::OnceCell;

use super::Known;

/// maxResponse in Go: a tripwire far past any answer a healthy server gives.
const MAX_RESPONSE: usize = 64 << 20;

const SERVER_USER: &str = "opencode";

/// The server of a profile, as it can be asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub url: String,
    pub password: String,
    pub binary: String,
    pub config: String,
}

async fn client() -> Result<&'static Client, Error> {
    static CLIENT: OnceCell<Client> = OnceCell::const_new();
    let made = CLIENT.get_or_try_init(|| {
        attn_network::http::client(attn_foundation::http::Proxies::of_environment())
    });
    Ok(made.await?)
}

/// The method as Go names it in what it says of a request.
fn in_words(method: &Method) -> String {
    let name = method.as_str();
    let (first, rest) = name.split_at(name.len().min(1));
    first.to_string() + &rest.to_ascii_lowercase()
}

type Query<'a> = BTreeMap<&'a str, String>;

fn encoded(query: &Query) -> String {
    let pairs = query
        .iter()
        .map(|(name, value)| format!("{}={}", query_escape(name), query_escape(value)));
    pairs.collect::<Vec<_>>().join("&")
}

fn session_path(session: &str, rest: &[&str]) -> String {
    let mut path = format!("/api/session/{}", path_escape(session));
    for part in rest {
        path.push('/');
        path.push_str(part);
    }
    path
}

fn json(body: &impl Serialize) -> Result<String, Error> {
    Ok(golang::json(body)?)
}

from_json! {
    #[derive(Clone, PartialEq, Eq, Serialize)]
    pub(super) struct ModelRef {
        #[serde(rename = "providerID")]
        pub provider: String,
        pub id: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub variant: String,
    }

    #[derive(Clone, PartialEq, Eq, Serialize)]
    pub(super) struct Location {
        pub directory: String,
    }

    pub(super) struct Fork {
        #[serde(rename = "sessionID")]
        pub session: String,
    }

    pub(super) struct Metadata {
        pub attn: String,
    }

    pub(super) struct SessionInfo {
        pub id: String,
        #[serde(rename = "parentID")]
        pub parent: String,
        pub fork: Option<Fork>,
        pub model: Option<ModelRef>,
        pub location: Location,
        pub metadata: Metadata,
        pub cost: f64,
        pub tokens: Tokens,
    }

    pub(super) struct Tokens {
        pub input: i64,
        pub output: i64,
        pub reasoning: i64,
        pub cache: CacheTokens,
    }

    pub(super) struct CacheTokens {
        pub read: i64,
        pub write: i64,
    }

    pub(super) struct Generated {
        pub text: String,
        pub tokens: Tokens,
        pub cost: f64,
    }

    pub(super) struct Permission {
        pub id: String,
        #[serde(rename = "sessionID")]
        pub session: String,
        pub action: String,
        pub resources: Vec<String>,
        pub metadata: PermissionMetadata,
    }

    pub(super) struct PermissionMetadata {
        pub required: bool,
    }

    pub(super) struct Form {
        pub id: String,
        #[serde(rename = "sessionID")]
        pub session: String,
        pub title: String,
    }

    struct Interrupted {
        interrupted: bool,
    }

    pub(super) struct InboxItem {
        pub id: String,
    }

    pub(super) struct ServerMessage {
        pub id: String,
        #[serde(rename = "type")]
        pub kind: String,
        pub outcome: String,
        pub error: Option<RunError>,
        pub payload: Text,
        pub text: String,
        pub content: Vec<Content>,
        pub time: MessageTime,
    }

    pub(super) struct Text {
        pub text: String,
    }

    pub(super) struct MessageTime {
        pub created: i64,
        pub completed: i64,
    }

    pub(super) struct Content {
        #[serde(rename = "type")]
        pub kind: String,
        pub text: String,
        pub id: String,
        pub name: String,
        pub state: ToolState,
    }

    pub(super) struct ToolState {
        pub status: String,
        pub content: Vec<Text>, |
        pub input,
        pub error,
    }

    pub(super) struct RunError {
        #[serde(rename = "type")]
        pub kind: String,
        pub message: String,
    }

    struct Answer { |
        data,
    }

    struct PageAnswer {
        cursor: Cursor, |
        data,
    }

    pub(super) struct Cursor {
        pub next: String,
    }

    /// An event of the server, with what it tells still to read.
    pub(super) struct ServerEvent {
        #[serde(rename = "type")]
        pub kind: String, |
        pub data,
    }

    pub(super) struct ServerModel {
        pub id: String,
        #[serde(rename = "providerID")]
        pub provider: String,
        pub name: String,
        pub variants: Vec<Variant>,
    }

    pub(super) struct Variant {
        pub id: String,
    }
}

to_json!(ModelRef, Location);

pub(super) struct Page<T> {
    pub data: Vec<T>,
    pub cursor: Cursor,
}

/// What an answer of the server holds. One that says nothing holds nothing.
fn data_of<T: DeserializeOwned + Default>(answer: &[u8]) -> Result<T, Error> {
    let answer: Answer = gojson::parse(answer)?;
    held(&answer.data)
}

fn held<T: DeserializeOwned + Default>(data: &Raw) -> Result<T, Error> {
    match data.is_present() {
        true => Ok(gojson::parse::<Option<T>>(data.text().as_bytes())?.unwrap_or_default()),
        false => Ok(T::default()),
    }
}

#[derive(Serialize)]
pub(super) struct CreateSession {
    pub id: String,
    pub location: Location,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelRef>,
    pub metadata: BTreeMap<&'static str, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<Rule>,
}

#[derive(Serialize)]
pub(super) struct Rule {
    action: &'static str,
    resource: &'static str,
    effect: &'static str,
}

pub(super) fn everything(effect: &'static str) -> Vec<Rule> {
    vec![Rule {
        action: "*",
        resource: "*",
        effect,
    }]
}

#[derive(Serialize)]
pub(super) struct Message {
    pub id: String,
    pub text: String,
    pub resume: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub delivery: &'static str,
}

impl Permission {
    pub fn detail(&self) -> String {
        match &self.resources[..] {
            [] => self.action.clone(),
            resources => format!("{} {}", self.action, resources.join(", ")),
        }
    }
}

impl ServerMessage {
    pub fn said(&self) -> &str {
        match &self.text[..] {
            "" => &self.payload.text,
            text => text,
        }
    }

    pub fn reply(&self) -> &str {
        let mut texts = self.content.iter().rev().filter(|part| part.kind == "text");
        texts.next().map_or("", |part| &part.text)
    }
}

pub(super) fn why_failed(error: Option<&RunError>) -> String {
    match error {
        None => "the turn failed".into(),
        Some(error) if error.message.is_empty() => error.kind.clone(),
        Some(error) => format!("{}: {}", error.kind, error.message),
    }
}

impl Endpoint {
    fn address(&self, path: &str) -> String {
        self.url.trim_end_matches('/').to_string() + path
    }

    async fn send(
        &self,
        ctx: &CancelCtx,
        method: Method,
        target: &str,
        body: Option<String>,
    ) -> Result<Response, Error> {
        let named = in_words(&method);
        let request = client()
            .await?
            .request(method, target)
            .basic_auth(SERVER_USER, Some(&self.password));
        let request = match body {
            Some(body) => request
                .header("Content-Type", "application/json")
                .body(body),
            None => request,
        };
        match ctx.wait(request.send()).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(err)) => Err(unanswered(&named, target, &err).into()),
            Err(ended) => Err(format!("{named} {}: {ended}", golang::quote(target)).into()),
        }
    }

    async fn call(
        &self,
        ctx: &CancelCtx,
        method: Method,
        path: &str,
        query: &Query<'_>,
        body: Option<String>,
    ) -> Result<Vec<u8>, Error> {
        let mut target = self.address(path);
        if !query.is_empty() {
            target = format!("{target}?{}", encoded(query));
        }
        let mut answer = self.send(ctx, method.clone(), &target, body).await?;
        let status = answer.status();
        let data = ctx.wait(read_up_to(&mut answer, MAX_RESPONSE)).await??;
        match status {
            StatusCode::NOT_FOUND => Err(Known::NotFound.into()),
            StatusCode::UNAUTHORIZED => Err("the server refused attn's password".into()),
            status if status.is_success() => Ok(data),
            status => {
                let said = golang::tolerant_text(&data);
                let (code, said) = (status.as_u16(), said.trim());
                Err(format!("{method} {path}: HTTP {code}: {said}").into())
            }
        }
    }

    async fn page<T: DeserializeOwned>(
        &self,
        ctx: &CancelCtx,
        path: &str,
        query: &Query<'_>,
    ) -> Result<Page<T>, Error> {
        let answer = self.call(ctx, Method::GET, path, query, None).await?;
        let answer: PageAnswer = gojson::parse(&answer)?;
        Ok(Page {
            data: held(&answer.data)?,
            cursor: answer.cursor,
        })
    }

    async fn data<T: DeserializeOwned + Default>(
        &self,
        ctx: &CancelCtx,
        path: &str,
    ) -> Result<T, Error> {
        let query = Query::new();
        data_of(&self.call(ctx, Method::GET, path, &query, None).await?)
    }

    async fn post(
        &self,
        ctx: &CancelCtx,
        path: &str,
        body: &impl Serialize,
    ) -> Result<Vec<u8>, Error> {
        let body = Some(json(body)?);
        self.call(ctx, Method::POST, path, &Query::new(), body)
            .await
    }

    /// Whether the server answers.
    pub async fn verify(&self, ctx: &CancelCtx) -> Result<(), Error> {
        let sessions = "/api/session";
        self.call(ctx, Method::GET, sessions, &Query::new(), None)
            .await?;
        Ok(())
    }

    pub async fn session(&self, ctx: &CancelCtx, id: &str) -> Result<SessionInfo, Error> {
        self.data(ctx, &session_path(id, &[])).await
    }

    pub async fn create_session(
        &self,
        ctx: &CancelCtx,
        req: &CreateSession,
    ) -> Result<SessionInfo, Error> {
        data_of(&self.post(ctx, "/api/session", req).await?)
    }

    pub async fn archive(&self, ctx: &CancelCtx, session: &str) -> Result<(), Error> {
        let body = Some(json(&BTreeMap::from([("archived", true)]))?);
        let path = session_path(session, &[]);
        self.call(ctx, Method::PATCH, &path, &Query::new(), body)
            .await?;
        Ok(())
    }

    /// Every conversation whose field has that value.
    pub async fn sessions(
        &self,
        ctx: &CancelCtx,
        field: &str,
        value: &str,
    ) -> Result<Vec<SessionInfo>, Error> {
        let mut query = Query::from([(field, value.to_string())]);
        let mut all = Vec::new();
        loop {
            let page: Page<SessionInfo> = self.page(ctx, "/api/session", &query).await?;
            let more = !page.cursor.next.is_empty() && !page.data.is_empty();
            all.extend(page.data);
            if !more {
                return Ok(all);
            }
            query.insert("cursor", page.cursor.next);
        }
    }

    pub async fn delete_session(&self, ctx: &CancelCtx, session: &str) -> Result<(), Error> {
        let path = session_path(session, &[]);
        self.call(ctx, Method::DELETE, &path, &Query::new(), None)
            .await?;
        Ok(())
    }

    pub async fn generate(
        &self,
        ctx: &CancelCtx,
        session: &str,
        prompt: &str,
    ) -> Result<Generated, Error> {
        let path = session_path(session, &["generate"]);
        let body = BTreeMap::from([("prompt", prompt)]);
        data_of(&self.post(ctx, &path, &body).await?)
    }

    pub async fn synthetic(
        &self,
        ctx: &CancelCtx,
        session: &str,
        message: &Message,
    ) -> Result<(), Error> {
        self.post(ctx, &session_path(session, &["synthetic"]), message)
            .await?;
        Ok(())
    }

    pub async fn prompt(
        &self,
        ctx: &CancelCtx,
        session: &str,
        message: &Message,
    ) -> Result<(), Error> {
        self.post(ctx, &session_path(session, &["prompt"]), message)
            .await?;
        Ok(())
    }

    /// The conversations that run a turn.
    pub async fn active(&self, ctx: &CancelCtx) -> Result<HashSet<String>, Error> {
        let running: HashMap<String, IgnoredAny> = self.data(ctx, "/api/session/active").await?;
        Ok(running.into_keys().collect())
    }

    pub async fn permissions(
        &self,
        ctx: &CancelCtx,
        session: &str,
    ) -> Result<Vec<Permission>, Error> {
        self.data(ctx, &session_path(session, &["permission"]))
            .await
    }

    pub async fn allow_once(&self, ctx: &CancelCtx, asked: &Permission) -> Result<(), Error> {
        let id = path_escape(&asked.id);
        let path = session_path(&asked.session, &["permission", &id, "reply"]);
        self.post(ctx, &path, &BTreeMap::from([("decision", "once")]))
            .await?;
        Ok(())
    }

    pub async fn forms(&self, ctx: &CancelCtx, session: &str) -> Result<Vec<Form>, Error> {
        self.data(ctx, &session_path(session, &["form"])).await
    }

    pub async fn interrupt(&self, ctx: &CancelCtx, session: &str) -> Result<bool, Error> {
        let path = session_path(session, &["interrupt"]);
        let query = Query::from([("resume", "false".to_string())]);
        let data = self
            .call(ctx, Method::POST, &path, &query, Some("{}".into()))
            .await?;
        let answer: Interrupted = gojson::parse(&data)?;
        Ok(answer.interrupted)
    }

    pub async fn compact(&self, ctx: &CancelCtx, session: &str, id: &str) -> Result<(), Error> {
        let path = session_path(session, &["compact"]);
        self.post(ctx, &path, &BTreeMap::from([("id", id)])).await?;
        Ok(())
    }

    pub async fn inbox(&self, ctx: &CancelCtx, session: &str) -> Result<Vec<InboxItem>, Error> {
        self.data(ctx, &session_path(session, &["inbox"])).await
    }

    /// One page of a conversation's messages, of one kind or of each when that is empty. The cursor holds the order.
    pub async fn messages(
        &self,
        ctx: &CancelCtx,
        session: &str,
        order: &str,
        cursor: &str,
        kind: &str,
        limit: usize,
    ) -> Result<Page<ServerMessage>, Error> {
        let mut query = Query::from([("limit", limit.to_string())]);
        match cursor {
            "" => query.insert("order", order.into()),
            cursor => query.insert("cursor", cursor.into()),
        };
        if !kind.is_empty() {
            query.insert("type", kind.into());
        }
        self.page(ctx, &session_path(session, &["message"]), &query)
            .await
    }

    pub async fn last(
        &self,
        ctx: &CancelCtx,
        session: &str,
        kind: &str,
    ) -> Result<Option<ServerMessage>, Error> {
        let page = self.messages(ctx, session, "desc", "", kind, 1).await?;
        Ok(page.data.into_iter().next())
    }

    pub async fn models(&self, ctx: &CancelCtx) -> Result<Vec<ServerModel>, Error> {
        self.data(ctx, "/api/model").await
    }

    pub async fn reload(&self, ctx: &CancelCtx) -> Result<(), Error> {
        let path = "/api/location/reload";
        self.call(ctx, Method::POST, path, &Query::new(), None)
            .await?;
        Ok(())
    }

    pub async fn events(&self, ctx: &CancelCtx) -> Result<Lines, Error> {
        let target = self.address("/api/event");
        let answer = self.send(ctx, Method::GET, &target, None).await?;
        match answer.status() {
            StatusCode::OK => Ok(Lines::new(answer)),
            status => Err(format!("HTTP {}", status.as_u16()).into()),
        }
    }
}

/// maxEventLine in Go: a tripwire far past the largest event a 2.5.1 server sent in a turn (a tool's whole output).
const MAX_EVENT_LINE: usize = 16 << 20;

/// The lines of an answer that does not end, as Go's bufio.Scanner splits them.
pub(super) struct Lines {
    answer: Response,
    split: LineSplit,
    ended: Option<Option<Error>>,
}

impl Lines {
    fn new(answer: Response) -> Lines {
        Lines {
            answer,
            split: LineSplit::default(),
            ended: None,
        }
    }

    /// The next line, or how the answer ended: with no error when the server closed it.
    pub async fn next(&mut self, ctx: &CancelCtx) -> Result<Vec<u8>, Option<Error>> {
        loop {
            if let Some(line) = self.split.line() {
                return Ok(line);
            }
            if let Some(ended) = self.ended.take() {
                return match self.split.rest() {
                    Some(line) => {
                        self.ended = Some(ended);
                        Ok(line)
                    }
                    None => Err(ended),
                };
            }
            if self.split.waiting() >= MAX_EVENT_LINE {
                return Err(Some("bufio.Scanner: token too long".into()));
            }
            match ctx.wait(self.answer.chunk()).await {
                Ok(Ok(Some(chunk))) => self.split.add(&chunk),
                Ok(Ok(None)) => self.ended = Some(None),
                Ok(Err(err)) => self.ended = Some(Some(innermost(&err).into())),
                Err(ended) => self.ended = Some(Some(ended.into())),
            }
        }
    }
}

#[derive(Default)]
struct LineSplit {
    read: Vec<u8>,
    taken: usize,
    searched: usize,
}

impl LineSplit {
    fn add(&mut self, chunk: &[u8]) {
        self.read.drain(..self.taken);
        self.searched -= self.taken;
        self.taken = 0;
        self.read.extend_from_slice(chunk);
    }

    fn waiting(&self) -> usize {
        self.read.len() - self.taken
    }

    fn line(&mut self) -> Option<Vec<u8>> {
        let unsearched = self.read[self.searched..].iter();
        let Some(length) = unsearched.clone().position(|byte| *byte == b'\n') else {
            self.searched = self.read.len();
            return None;
        };
        let end = self.searched + length;
        let line = without_return(&self.read[self.taken..end]);
        (self.taken, self.searched) = (end + 1, end + 1);
        Some(line)
    }

    /// What follows the last line end.
    fn rest(&mut self) -> Option<Vec<u8>> {
        let rest = &self.read[self.taken..];
        let line = (!rest.is_empty()).then(|| without_return(rest));
        self.taken = self.read.len();
        self.searched = self.taken;
        line
    }
}

fn without_return(line: &[u8]) -> Vec<u8> {
    line.strip_suffix(b"\r").unwrap_or(line).to_vec()
}
