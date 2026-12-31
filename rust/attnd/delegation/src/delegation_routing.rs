use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_foundation::command::{HandlerError, Refusal, refuse};
use attn_foundation::machinename::{AUTO, HERE, HOME_NAME, NameError, reserved_routing_name};
use attn_foundation::protocol::AGENT_SHELL;
use attn_foundation::setting::DELEGATION_ROUTING;
use attn_foundation::{machinename, sessionref};
use attn_git::git::parse_identity;
use attn_harness::harness::Kind;
use attn_machine::start_picks::StartReservation;
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_NOT_FOUND};
use attn_protocol::{
    DelegateCheckoutKind, DelegateMessage, DelegationRoute, DelegationRouteSource,
    RoutingResultMessage, Session, SessionDelegatesTo, SessionID, SetMachineGroupsMessage,
    SetSessionRoutingMessage,
};
use attn_rt::bus::Event;
use attn_rt::golang::quote;
use attn_rt::golang::text::{equal_fold, to_lower};
use attn_rt::receive::{From, Holds, Recovery, Rules, everyone, within_profile};
use attn_rt::{BoxFuture, CancelCtx};
use serde::Deserialize;

use crate::delegate::delegation_harness;
use crate::delegation_operation::cwd_from;
use crate::delegation_preferences::{resolve_role, uses_preferences};
use crate::prelude::*;
use attnd_base::daemon::facts::{OUTPOST_CHANGED, ROUTING_FACTS, SESSION_ROUTING_CHANGED};
use attnd_base::daemon::machine_names::refuse_machine_name;
use attnd_base::delegation::delegation_routing::MachineGroup;
use attnd_base::repositories::machine_pick::AskOffer;
use attnd_base::repositories::repository_places::pin_of;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const PINNED_THERE: &str = "the repository is pinned there";

/// Where a routing sends work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Routing {
    /// The caller's machine.
    Here,
    /// The least busy of all machines.
    Auto,
    One {
        text: String,
        host: String,
    },
    Group {
        text: String,
        hosts: Vec<String>,
    },
}

impl Routing {
    pub fn text(&self) -> &str {
        match self {
            Routing::Here => HERE,
            Routing::Auto => AUTO,
            Routing::One { text, .. } | Routing::Group { text, .. } => text,
        }
    }
}

fn said_by(choice: &RoutingChoice, err: HandlerError) -> HandlerError {
    match err.downcast::<Refusal>() {
        Ok(refusal) => Refusal {
            message: format!("{}: {}", choice.said(), refusal.message),
            ..*refusal
        }
        .into(),
        Err(err) => format!("{}: {err}", choice.said()).into(),
    }
}

fn no_live_session(session: &str) -> HandlerError {
    refuse(REFUSAL_NOT_FOUND, format!("no live session {session}")).into()
}

/// The routing that a delegation goes by, and who set it.
pub struct RoutingChoice {
    text: String,
    from: DelegationRouteSource,
    set_on: SessionID,
}

impl RoutingChoice {
    pub fn said(&self) -> String {
        let text = &self.text;
        match self.from {
            DelegationRouteSource::Call => format!("--host {text}"),
            DelegationRouteSource::Chain => {
                format!(
                    "routing {text} set on {}",
                    sessionref::short(self.set_on.as_str())
                )
            }
            DelegationRouteSource::Setting | DelegationRouteSource::Unrecognized(_) => {
                format!("delegation.routing {text}")
            }
        }
    }
}

/// The machine of a delegation, and the repository to find there. Without a repository it works in the folder it names.
#[derive(Default)]
pub struct DelegationPlace {
    pub host: String,
    pub repository: String,
    pub pinned: bool,
    pub route: Option<DelegationRoute>,
    /// The routing that the delegate's own delegations go by, or the empty string.
    pub cascade: String,
    /// Counts the start on its machine until the operation is stored.
    pub reservation: Option<StartReservation>,
}

