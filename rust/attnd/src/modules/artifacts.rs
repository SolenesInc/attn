//! Artifacts: web pages that agents publish. The home keeps every version of one, and serves each artifact from a host name
//! of its own. An outpost has the home answer.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::net::SocketAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Arc;

use attn_foundation::command::{
    ArtifactListArgs, ArtifactPublishArgs, ArtifactShowArgs, ArtifactWithdrawArgs, CODE_BAD_NAME,
    CODE_NOT_FOUND, CODE_NOT_YOURS, CODE_TOO_LARGE, CODE_USAGE, Caller, HandlerError, Refusal,
    Then, refuse,
};
use attn_foundation::setting::ARTIFACTS_ENABLED;
use attn_foundation::{config, shortid};
use attn_links::bridge::{Channel, Conn, NewChannel, RejectReason, Requests};
use attn_network::artifactsnap;
use attn_protocol::{
    ArtifactListResult, ArtifactPublishResult, ArtifactShowResult, ArtifactSummary,
    ArtifactVersionSummary, ArtifactWithdrawResult,
};
use attn_rt::bus::{Event, Filter};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{self, mkdir_all};
use attn_rt::golang::text::{PathError, os_error, to_lower};
use attn_rt::golang::{self, quote, zero_if_null};
use attn_rt::{CancelCtx, gojson};
use attn_store::{Artifact, ArtifactOwner, ArtifactPublish, Kind, StoreError};
use bstr::ByteSlice;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited, StreamBody};
use hyper::body::{Body, Frame, Incoming};
use hyper::header::{
    CACHE_CONTROL, CONTENT_LENGTH, CONTENT_SECURITY_POLICY, CONTENT_TYPE, EXPIRES, HOST,
    HeaderValue, PRAGMA, REFERRER_POLICY, TRANSFER_ENCODING, X_CONTENT_TYPE_OPTIONS,
};
use hyper::{Method, Request, Response, StatusCode, Uri, Version};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::artifact_comments::ReceiverSaid;
use super::artifact_page::{PICK_PATH, with_pick_layer};
use super::module_source::filled;
use crate::daemon::facts::{
    ARTIFACT_CHANGED, SESSION_CLOSED, SESSION_REGISTERED, SESSION_RENAMED, SESSION_REREGISTERED,
    SESSION_TITLE_CHANGED, SESSION_UNREGISTERED,
};
use crate::daemon::websocket::{HttpBody, answer, http_error, normalize_ws_host};
use crate::daemon::{Daemon, End, Features};
use crate::desktops_files::caller_paths::caller_file;
use crate::home::brout::splice;

pub const ARTIFACT_ID_PREFIX: &str = "art-";
pub const ARTIFACT_ADDRESS_START: &str = "attn://artifact/";
const ARTIFACT_CHANNEL: &str = "artifact";
const PUBLISH_PATH: &str = "/publish";
const PUBLISH_META: &str = "attn-artifact-publish";
pub const POLICY: &str =
    "default-src data: blob: 'unsafe-inline' 'unsafe-eval'; form-action 'none'; base-uri 'none'";
const MAX_NAME: usize = 64;
/// Go's own number: the changes that wait for a page that reads slowly.
const CHANGES_WAITING: usize = 8;

