use std::io::ErrorKind;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::{RefusedError, SESSION_KIND_CHAT, SESSION_KIND_TERMINAL};
use attn_foundation::who::MemberKey;
use attn_garden::crew::{
    HeldSeed, MAX_HELD_SEEDS, Member, PlotReady, Priming, charter_written, sort_handoff_names,
};
use attn_garden::garden::{held, plots_of};
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_WRONG_STATE};
use attn_protocol::{
    CrewStartMessage, CrewStartResult, CrewStartResultMessage, SessionID, SessionKind,
    SpawnSessionMessage,
};
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::{PathError, to_lower};
use attn_rt::golang::{filepath, quote, tolerant_text};
use attn_rt::receive::{Beside, From, Recovery, Refusal, Rules, within_profile};
use attn_rt::{BoxFuture, CancelCtx};
use attn_transcript::prompts::render_text;

use super::chief_member::member_has_no_harness;
use super::crew_paths::{
    require_crew_files, resolve_crew_work_dir, validate_crew_awareness_dirs,
    validate_crew_handoffs_dir, validate_crew_letter_path, validate_crew_work_dirs,
};
use super::members::CrewAsker;
use super::undeclared;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};

const LAUNCH_COLS: i64 = 80;
const LAUNCH_ROWS: i64 = 24;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::crew_start_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &CrewStartMessage| {
            Box::pin(d.require_crew_request(
                profile,
                m.profile_id.as_deref(),
                m.source_session_id.as_deref(),
                &m.member,
            ))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(
                |d: &Daemon, client: &Arc<WsClient>, m: &CrewStartMessage, refusal: &Refusal| {
                    let refused = CrewStartResultMessage {
                        request_id: m.request_id.clone().unwrap_or_default(),
                        error: Some(refusal.reason().into()),
                        ..CrewStartResultMessage::new()
                    };
                    d.send_to_client(client, &refused);
                },
            ),
            ..Rules::default()
        },
    );
}

/// How a start of a member differs from one that a garden notification brings about.
#[derive(Default)]
pub struct CrewStartRequest {
    /// Who asked for it, as the announcement names them.
    pub requested_by: String,
    /// Whether the user asked for it in the app, which then does not announce it.
    pub user_started: bool,
    /// What the member is told of why it starts.
    pub cause: String,
    /// The id that the session gets, when the caller chose one.
    pub session_id: SessionID,
    pub kind: SessionKind,
}

/// What must succeed once nothing refuses the start any more, and before the member gets its session.
pub type BeforeStart = BoxFuture<Result<(), HandlerError>>;

/// A member as its session is primed, and the text that primes it.
pub struct CrewPriming {
    pub member: Member,
    #[expect(dead_code, reason = "no agent is launched yet")]
    pub charter: String,
    #[expect(dead_code, reason = "no agent is launched yet")]
    pub notebook_root: String,
    pub block: String,
}

/// The letters of a member that prime its next session, and what the log says of those that could not be read.
#[derive(Default)]
struct Letters {
    names: Vec<String>,
    freshest: String,
    problems: Vec<String>,
}

fn read_letters(fs: &Fs, data_root: &str, member: &Member) -> Result<Letters, String> {
    let name = &member.name;
    let dir = validate_crew_handoffs_dir(fs, data_root, member)?;
    let mut letters = Letters::default();
    let entries = match fs.read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(letters),
        Err(err) => {
            let err = PathError::new("open", &dir, err);
            let problem = format!("crew: reading {name}'s handoffs at {dir}: {err}");
            letters.problems.push(problem);
            return Ok(letters);
        }
    };
    for entry in entries {
        let file = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !is_dir && file.ends_with(".md") {
            letters.names.push(file);
        }
    }
    sort_handoff_names(&mut letters.names);
    for letter in &letters.names {
        validate_crew_letter_path(fs, data_root, member, &filepath::join(&[&dir, letter]))?;
    }
    let Some(freshest) = letters.names.first() else {
        return Ok(letters);
    };
    let path = filepath::join(&[&dir, freshest]);
    match fs.read(&path) {
        Ok(letter) => letters.freshest = tolerant_text(&letter).into_owned(),
        Err(err) => {
            let err = PathError::new("open", &path, err);
            letters.problems.push(format!(
                "crew: reading {name}'s freshest handoff {freshest}: {err}"
            ));
        }
    }
    Ok(letters)
}