pub fn register(f: &mut Features) {
    f.setting_check(&DELEGATION_ROUTING, |d, key, value| async move {
        if value.trim().is_empty() {
            return Ok(());
        }
        let read = d.read_routing(&value).await;
        read.map(|_| ()).map_err(|err| format!("{key}: {err}"))
    });
    let c = &mut f.commands;
    c.app(
        Daemon::answer_set_session_routing,
        Holds,
        within_profile(|d: &Daemon, profile, m: &SetSessionRoutingMessage| {
            Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &SetSessionRoutingMessage, refusal| {
                let result = routing_result(&m.request_id, Err(refusal.reason().into()));
                d.send_to_client(client, &result);
            }),
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_set_machine_groups,
        Holds,
        everyone("machine groups are home-wide"),
        Recovery::Served,
        Rules::default(),
    );
}

fn routing_result(request_id: &str, done: Result<(), HandlerError>) -> RoutingResultMessage {
    RoutingResultMessage {
        request_id: request_id.into(),
        success: done.is_ok(),
        error: done.err().map(|err| err.to_string()),
        ..RoutingResultMessage::new()
    }
}

fn is_group_name(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric();
    name.bytes().next().is_some_and(plain) && name.bytes().all(|b| plain(b) || b"._-".contains(&b))
}

/// The routing that is set on the session, or on the nearest one above it that dispatched it.
fn chain_routing(
    session: &SessionID,
    above: Vec<SessionID>,
    routings: &HashMap<SessionID, String>,
) -> Option<SessionDelegatesTo> {
    let mut chain = std::iter::once(session.clone()).chain(above);
    chain.find_map(|set_on| {
        let routing = routings.get(&set_on)?.clone();
        Some(SessionDelegatesTo { routing, set_on })
    })
}

#[derive(Deserialize)]
struct ResolvedHost {
    resolved_host: Option<String>,
}

#[methods]
impl Daemon {
    async fn session_routings(&self) -> HashMap<SessionID, String> {
        let routings = self.store.session_routings().await;
        routings.unwrap_or_else(|err| {
            self.logf(&format!("read session routings: {err}"));
            HashMap::new()
        })
    }

    /// Says on each session where its delegations go when a routing is set on its chain.
    pub async fn show_routings(&self, sessions: &mut [Session]) {
        let routings = self.session_routings().await;
        if routings.is_empty() {
            return;
        }
        let dispatches = self.dispatches().await;
        for session in sessions {
            let above = dispatches.chain(session.id.as_str());
            session.delegates_to = chain_routing(&session.id, above, &routings);
        }
    }

    async fn answer_set_session_routing(
        self: Arc<Self>,
        from: From<Self>,
        m: SetSessionRoutingMessage,
    ) {
        let session = m.session_id.as_str().trim();
        let done = match self.client_store(&from.client).session(session).await {
            Some(_) => {
                let routing = m.routing.as_deref().unwrap_or_default();
                self.set_session_routing(session, routing).await.map(|_| ())
            }
            None => Err(no_live_session(session)),
        };
        self.send_to_client(&from.client, &routing_result(&m.request_id, done));
    }

    /// Sets where the delegations of a session go, and returns the routing as it is stored. An empty one clears it.
    pub async fn set_session_routing(
        &self,
        session: &str,
        text: &str,
    ) -> Result<String, HandlerError> {
        let profile = self.store.session_profile_id(session).await;
        let profile = profile.map_err(|_| no_live_session(session))?;
        let store = self.store.for_profile(profile.as_str());
        if store.session(session).await.is_none() {
            return Err(no_live_session(session));
        }
        let stored = match text.trim() {
            "" => String::new(),
            text => self.read_routing(text).await?.text().to_string(),
        };
        let facts = vec![Event::new(SESSION_ROUTING_CHANGED, session)];
        store.set_session_routing(session, &stored, facts).await?;
        self.announce_committed().await;
        Ok(stored)
    }

    async fn answer_set_machine_groups(
        self: Arc<Self>,
        from: From<Self>,
        m: SetMachineGroupsMessage,
    ) {
        let done = self.set_machine_groups(&m).await;
        self.send_to_client(&from.client, &routing_result(&m.request_id, done));
    }

    async fn set_machine_groups(&self, m: &SetMachineGroupsMessage) -> Result<(), HandlerError> {
        let target = self.read_machine(&m.machine).await?.id().to_string();
        let machines = self.machine_names().await?;
        let mut groups: Vec<String> = Vec::new();
        for raw in &m.groups {
            let name = raw.trim();
            let refused = |group: &str, why: &str| {
                let why = format!("group {}: {why}", quote(group));
                Err(refuse(REFUSAL_INVALID_INPUT, why).into())
            };
            if !is_group_name(name) {
                let why = "use letters, digits, '.', '_' and '-', starting with a letter or digit";
                return refused(raw, why);
            }
            if reserved_routing_name(name) {
                return refused(name, "here, auto and home are reserved");
            }
            if machines
                .iter()
                .any(|machine| equal_fold(&machine.name, name))
            {
                return refused(name, "a machine has that name");
            }
            if !groups.iter().any(|group| equal_fold(group, name)) {
                groups.push(name.into());
            }
        }
        let fact = vec![Event::new(OUTPOST_CHANGED, &target)];
        self.store
            .set_machine_groups(&target, groups, fact, ROUTING_FACTS)
            .await?;
        self.announce_committed().await;
        Ok(())
    }

    /// The groups by their name in lower case.
    pub async fn machine_groups(&self) -> Result<BTreeMap<String, MachineGroup>, HandlerError> {
        let mut machines = vec![self.store.self_machine().await?];
        machines.extend(self.store.list_outposts().await?);
        let mut groups: BTreeMap<String, MachineGroup> = BTreeMap::new();
        for row in &machines {
            for name in &row.groups {
                let group = groups.entry(to_lower(name)).or_default();
                if group.text.is_empty() {
                    group.text = name.clone();
                }
                group.hosts.push(row.id.clone());
            }
        }
        Ok(groups)
    }

    async fn read_choice(&self, choice: &RoutingChoice) -> Result<Routing, HandlerError> {
        let read = self.read_routing(&choice.text).await;
        read.map_err(|err| said_by(choice, err))
    }

    pub async fn read_routing(&self, text: &str) -> Result<Routing, HandlerError> {
        let text = text.trim();
        match to_lower(text).as_str() {
            HERE => return Ok(Routing::Here),
            AUTO => return Ok(Routing::Auto),
            "" => {
                let why = "name a routing: here, auto, a machine or a group";
                return Err(refuse(REFUSAL_INVALID_INPUT, why).into());
            }
            _ => {}
        }
        let machines = self.machine_names().await?;
        let known = match machinename::read(text, &machines) {
            Ok(named) => {
                let text = match named.name {
                    _ if equal_fold(text, HOME_NAME) => HOME_NAME.into(),
                    name if name.is_empty() => named.id.clone(),
                    name => name,
                };
                return Ok(Routing::One {
                    text,
                    host: named.id,
                });
            }
            Err(NameError::Unknown { names, .. }) => names.join(", "),
            Err(shared) => return Err(refuse_machine_name(&shared)),
        };
        let mut groups = self.machine_groups().await?;
        if let Some(MachineGroup { text, hosts }) = groups.remove(&to_lower(text)) {
            return Ok(Routing::Group { text, hosts });
        }
        let mut names: Vec<String> = groups.into_values().map(|group| group.text).collect();
        names.sort();
        let names = match names.is_empty() {
            true => "none".into(),
            false => names.join(", "),
        };
        let text = quote(text);
        let why = format!("{text} is not a machine or group. Machines: {known}. Groups: {names}.");
        Err(refuse(REFUSAL_NOT_FOUND, why).into())
    }

    async fn delegation_routing(
        &self,
        caller: &str,
        call: &str,
    ) -> Result<RoutingChoice, HandlerError> {
        let call = call.trim();
        if !call.is_empty() {
            return Ok(RoutingChoice {
                text: call.into(),
                from: DelegationRouteSource::Call,
                set_on: SessionID::default(),
            });
        }
        let routings = self.store.session_routings().await?;
        let dispatches = self.dispatches().await;
        let caller = SessionID::new(caller);
        let above = dispatches.chain(caller.as_str());
        Ok(match chain_routing(&caller, above, &routings) {
            Some(set) => RoutingChoice {
                text: set.routing,
                from: DelegationRouteSource::Chain,
                set_on: set.set_on,
            },
            None => self.home_routing(),
        })
    }

    fn home_routing(&self) -> RoutingChoice {
        RoutingChoice {
            text: self.setting(&DELEGATION_ROUTING),
            from: DelegationRouteSource::Setting,
            set_on: SessionID::default(),
        }
    }

    pub async fn place_delegation(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &DelegateMessage,
    ) -> Result<DelegationPlace, HandlerError> {
        let source = msg
            .source_session_id
            .as_ref()
            .map_or("", SessionID::as_str)
            .trim();
        let call = msg.host.as_deref().unwrap_or_default();
        let choice = self.delegation_routing(source, call).await?;
        let routing = self.read_choice(&choice).await?;
        let (mut place, reason) = self.place_routed(ctx, msg, &choice, &routing).await?;
        if choice.from == DelegationRouteSource::Call {
            place.cascade = routing.text().into();
        }
        place.route = Some(DelegationRoute {
            routing: routing.text().into(),
            from: choice.from,
            machine: self.repository_machine_name(&place.host).await,
            reason,
        });
        Ok(place)
    }

    /// The place that a routing comes to, and why it is that one.
    async fn place_routed(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &DelegateMessage,
        choice: &RoutingChoice,
        routing: &Routing,
    ) -> Result<(DelegationPlace, String), HandlerError> {
        let source = msg.source_session_id.as_ref().map_or("", SessionID::as_str);
        let explicit = choice.from == DelegationRouteSource::Call;
        let at_once = match routing {
            Routing::Here if explicit => Some(Some(self.resolve_caller_host(source, None).await?)),
            Routing::Here => Some(None),
            Routing::One { host, .. } if explicit => Some(Some(host.clone())),
            _ => None,
        };
        if let Some(host) = at_once {
            let place = self.place_on_host(ctx, msg, host.as_deref(), explicit);
            let place = place.await?;
            let reason = match place.pinned {
                true => PINNED_THERE.into(),
                false => choice.said(),
            };
            return Ok((place, reason));
        }
        let caller = self.resolve_caller_host(source, None).await?;
        let identity = match self.routed_repository(ctx, msg, &caller).await? {
            Ok(identity) => identity,
            Err(why) => {
                let place = self.place_on_host(ctx, msg, None, false).await?;
                let said = choice.said();
                let reason = format!("{said}, but {why}, so it runs on the caller's machine");
                return Ok((place, reason));
            }
        };
        let id = parse_identity(&identity)?;
        let pin = pin_of(&self.store.repository_choices().await?, &id);
        let there = |host: String, pinned| DelegationPlace {
            host,
            pinned,
            repository: identity.clone(),
            ..DelegationPlace::default()
        };
        let pool = match routing {
            Routing::One { host, .. } => {
                return Ok(match pin {
                    Some(pin) => (there(pin, true), PINNED_THERE.into()),
                    None => (there(host.clone(), false), choice.said()),
                });
            }
            Routing::Group { hosts, .. } => Some(&hosts[..]),
            Routing::Here | Routing::Auto => None,
        };
        let worker = self.offered_worker(msg).await;
        let d = self.clone();
        let offers = worker.map(|(agent, kind)| {
            let by_plugin = self.has_driver(&agent);
            move |ctx: CancelCtx, host: String| -> BoxFuture<Result<(), String>> {
                let (d, agent) = (d.clone(), agent.clone());
                Box::pin(async move {
                    if by_plugin && d.machine_for(&host).outpost().is_empty() {
                        return Ok(());
                    }
                    let asked = d.require_catalog_agent(&ctx, &host, &agent, kind, "", true);
                    asked.await.map_err(|err| err.to_string())
                })
            }
        });
        let offers = offers.as_ref().map(|offers| offers as AskOffer<'_>);
        let picked = self
            .route_repository(ctx, &id, offers, pool, &caller)
            .await
            .map_err(|err| said_by(choice, err))?;
        let mut place = there(picked.host.clone(), pin.as_ref() == Some(&picked.host));
        place.reservation = picked.reservation;
        if picked.host == caller && msg.repo.is_none() {
            place.repository.clear();
        }
        Ok((place, format!("{}: {}", choice.said(), picked.reason)))
    }

    async fn place_on_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &DelegateMessage,
        host: Option<&str>,
        explicit: bool,
    ) -> Result<DelegationPlace, HandlerError> {
        let source = msg.source_session_id.as_ref().map_or("", SessionID::as_str);
        let host = self.resolve_caller_host(source, host).await?;
        let repo = msg.repo.as_deref().unwrap_or_default();
        if repo.is_empty() {
            return Ok(DelegationPlace {
                host,
                ..DelegationPlace::default()
            });
        }
        let named = self
            .delegation_repository(ctx, repo, &host, explicit)
            .await?;
        Ok(DelegationPlace {
            host: named.host,
            repository: named.identity,
            pinned: named.pinned,
            ..DelegationPlace::default()
        })
    }

    /// The repository that another machine could have too, or why the delegation stays on the caller's.
    async fn routed_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &DelegateMessage,
        caller: &str,
    ) -> Result<Result<String, String>, HandlerError> {
        let repo = msg.repo.as_deref().unwrap_or_default();
        if !repo.is_empty() {
            let named = self.delegation_repository(ctx, repo, caller, false).await?;
            return Ok(Ok(named.identity));
        }
        let Some(checkout) = &msg.checkout else {
            return Ok(Err("it names a folder, not a repository".into()));
        };
        match checkout.kind {
            DelegateCheckoutKind::Reuse => return Ok(Err("it reuses a checkout".into())),
            DelegateCheckoutKind::ExistingBranchWorktree => {
                let branch = &checkout.branch;
                let why = format!("its branch {branch} is local to the caller's machine");
                return Ok(Err(why));
            }
            DelegateCheckoutKind::NewWorktree | DelegateCheckoutKind::Unrecognized(_) => {}
        }
        let origin = self.machine_for(&self.origin_host(ctx));
        let cwd = cwd_from(msg, origin.id() == caller);
        let inspection = self.require_checkout(caller, &cwd, Some(checkout)).await?;
        let from = checkout.from.as_deref().unwrap_or_default();
        if inspection.main_repo.is_empty() {
            return Ok(Err("it names a folder outside Git".into()));
        }
        let Some(identity) = inspection.identity.filter(|identity| !identity.is_empty()) else {
            let why = "its repository has no origin that names it on another machine";
            return Ok(Err(why.into()));
        };
        let remote = inspection
            .refs
            .iter()
            .any(|resolved| resolved.r#ref == from && resolved.remote.unwrap_or_default());
        Ok(match remote {
            true => Ok(identity),
            false => Err(format!(
                "--from {from} is not a remote branch, so only the caller's machine has it"
            )),
        })
    }

    /// The harness and the kind that a machine has to offer for the delegation. None when any machine will do.
    async fn offered_worker(&self, msg: &DelegateMessage) -> Option<(String, Kind)> {
        let (agent, kind) = if uses_preferences(msg) {
            let live = self.store.delegation_preferences().await.ok()?;
            let chosen = resolve_role(&live, msg).ok()?.selection;
            (
                chosen.harness,
                chosen
                    .kind
                    .as_ref()
                    .map_or_else(String::new, |k| k.as_str().to_owned()),
            )
        } else {
            let id = msg.source_session_id.as_ref().map_or("", SessionID::as_str);
            let source = self
                .store
                .across_profiles("delegation routing reads source session harness")
                .session(id.trim())
                .await;
            let (agent, kind) = (
                msg.agent.as_deref(),
                msg.kind.as_ref().map(attn_protocol::SessionKind::as_str),
            );
            delegation_harness(source.as_ref(), agent, kind)
        };
        if agent.is_empty() || agent == AGENT_SHELL {
            return None;
        }
        Some((agent, Kind::read(&kind).unwrap_or(Kind::Terminal)))
    }

    /// The machines among which a start that names only a repository picks. None for all of them.
    pub async fn launcher_pool(&self) -> Result<Option<Vec<String>>, HandlerError> {
        Ok(match self.read_choice(&self.home_routing()).await? {
            Routing::One { host, .. } => Some(vec![host]),
            Routing::Group { hosts, .. } => Some(hosts),
            Routing::Here | Routing::Auto => None,
        })
    }

    /// The delegations that have a machine and no session yet, by the machine.
    async fn delegations_in_flight(&self) -> BTreeMap<String, i64> {
        let mut counts = BTreeMap::new();
        let records = self.store.pending_delegation_operations().await;
        let records = records.unwrap_or_else(|err| {
            self.logf(&format!("count delegations in flight: {err}"));
            Vec::new()
        });
        for record in records {
            let target = serde_json::from_str::<ResolvedHost>(&record.request_json);
            let host = target.ok().and_then(|target| target.resolved_host);
            let Some(host) = host.filter(|host| !host.is_empty()) else {
                continue;
            };
            let session = &record.operation.session_id;
            if self
                .store
                .across_profiles(
                    "in-flight delegation count checks pending sessions across profiles",
                )
                .session(session.as_str())
                .await
                .is_none()
            {
                *counts.entry(host).or_default() += 1;
            }
        }
        counts
    }
}