pub fn register(f: &mut Features) {
    f.catalog("artifact publish", Daemon::run_artifact_publish);
    f.catalog("artifact list", Daemon::run_artifact_list);
    f.catalog("artifact show", Daemon::run_artifact_show);
    f.catalog("artifact withdraw", Daemon::run_artifact_withdraw);
    f.bridge_channel(End::Home, ARTIFACT_CHANNEL, Daemon::serve_artifact_channel);
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct ArtifactChanged {
    version: i64,
    #[serde(skip_serializing_if = "gojson::is_default")]
    withdrawn: bool,
}

/// What an outpost says of the page that it has the home publish.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Publish {
    #[serde(deserialize_with = "zero_if_null")]
    session: String,
    #[serde(deserialize_with = "zero_if_null")]
    name: String,
    states: Option<Vec<String>>,
    #[serde(deserialize_with = "zero_if_null")]
    width: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct WireRefusal {
    code: String,
    message: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    fix: String,
}

fn artifacts_dir(id: &str) -> String {
    filepath::join(&[&config::data_dir(), "artifacts", id])
}

pub fn artifact_file(id: &str, sha: &str) -> String {
    filepath::join(&[&artifacts_dir(id), &format!("{sha}.html")])
}

fn is_name(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (1..=MAX_NAME).contains(&name.len()) && !name.starts_with('-') && name.bytes().all(plain)
}

fn artifact_name(given: &str, path: &str) -> Result<String, Refusal> {
    if !given.is_empty() {
        return match is_name(given) {
            true => Ok(given.into()),
            false => Err(refuse(
                CODE_BAD_NAME,
                format!(
                    "{} is not an artifact name: lowercase letters, digits and dashes, at most {MAX_NAME}",
                    quote(given)
                ),
            )),
        };
    }
    let base = filepath::base(path);
    let stem = to_lower(base.strip_suffix(filepath::ext(path)).unwrap_or(base));
    let runs = stem.split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit());
    let runs: Vec<&str> = runs.filter(|run| !run.is_empty()).collect();
    let name = runs.join("-");
    let name = name[..name.len().min(MAX_NAME)].trim_matches('-');
    match is_name(name) {
        true => Ok(name.into()),
        false => Err(refuse(
            CODE_BAD_NAME,
            format!(
                "the file name {} gives no artifact name; pass one",
                quote(base)
            ),
        )),
    }
}

fn artifact_states(given: &str) -> Option<Vec<String>> {
    if given.trim().is_empty() {
        return None;
    }
    let states = given.split(',').map(str::trim);
    let states = states.map(|state| state.strip_prefix('#').unwrap_or(state));
    let named = states.filter(|state| !state.is_empty());
    Some(named.map(String::from).collect())
}

fn latest_version(artifact: &Artifact) -> i64 {
    artifact.latest().map_or(0, |latest| latest.version)
}

fn some_width(width: i64) -> Option<i64> {
    (width != 0).then_some(width)
}

fn artifact_summary(a: &Artifact) -> ArtifactSummary {
    let latest = a.latest();
    ArtifactSummary {
        id: a.id.clone(),
        name: a.name.clone(),
        address: format!("{ARTIFACT_ADDRESS_START}{}", a.id),
        owner_seed_id: filled(&a.owner.seed_id),
        owner_session_id: filled(&a.owner.session_id),
        version: latest_version(a),
        bytes: latest.map_or(0, |latest| latest.bytes),
        kept_bytes: a.versions.iter().map(|version| version.bytes).sum(),
        states: latest
            .map(|latest| latest.states.clone())
            .unwrap_or_default(),
        width: latest.and_then(|latest| some_width(latest.width)),
    }
}

fn changed_fact(a: &Artifact) -> Event {
    let changed = ArtifactChanged {
        version: latest_version(a),
        withdrawn: a.withdrawn_at.is_some(),
    };
    Event::with_payload(ARTIFACT_CHANGED, &a.id, &changed)
}

/// Stores the page beside its place first, so that nobody reads half of it.
fn keep(fs: &Fs, id: &str, sha: &str, body: &[u8]) -> Result<(), PathError> {
    mkdir_all(fs, &artifacts_dir(id), 0o700)?;
    let kept = artifact_file(id, sha);
    let staged = format!("{kept}.new");
    let mut how = OpenOptions::new();
    how.write(true).create(true).truncate(true).mode(0o600);
    let file = fs.open(&how, &staged);
    let mut file = file.map_err(|err| PathError::new("open", &staged, err))?;
    let written = file.write_all(body).and_then(|()| files::close(file));
    written.map_err(|err| PathError::new("write", &staged, err))?;
    let renamed = fs.rename(&staged, &kept);
    renamed.map_err(|err| PathError::new("rename", &format!("{staged} {kept}"), err))
}

fn no_artifact_named(named: &str) -> HandlerError {
    refuse(CODE_NOT_FOUND, format!("no artifact {named} among yours")).into()
}