/// Where the member's session starts: the folder it was given, or its home.
fn crew_launch_dir(fs: &Fs, data_root: &str, member: &Member) -> Result<String, HandlerError> {
    require_crew_files(fs, data_root, member)?;
    validate_crew_awareness_dirs(fs, data_root, member)?;
    let (name, dir) = (&member.name, member.cwd.trim());
    if dir.is_empty() {
        return Ok(member.home_dir(data_root));
    }
    let refused = |why: String| {
        let refusal = format!(
            "{name} launches in {dir}, which is {why}; {{attn crew set {name} --cwd <dir>}} moves it"
        );
        RefusedError::new(REFUSAL_INVALID_INPUT, refusal)
    };
    match fs.metadata(dir) {
        Err(err) => {
            let err = PathError::new("stat", dir, err);
            return Err(refused(format!("not there ({err})")).into());
        }
        Ok(info) if !info.is_dir() => return Err(refused("not a directory".into()).into()),
        Ok(_) => {}
    }
    let resolved = resolve_crew_work_dir(fs, data_root, dir);
    Ok(resolved.map_err(|err| format!("{name} launches in {dir}: {err}"))?)
}

fn flag(on: bool) -> &'static str {
    if on { "true" } else { "false" }
}

impl Daemon {
    async fn crew_start_app(self: Arc<Self>, from: From<Self>, m: CrewStartMessage) {
        let mut answer = CrewStartResultMessage::new();
        answer.request_id = m.request_id.clone().unwrap_or_default();
        let asker = CrewAsker {
            session: m.source_session_id.clone().unwrap_or_default(),
            profile: from.profile.clone(),
        };
        let request = CrewStartRequest {
            user_started: true,
            kind: m.kind.clone().unwrap_or_default(),
            ..CrewStartRequest::default()
        };
        let agent = m.agent.as_deref().unwrap_or_default();
        match self
            .crew_start_asked(&asker, &m.member, agent, request)
            .await
        {
            Ok(started) => {
                if !m.no_focus.unwrap_or_default() {
                    let shown = self.show_crew_start(&started, &from.client, &answer.request_id);
                    answer.show_error = shown.await.err().map(|err| err.to_string());
                }
                answer.success = true;
                answer.member = Some(started.member);
                answer.session_id = Some(started.session_id);
                answer.profile_id = Some(started.profile_id);
                answer.already_in_session = started.already_in_session.then_some(true);
                answer.released_session_id = started.released_session_id;
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    pub(super) async fn crew_start_asked(
        self: &Arc<Self>,
        asker: &CrewAsker,
        named: &str,
        agent: &str,
        request: CrewStartRequest,
    ) -> Result<CrewStartResult, HandlerError> {
        let member = self.crew_asked_member(asker, named).await?;
        let agent = to_lower(agent);
        self.crew_start_session(&member.id, agent.trim(), None, request)
            .await
    }

    /// Starts the member with this key, unless it is in a session, which the answer then names.
    pub async fn crew_start(
        self: &Arc<Self>,
        key: &MemberKey,
    ) -> Result<CrewStartResult, HandlerError> {
        self.crew_start_session(key.as_str(), "", None, CrewStartRequest::default())
            .await
    }

    /// Go's crewStartSessionLocked with the lock it asks for: every start of a member comes through here, so that two never
    /// make two agents of one member.
    pub async fn crew_start_session(
        self: &Arc<Self>,
        key: &str,
        agent: &str,
        before_start: Option<BeforeStart>,
        request: CrewStartRequest,
    ) -> Result<CrewStartResult, HandlerError> {
        let _starting = self.crew.starts.lock().await;
        let member = self.crew_member(key).await?;
        if let Ok(session) = self.crew_live_session(&member).await? {
            let open = self.store.session(&session).await;
            return Ok(CrewStartResult {
                already_in_session: true,
                profile_id: open.map(|open| open.profile_id).unwrap_or_default(),
                session_id: session,
                member: member.id,
                name: member.name,
                released_session_id: None,
            });
        }
        if let Some(held) = self.move_holds_agents() {
            let refusal = format!("{} does not start: {held}", member.name);
            return Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into());
        }
        let released_session_id = self.take_crew_exited_session(&member.id);
        if member.retired {
            return Err(super::retired_member_error(&member).into());
        }
        if agent.is_empty() && member.harness().is_empty() {
            return Err(member_has_no_harness(&member).into());
        }
        let given = |kind: &str| Some(kind.to_string()).filter(|kind| !kind.is_empty());
        let (agent, kind) = match agent.is_empty() {
            true => {
                let kind = given(&request.kind).unwrap_or_else(|| member.session_kind().into());
                (member.harness(), kind)
            }
            false => (agent.to_string(), request.kind.clone()),
        };
        let kind = given(&kind).unwrap_or_else(|| SESSION_KIND_TERMINAL.into());
        self.await_harness(&CancelCtx::background(), &agent).await;
        if let Some(before_start) = before_start {
            before_start.await?;
        }
        let member = self.move_home_to_its_name(member).await;
        let name = member.name.clone();
        let failed = |err: HandlerError| super::failed(&format!("start {name}"), err);
        let profile = self.live_launch_profile(&member.profile_id).await;
        let profile = profile.map_err(|err| failed(err.into()))?;
        if !self.crew_agent_available(&agent, &kind).await {
            return Err(format!("agent {} is not available", quote(&agent)).into());
        }
        let (data_root, starting) = (self.data_root_text(), member.clone());
        let directory =
            files::outside(move |fs| crew_launch_dir(fs, &data_root, &starting)).await?;
        let session = match request.session_id.is_empty() {
            true => SessionID::from(uuid::Uuid::new_v4().to_string()),
            false => request.session_id,
        };
        self.claim_crew_binding(&member.id, &session).await?;
        self.trust_crew_home(&member, &agent, &directory).await;
        let spawn = SpawnSessionMessage {
            id: session.clone(),
            cwd: directory.clone(),
            profile_id: profile.id.clone(),
            model: self.crew_start_model(&member, &agent, &kind),
            effort: self.crew_start_effort(&member, &agent, &kind),
            agent,
            kind: Some(kind),
            cols: LAUNCH_COLS,
            rows: LAUNCH_ROWS,
            label: Some(name.clone()),
            initial_prompt: Some(self.crew_start_prompt(&member, &request.cause).await),
            ..SpawnSessionMessage::new()
        };
        if let Err(err) = self.spawn_for_item(spawn, "crew", &member.id).await {
            self.release_crew_binding_if_session(&session).await;
            return Err(failed(err));
        }
        self.record_member_session(&member.id, &session).await;
        if !request.user_started {
            let requester = match request.requested_by.is_empty() {
                true => "a garden notification",
                false => &request.requested_by,
            };
            self.announce_background_launch("crew", &member.id, &session, requester)
                .await;
        }
        self.logf(&format!(
            "crew: started {name} in session {session} at {directory}"
        ));
        Ok(CrewStartResult {
            already_in_session: false,
            member: member.id,
            name,
            session_id: session,
            profile_id: profile.id,
            released_session_id,
        })
    }

    async fn crew_agent_available(&self, agent: &str, kind: &str) -> bool {
        let agent = to_lower(agent);
        let listed = self.delegation_harnesses().await.into_iter();
        let harness = listed
            .into_iter()
            .find(|harness| harness.id == agent.trim());
        let adapter = harness.and_then(|harness| match kind {
            SESSION_KIND_CHAT => harness.chat,
            _ => harness.terminal,
        });
        adapter.is_some_and(|adapter| adapter.available())
    }

    /// Keeps the harness from asking the user whether to trust a member's own home.
    async fn trust_crew_home(&self, member: &Member, agent: &str, home: &str) {
        if !member.cwd.trim().is_empty() {
            return;
        }
        let trusted = self.trust_folder(agent, member.session_kind(), home).await;
        if let Err(err) = trusted {
            self.logf(&format!(
                "crew: {}'s harness will ask whether to trust its home {home}: {err}",
                member.name
            ));
        }
    }

    pub async fn crew_charter_text(&self, member: &Member) -> String {
        let path = member.charter_path(&self.data_root_text());
        let charter = path.clone();
        let read = files::outside(move |fs| {
            let read = fs.read(&charter);
            read.map(|charter| tolerant_text(&charter).into_owned())
        });
        read.await.unwrap_or_else(|err| {
            if err.kind() != ErrorKind::NotFound {
                self.logf(&format!(
                    "crew: reading {}'s charter at {path}: {}",
                    member.name,
                    PathError::new("open", &path, err)
                ));
            }
            String::new()
        })
    }

    async fn crew_start_prompt(&self, member: &Member, cause: &str) -> String {
        let decides = charter_written(&self.crew_charter_text(member).await)
            && member.pending_onboarding().is_none()
            && !member.chief;
        let agent_tools = self
            .carries_agent_tools(&member.harness(), member.session_kind())
            .await;
        let values = [
            ("start_cause", cause),
            ("charter_decides", flag(decides)),
            ("agent_tools", flag(agent_tools)),
        ];
        render_text("crew", "new-session", &values)
    }

    /// Adds the seeds that the member tends, and their plots.
    async fn prime_crew_garden(&self, priming: &mut Priming, member: &Member) {
        let read = match self.read_garden(&member.profile_id).await {
            Ok(read) => read,
            Err(err) => {
                return self.logf(&format!(
                    "crew: reading the garden to prime {}: {err}",
                    member.id
                ));
            }
        };
        priming.garden_read = true;
        let key = member.key.as_ref();
        let mut tended = key.map(|key| held(read.seeds(), key)).unwrap_or_default();
        priming.held_total = tended.len();
        tended.truncate(MAX_HELD_SEEDS);
        for seed in &tended {
            let handoff = self.garden_handoff(&seed.id).await;
            priming.held.push(HeldSeed {
                id: seed.id.clone(),
                slug: seed.step_slug.clone(),
                title: seed.title.clone(),
                handoff: handoff.map(|handoff| handoff.body).unwrap_or_default(),
            });
        }
        let plots = plots_of(read.seeds(), &tended);
        priming.plots.extend(plots.iter().map(|plot| PlotReady {
            id: plot.id.clone(),
            slug: plot.step_slug.clone(),
            title: plot.title.clone(),
            ready: read.plots().progress(&plot.id, &read.ready).ready,
        }));
    }

    async fn crew_priming(
        &self,
        member: &Member,
        agent_tools: bool,
    ) -> Result<Priming, HandlerError> {
        let data_root = self.data_root_text();
        let (root, primed) = (data_root.clone(), member.clone());
        files::outside(move |fs| {
            require_crew_files(fs, &root, &primed)?;
            validate_crew_work_dirs(fs, &root, &primed)
        })
        .await?;
        let mut priming = Priming {
            member: member.id.clone(),
            name: member.name.clone(),
            home_dir: member.home_dir(&data_root),
            charter_path: member.charter_path(&data_root),
            cwd: member.cwd.clone(),
            awareness_dirs: member.awareness_dirs.clone(),
            chief: member.chief,
            agent_tools,
            ..Priming::default()
        };
        if member.chief {
            priming.notebook_root = self.notebook_root(&member.profile_id).await?;
            let first_day = member.first_day.as_ref();
            let previous = first_day.map(|day| day.previous_chief.to_string());
            priming.previous_chief = previous.unwrap_or_default();
            priming.onboarding = member.pending_onboarding().unwrap_or_default().into();
        }
        self.prime_crew_garden(&mut priming, member).await;
        priming.charter = self.crew_charter_text(member).await;
        let primed = member.clone();
        let letters = files::outside(move |fs| read_letters(fs, &data_root, &primed)).await?;
        for problem in &letters.problems {
            self.logf(problem);
        }
        let mut names = letters.names.into_iter();
        priming.handoff_name = names.next().unwrap_or_default();
        priming.older_handoffs = names.collect();
        priming.handoff = letters.freshest;
        Ok(priming)
    }

    /// What the member in the session is told as it starts. None for a session that no member is in.
    pub async fn crew_prime_for_session(
        &self,
        session: &str,
        agent_tools: bool,
    ) -> Result<Option<CrewPriming>, HandlerError> {
        if session.is_empty() {
            return Ok(None);
        }
        let members = match self.read_crew_members().await {
            Ok(roster) => roster.members,
            Err(err) if undeclared(&err) => return Ok(None),
            Err(err) => {
                self.logf(&format!("crew: reading roster to prime {session}: {err}"));
                return Err(err);
            }
        };
        let mut members = members.into_iter();
        let Some(member) = members.find(|member| member.binding_session == session) else {
            return Ok(None);
        };
        let priming = self.crew_priming(&member, agent_tools).await?;
        let block = priming.block();
        let handoff = match priming.handoff_name.is_empty() {
            true => "(none)",
            false => &priming.handoff_name,
        };
        self.logf(&format!(
            "crew: priming {} for session {session}: {} bytes (charter {}, handoff {handoff} {}, older {}, garden {} for {} of {} held and {} plots)",
            member.name,
            block.len(),
            priming.charter.len(),
            priming.handoff.len(),
            priming.older_handoffs.len(),
            priming.garden_section().len(),
            priming.held.len(),
            priming.held_total,
            priming.plots.len()
        ));
        Ok(Some(CrewPriming {
            member,
            charter: priming.charter,
            notebook_root: priming.notebook_root,
            block,
        }))
    }
}