impl Daemon {
    async fn run_artifact_publish(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ArtifactPublishArgs,
    ) -> Result<Then, HandlerError> {
        let asked = caller_file("path", &a.path);
        let (path, _) = self.caller_path(&ctx, &caller, asked).await?;
        let name = artifact_name(&a.name, &path)?;
        let from = path.clone();
        let page = files::outside(move |fs| artifactsnap::snapshot(fs, &from)).await;
        let (body, mut warnings) = page.map_err(|err| format!("artifact publish: {err}"))?;
        if body.len() > artifactsnap::MAX_BYTES {
            let most = artifactsnap::MAX_BYTES;
            return Err(refuse(
                CODE_TOO_LARGE,
                format!(
                    "max_artifact_bytes={most} ({} MiB), and {} with what it loads holds {} bytes",
                    most >> 20,
                    filepath::base(&path),
                    body.len()
                ),
            )
            .into());
        }
        if body.len() > artifactsnap::WARN_BYTES {
            let mib = body.len() as f64 / f64::from(1 << 20);
            warnings.push(format!(
                "the artifact holds {mib:.1} MiB, so it reaches a phone slowly"
            ));
        }
        let publish = Publish {
            session: caller.session.to_string(),
            name,
            states: artifact_states(&a.states),
            width: a.width.unwrap_or_default(),
        };
        let states = publish.states.as_deref().unwrap_or_default();
        let reads_state = |what: &str| body.contains_str(what);
        if !states.is_empty() && !reads_state("location.hash") && !reads_state("hashchange") {
            warnings.push(format!(
                "states {} are given, but the page never reads location.hash, so every state shows the same page",
                states.join(",")
            ));
        }
        let mut result = match self.enrollment_status().is_outpost() {
            true => self.publish_artifact_on_home(&ctx, &publish, body).await?,
            false => self.publish_artifact(publish, body.into()).await?,
        };
        warnings.append(&mut result.warnings);
        result.warnings = warnings;
        let port = self.http_address.get().map(SocketAddr::port);
        let port = port.map_or_else(|| self.ws_port.clone(), |port| port.to_string());
        result.url = format!("http://{}.localhost:{port}/", result.artifact.id);
        Then::answer(&result)
    }

    /// Whom an artifact of the session can belong to. The first owns a new one.
    async fn caller_owners(
        self: &Arc<Self>,
        session: &str,
    ) -> Result<Vec<ArtifactOwner>, HandlerError> {
        if session.is_empty() {
            let how = "an artifact belongs to the seed a session tends or to the session; run this from an agent's session, or pass --session";
            return Err(refuse(CODE_USAGE, how).into());
        }
        let caller = Caller {
            session: session.into(),
            ..Caller::default()
        };
        let tended = self.seeds_tended_by(&caller).await?;
        let stake = self.tended_stake_of(session).await.map(|stake| stake.id);
        let others = tended.into_iter().filter(|id| stake.as_ref() != Some(id));
        let seeds = stake.iter().cloned().chain(others);
        let mut owners: Vec<ArtifactOwner> = seeds
            .map(|seed_id| ArtifactOwner {
                seed_id,
                ..ArtifactOwner::default()
            })
            .collect();
        let itself = ArtifactOwner {
            session_id: session.into(),
            ..ArtifactOwner::default()
        };
        match stake.is_none() && owners.len() > 1 {
            true => owners.insert(0, itself),
            false => owners.push(itself),
        }
        Ok(owners)
    }

    /// The live artifact of that name, if there is one, and whom it belongs to or would belong to.
    async fn live_artifact_named(
        self: &Arc<Self>,
        session: &str,
        name: &str,
    ) -> Result<(Option<Artifact>, ArtifactOwner), HandlerError> {
        let mut owners = self.caller_owners(session).await?;
        let profile = self.session_profile_owner(session).await;
        let store = self.store.for_profile(&profile);
        for owner in &owners {
            match store.live_artifact(owner, name).await {
                Err(err) if err.is(Kind::ArtifactNotFound) => {}
                found => return Ok((Some(found?), owner.clone())),
            }
        }
        Ok((None, owners.swap_remove(0)))
    }

    async fn publish_artifact(
        self: &Arc<Self>,
        publish: Publish,
        body: Bytes,
    ) -> Result<ArtifactPublishResult, HandlerError> {
        if !self.on(&ARTIFACTS_ENABLED) {
            return Err(ARTIFACTS_ENABLED.refusal().into());
        }
        let Publish {
            session,
            name,
            states,
            width,
        } = publish;
        let (_, owner) = self.live_artifact_named(&session, &name).await?;
        let digest = Sha256::digest(&body);
        let sha: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let publishing = ArtifactPublish {
            new_id: shortid::new(ARTIFACT_ID_PREFIX),
            profile_id: self.session_profile_owner(&session).await,
            owner,
            name,
            sha256: sha.clone(),
            bytes: body.len() as i64,
            states: states.clone(),
            width,
            by: session,
            at: self.clock.wall(),
        };
        // The store runs it on the writer's own thread.
        #[allow(clippy::disallowed_methods)]
        let keeping = move |id: &str| {
            let kept = files::here(|fs| keep(fs, id, &sha, &body));
            kept.map_err(|err| StoreError::from(err.to_string()))
        };
        let published = self
            .store
            .publish_artifact(publishing, keeping, changed_fact);
        let (artifact, unchanged) = published.await?;
        let mut warnings = Vec::new();
        if !unchanged {
            self.announce_committed().await;
        } else if let Some(latest) = artifact.latest() {
            let other_states = states.is_some_and(|states| states != latest.states);
            if other_states || width != 0 && width != latest.width {
                warnings.push("the page is the latest version's, so its states and width stay as they were; a version of new bytes takes new ones".into());
            }
        }
        Ok(ArtifactPublishResult {
            artifact: artifact_summary(&artifact),
            unchanged,
            warnings,
            ..ArtifactPublishResult::default()
        })
    }

    async fn artifact_profile(&self, caller: &Caller) -> Result<String, String> {
        match caller.profile.as_str() {
            "" => self.caller_profile(&caller.session).await,
            profile => Ok(profile.into()),
        }
    }

    async fn caller_artifact(
        self: &Arc<Self>,
        caller: &Caller,
        named: &str,
    ) -> Result<Artifact, HandlerError> {
        if !named.starts_with(ARTIFACT_ID_PREFIX) {
            let (found, _) = self.live_artifact_named(&caller.session, named).await?;
            return found.ok_or_else(|| no_artifact_named(named));
        }
        let Ok(profile) = self.artifact_profile(caller).await else {
            return Err(no_artifact_named(named));
        };
        match self.store.for_profile(&profile).artifact(named).await {
            Err(err) if err.is(Kind::ArtifactNotFound) => Err(no_artifact_named(named)),
            Ok(artifact) if artifact.withdrawn_at.is_some() => Err(no_artifact_named(named)),
            found => Ok(found?),
        }
    }

    async fn run_artifact_list(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: ArtifactListArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.artifact_profile(&caller).await?;
        let artifacts = self.store.for_profile(&profile).live_artifacts().await?;
        Then::answer(&ArtifactListResult {
            artifacts: artifacts.iter().map(artifact_summary).collect(),
        })
    }

    async fn run_artifact_show(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ArtifactShowArgs,
    ) -> Result<Then, HandlerError> {
        let artifact = self.caller_artifact(&caller, &a.artifact).await?;
        let versions = artifact.versions.iter().map(|v| ArtifactVersionSummary {
            version: v.version,
            bytes: v.bytes,
            states: v.states.clone(),
            width: some_width(v.width),
            published_by: filled(&v.published_by),
            published_at: golang::rfc3339(v.published_at),
        });
        Then::answer(&ArtifactShowResult {
            artifact: artifact_summary(&artifact),
            versions: versions.collect(),
        })
    }

    async fn may_withdraw_artifact(&self, session: &str, a: &Artifact) -> bool {
        if session.is_empty() || a.versions.iter().any(|v| v.published_by == session) {
            return true;
        }
        if a.owner.seed_id.is_empty() {
            return false;
        }
        let Ok((seed, _)) = self.read_seed(&a.owner.seed_id).await else {
            return false;
        };
        seed.tender.as_ref() == Some(&self.party_of_session(session).await)
    }

    async fn run_artifact_withdraw(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ArtifactWithdrawArgs,
    ) -> Result<Then, HandlerError> {
        let artifact = self.caller_artifact(&caller, &a.artifact).await?;
        if !self.may_withdraw_artifact(&caller.session, &artifact).await {
            let name = &artifact.name;
            return Err(refuse(CODE_NOT_YOURS, format!("artifact {name} is not yours to withdraw: its publisher, the tender of its seed or the user may")).into());
        }
        let now = self.clock.wall();
        let withdrawn = self
            .store
            .withdraw_artifact(&artifact.id, now, changed_fact);
        let withdrawn = withdrawn.await?;
        self.announce_committed().await;
        let dir = artifacts_dir(&artifact.id);
        let gone = dir.clone();
        match files::run(move |fs| fs.remove_dir_all(gone)).await {
            Err(err) if err.kind() != ErrorKind::NotFound => {
                let why = PathError::new("unlinkat", &dir, err);
                self.logf(&format!("artifact withdraw: remove {dir}: {why}"));
            }
            _ => {}
        }
        Then::answer(&ArtifactWithdrawResult {
            artifact: artifact_summary(&withdrawn),
        })
    }
}

/// A host name that an artifact answers: its own, or that of attn's page around it.
pub struct ArtifactHost {
    pub id: String,
    pub page: bool,
}

pub fn artifact_host(host: &str) -> Option<ArtifactHost> {
    let host = normalize_ws_host(host);
    let named = host.strip_suffix(".localhost")?;
    let (id, page) = match named.strip_prefix("attn.") {
        Some(id) => (id, true),
        None => (named, false),
    };
    let body = id.strip_prefix(ARTIFACT_ID_PREFIX)?;
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (!body.is_empty() && body.bytes().all(plain)).then(|| ArtifactHost {
        id: id.into(),
        page,
    })
}

pub fn host_of<B>(request: &Request<B>) -> &str {
    let host = request.headers().get(HOST);
    host.and_then(|host| host.to_str().ok()).unwrap_or_default()
}

pub fn typed_answer(content_type: &'static str, body: impl Into<Bytes>) -> Response<HttpBody> {
    let mut response = answer(StatusCode::OK, body);
    let content_type = HeaderValue::from_static(content_type);
    response.headers_mut().insert(CONTENT_TYPE, content_type);
    response
}

impl Daemon {
    /// Answers a request to an artifact's host name.
    pub async fn answer_artifact_host(
        self: &Arc<Self>,
        request: Request<Incoming>,
        named: ArtifactHost,
    ) -> Response<HttpBody> {
        match self.enrollment_status().is_outpost() {
            true => self.relay_artifact_to_home(request).await,
            false => self.serve_artifact_host(request, named).await,
        }
    }

    async fn serve_artifact_host(
        self: &Arc<Self>,
        request: Request<Incoming>,
        ArtifactHost { id, page }: ArtifactHost,
    ) -> Response<HttpBody> {
        let mut response = match request.uri().path() {
            "/favicon.ico" => answer(StatusCode::NO_CONTENT, ""),
            _ if page => self.serve_artifact_page(request, &id).await,
            _ => self.serve_artifact(&request, &id).await,
        };
        for (name, value) in [
            (CACHE_CONTROL, "no-store, max-age=0"),
            (PRAGMA, "no-cache"),
            (EXPIRES, "0"),
            (X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (REFERRER_POLICY, "no-referrer"),
        ] {
            let value = HeaderValue::from_static(value);
            response.headers_mut().insert(name, value);
        }
        response
    }

    /// The artifact, or the answer that says why there is none.
    pub(super) async fn served_artifact(&self, id: &str) -> Result<Artifact, Response<HttpBody>> {
        if !self.on(&ARTIFACTS_ENABLED) {
            let why = format!("artifacts are off: {}", ARTIFACTS_ENABLED.refusal());
            return Err(http_error(StatusCode::NOT_FOUND, &why));
        }
        match self.store.artifact(id).await {
            Err(err) if err.is(Kind::ArtifactNotFound) => {
                let why = format!("no artifact {id}");
                Err(http_error(StatusCode::NOT_FOUND, &why))
            }
            Err(err) => {
                let why = err.to_string();
                Err(http_error(StatusCode::INTERNAL_SERVER_ERROR, &why))
            }
            Ok(artifact) if artifact.withdrawn_at.is_some() => {
                let why = format!("artifact {} was withdrawn", artifact.name);
                Err(http_error(StatusCode::GONE, &why))
            }
            Ok(artifact) => Ok(artifact),
        }
    }

    async fn serve_artifact(
        self: &Arc<Self>,
        request: &Request<Incoming>,
        id: &str,
    ) -> Response<HttpBody> {
        const ONLY: &str = "an artifact's address only serves the artifact";
        if !matches!(*request.method(), Method::GET | Method::HEAD) {
            return http_error(StatusCode::METHOD_NOT_ALLOWED, ONLY);
        }
        let artifact = match self.served_artifact(id).await {
            Ok(artifact) => artifact,
            Err(refused) => return refused,
        };
        let path = request.uri().path();
        if path == "/events" {
            return self.serve_artifact_events(&artifact);
        }
        let layered = path.strip_prefix(PICK_PATH);
        let version = match path.strip_prefix("/v/").or(layered) {
            None if path == "/" => artifact.latest(),
            None => return http_error(StatusCode::NOT_FOUND, ONLY),
            Some(number) => number.parse().ok().and_then(|n| artifact.version(n)),
        };
        let Some(version) = version else {
            let why = format!(
                "artifact {} has versions 1 to {}",
                artifact.name,
                artifact.versions.len()
            );
            return http_error(StatusCode::NOT_FOUND, &why);
        };
        let file = artifact_file(&artifact.id, &version.sha256);
        let read = files::run(move |fs| {
            fs.read(&file)
                .map_err(|err| PathError::new("open", &file, err))
        });
        let body = match read.await {
            Ok(body) if layered.is_some() => with_pick_layer(&body),
            Ok(body) => body,
            Err(err) => return http_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
        };
        let size = HeaderValue::from(body.len());
        let mut response = typed_answer("text/html; charset=utf-8", body);
        let headers = response.headers_mut();
        headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(POLICY));
        headers.insert("attn-artifact-version", version.version.into());
        headers.insert(CONTENT_LENGTH, size);
        response
    }

    /// Tells a page of the artifact's versions and of who receives comments on it, until the page is gone.
    pub(super) fn serve_artifact_events(self: &Arc<Self>, a: &Artifact) -> Response<HttpBody> {
        let (says, said) = mpsc::channel(1);
        let telling = ArtifactEvents {
            d: self.clone(),
            profile: a.profile_id.clone(),
            id: a.id.clone(),
            page: says,
            receiver: None,
        };
        self.life.go("artifactEvents", async move {
            let _ = telling.tell().await;
        });
        let events = futures_util::stream::unfold(said, |mut said| async {
            let text: Bytes = said.recv().await?;
            Some((Ok(Frame::data(text)), said))
        });
        typed_answer("text/event-stream", "").map(|_| StreamBody::new(events).boxed_unsync())
    }
}

/// The page is gone, or the artifact.
struct Gone;

struct ArtifactEvents {
    d: Arc<Daemon>,
    profile: String,
    id: String,
    page: mpsc::Sender<Bytes>,
    receiver: Option<ReceiverSaid>,
}

impl ArtifactEvents {
    async fn tell(mut self) -> Result<(), Gone> {
        let (changes, mut changed) = mpsc::channel(CHANGES_WAITING);
        let id = self.id.clone();
        let _changes = self
            .d
            .bus
            .subscribe(Filter::from([ARTIFACT_CHANGED]), move |event| {
                if event.subject == id {
                    let _ = changes.try_send(event);
                }
                async {}
            });
        let (wakes, mut woken) = mpsc::channel(1);
        let receivers = Filter::from([
            "garden.seed.*",
            SESSION_REGISTERED,
            SESSION_REREGISTERED,
            SESSION_CLOSED,
            SESSION_UNREGISTERED,
            SESSION_RENAMED,
            SESSION_TITLE_CHANGED,
            "crew.*",
        ]);
        let _receivers = self.d.bus.subscribe(receivers, move |_| {
            let _ = wakes.try_send(());
            async {}
        });
        let artifact = self.artifact().await.ok_or(Gone)?;
        self.say("name", &artifact.name).await?;
        let now = ArtifactChanged {
            version: latest_version(&artifact),
            withdrawn: artifact.withdrawn_at.is_some(),
        };
        self.say_change(now).await?;
        let page = self.page.clone();
        loop {
            tokio::select! {
                () = page.closed() => return Err(Gone),
                () = self.d.life.done().cancelled() => return Err(Gone),
                Some(event) = changed.recv() => {
                    if let Some(change) = self.d.decode_fact(&event) {
                        self.say_change(change).await?;
                    }
                }
                Some(()) = woken.recv() => self.say_receiver().await?,
            }
        }
    }

    async fn artifact(&self) -> Option<Artifact> {
        let store = self.d.store.for_profile(&self.profile);
        store.artifact(&self.id).await.ok()
    }

    async fn say(&self, event: &str, data: &str) -> Result<(), Gone> {
        let text = format!("event: {event}\ndata: {data}\n\n");
        self.page.send(text.into()).await.map_err(|_| Gone)
    }

    async fn say_change(&mut self, change: ArtifactChanged) -> Result<(), Gone> {
        let version = change.version.to_string();
        if change.withdrawn {
            self.say("withdrawn", &version).await?;
            return Err(Gone);
        }
        self.say_receiver().await?;
        self.say("version", &version).await
    }

    async fn say_receiver(&mut self) -> Result<(), Gone> {
        let artifact = self.artifact().await;
        let Some(artifact) = artifact.filter(|artifact| artifact.withdrawn_at.is_none()) else {
            return Ok(());
        };
        let now = self.d.artifact_receiver_said(&artifact).await;
        if self.receiver.as_ref() == Some(&now) {
            return Ok(());
        }
        let data = golang::json(&now).map_err(|_| Gone)?;
        self.receiver = Some(now);
        self.say("receiver", &data).await
    }
}

/// Sends the request over the channel. The answer's body arrives while the home sends it, and the channel closes once the
/// body is dropped.
async fn round_trip_over_channel<B>(
    d: &Daemon,
    ctx: &CancelCtx,
    (channel, requests): (Channel, Requests),
    request: Request<B>,
) -> Result<Response<HttpBody>, String>
where
    B: Body<Data = Bytes> + Send + Unpin + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let (near, far) = UnixStream::pair().map_err(|err| os_error(&err))?;
    let handshake = hyper::client::conn::http1::handshake(TokioIo::new(near)).await;
    let (mut sender, link) = handshake.map_err(|err| err.to_string())?;
    let left = CancellationToken::new();
    let held = left.clone().drop_guard();
    let ctx = ctx.clone();
    d.life.go("artifactRoundTrip", async move {
        let _requests = requests;
        let carrying = async { tokio::join!(link, splice(&ctx, far, channel)) };
        tokio::select! {
            () = left.cancelled() => {}
            _ = carrying => {}
        }
    });
    let answered = sender.send_request(request).await;
    let mut answered = answered.map_err(|err| err.to_string())?;
    answered.headers_mut().remove(TRANSFER_ENCODING);
    Ok(answered.map(|body| {
        let holding = body.map_frame(move |frame| {
            let _ = &held;
            frame
        });
        holding.map_err(Into::into).boxed_unsync()
    }))
}

impl Daemon {
    async fn ask_home_of_artifacts<B>(
        &self,
        ctx: &CancelCtx,
        request: Request<B>,
    ) -> Result<Response<HttpBody>, String>
    where
        B: Body<Data = Bytes> + Send + Unpin + 'static,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let Ok(home) = self.home_conn().await else {
            return Err("the home is unreachable, and artifacts are kept there".into());
        };
        let opened = home.open(ctx, ARTIFACT_CHANNEL, b"").await;
        let opened = opened.map_err(|err| err.to_string())?;
        round_trip_over_channel(self, ctx, opened, request).await
    }

    async fn relay_artifact_to_home(&self, request: Request<Incoming>) -> Response<HttpBody> {
        let (mut head, body) = request.into_parts();
        let path = head.uri.path_and_query().map_or("/", |path| path.as_str());
        head.uri = path.parse::<Uri>().unwrap_or_default();
        head.version = Version::HTTP_11;
        let request = Request::from_parts(head, body);
        let answered = self.ask_home_of_artifacts(self.life.ctx(), request).await;
        answered
            .unwrap_or_else(|err| http_error(StatusCode::BAD_GATEWAY, &format!("artifact: {err}")))
    }

    async fn publish_artifact_on_home(
        &self,
        ctx: &CancelCtx,
        publish: &Publish,
        body: Vec<u8>,
    ) -> Result<ArtifactPublishResult, HandlerError> {
        let meta = golang::json(publish)?;
        let request = Request::builder()
            .method(Method::POST)
            .uri(PUBLISH_PATH)
            .header(HOST, "home")
            .header(PUBLISH_META, meta.as_bytes())
            .body(Full::new(Bytes::from(body)))?;
        let failed = |err: &dyn std::fmt::Display| format!("artifact publish: {err}");
        let answered = self.ask_home_of_artifacts(ctx, request).await;
        let answered = answered.map_err(|err| failed(&err))?;
        let status = answered.status();
        let read = answered.into_body().collect().await;
        let body = read.map_err(|err| failed(&err))?.to_bytes();
        if status == StatusCode::OK {
            return Ok(gojson::parse(&body)?);
        }
        let Ok(refusal) = gojson::parse::<WireRefusal>(&body) else {
            return Err(failed(&format!("the home answered {status}")).into());
        };
        if refusal.code.is_empty() {
            return Err(refusal.message.into());
        }
        Err(Refusal {
            code: refusal.code,
            message: refusal.message,
            fix: refusal.fix,
            arguments: false,
        }
        .into())
    }

    async fn serve_artifact_channel(self: Arc<Self>, outpost: Conn, asked: NewChannel) {
        if self.life.ended() {
            return asked.reject(RejectReason::ResourceShortage, "daemon is stopping");
        }
        if outpost.ctx().err().is_some() {
            return asked.reject(RejectReason::ConnectionFailed, "bridge session ended");
        }
        let d = self.clone();
        self.life.go("artifactRelay", async move {
            let (served, relay) = match UnixStream::pair() {
                Ok(pair) => pair,
                Err(err) => return asked.reject(RejectReason::ResourceShortage, os_error(&err)),
            };
            let (channel, _requests) = asked.accept();
            let service = hyper::service::service_fn(|request| {
                let d = d.clone();
                async move {
                    Ok::<_, std::convert::Infallible>(d.serve_artifact_for_outpost(request).await)
                }
            });
            let serving = hyper::server::conn::http1::Builder::new()
                .keep_alive(false)
                .serve_connection(TokioIo::new(served), service);
            let serving = async {
                let _ = serving.await;
            };
            tokio::join!(serving, splice(outpost.ctx(), relay, channel));
        });
    }

    async fn serve_artifact_for_outpost(
        self: Arc<Self>,
        request: Request<Incoming>,
    ) -> Response<HttpBody> {
        if let Some(named) = artifact_host(host_of(&request)) {
            return self.serve_artifact_host(request, named).await;
        }
        if request.method() != Method::POST || request.uri().path() != PUBLISH_PATH {
            let why = "the artifact channel serves artifacts and publishes";
            return http_error(StatusCode::NOT_FOUND, why);
        }
        let d = self.clone();
        let published = self.to_its_end("artifactPublish", async move {
            d.publish_artifact_of_outpost(request).await
        });
        let (status, text) = match published.await.and_then(|published| published) {
            Ok(result) => (StatusCode::OK, golang::json(&result)),
            Err(err) => {
                let refused = match err.downcast_ref::<Refusal>() {
                    Some(refusal) => WireRefusal {
                        code: refusal.code.clone(),
                        message: refusal.message.clone(),
                        fix: refusal.fix.clone(),
                    },
                    None => WireRefusal {
                        message: err.to_string(),
                        ..WireRefusal::default()
                    },
                };
                (StatusCode::UNPROCESSABLE_ENTITY, golang::json(&refused))
            }
        };
        let text = format!("{}\n", text.unwrap_or_default());
        let mut response = typed_answer("application/json", text);
        *response.status_mut() = status;
        response
    }

    /// Runs the work of a request to its end also when the caller leaves. hyper drops the answer it waits for as soon as
    /// it has read the body and the caller is gone, so the work reads the body too.
    pub(super) async fn to_its_end<T: Send + 'static>(
        &self,
        name: &str,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, HandlerError> {
        let (ended, waiting) = oneshot::channel();
        self.life.go(name, async move {
            let _ = ended.send(work.await);
        });
        Ok(waiting.await.map_err(|_| "daemon is stopping")?)
    }

    async fn publish_artifact_of_outpost(
        self: &Arc<Self>,
        request: Request<Incoming>,
    ) -> Result<ArtifactPublishResult, HandlerError> {
        let meta = request.headers().get(PUBLISH_META);
        let publish = gojson::parse(meta.map(HeaderValue::as_bytes).unwrap_or_default())?;
        let body = Limited::new(request.into_body(), artifactsnap::MAX_BYTES);
        match body.collect().await {
            Ok(body) => self.publish_artifact(publish, body.to_bytes()).await,
            Err(err) if err.is::<LengthLimitError>() => {
                let most = artifactsnap::MAX_BYTES;
                Err(refuse(CODE_TOO_LARGE, format!("max_artifact_bytes={most}")).into())
            }
            Err(err) => Err(err),
        }
    }
}
