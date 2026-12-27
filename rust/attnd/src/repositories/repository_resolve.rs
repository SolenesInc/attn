use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use attn_foundation::command::HandlerError;
use attn_foundation::setting::{REPOSITORY_RESOLVER_ENABLED, parse_bool};
use attn_git::Cause;
use attn_git::git::{Identity, RepoArg, parse_repo_arg};
use attn_git::github::{QueryTransport, Variables};
use attn_git::repository_places::{
    FoundRepository, RenameQuestion, Scans, bare_name_refusal, clone_refusal, clone_url,
    identify_short, landing_folder, place_in_scan, recent_repositories, transport_prefix,
};
use attn_protocol::{
    MachineClones, RecentLocation, RepositoryCloneMessage, RepositoryCloneResult,
    RepositoryPlacement, RepositoryResolveMessage, RepositoryResolveResultMessage, RepositoryScan,
    RepositoryScanMessage,
};
use attn_rt::receive::{Beside, From, Recovery, Rules, everyone};
use attn_rt::{BoxFuture, CancelCtx, CtxError};
use parking_lot::Mutex;

use super::machine_pick::ROUTED_PICK_WITHIN;
use super::repository_places::default_clone_of;
use crate::daemon::shared_call::SharedCalls;
use crate::daemon::{Daemon, Features};

/// Go's own number. On 2026-12-05 a re-check of the index took 2.7 to 4.4 ms on the Mac (343 checkouts), 13 to 17 ms on
/// ai-sandbox (1,343) and 7 to 22 ms on oma (497); a first scan 17 to 177 ms. An outpost adds an ssh round trip of 20 to
/// 106 ms (plot s-99kvcf F10).
const SCAN_TRIPWIRE: Duration = Duration::from_secs(10);
const SCAN_TIMER: &str = "repository-scan";

/// Go's own number. The home held 60 recent locations across two machines in 2026-11 (plot s-99kvcf F5).
const RECENT_LOCATIONS_TRIPWIRE: usize = 100_000;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::answer_repository_resolve,
        Beside,
        everyone("repository resolution on disk is machine-wide"),
        Recovery::Served,
        Rules::default(),
    );
}

/// The scans of the machines that run, and how the last of each went.
#[derive(Default)]
pub struct RepositoryScans {
    running: OnceLock<SharedCalls<String, RepositoryScan>>,
    last: Mutex<HashMap<String, MachineClones>>,
}

/// Tells of a clone that starts.
pub type Progress<'a> = &'a (dyn Fn(String) -> BoxFuture<()> + Send + Sync);

/// The names of the machines, as they are when it is made.
struct MachineNames(HashMap<String, String>);

impl MachineNames {
    fn of(&self, d: &Daemon, host: &str) -> String {
        let named = self.0.get(&d.store.wire_host(host).unwrap_or_default());
        let named = named.filter(|name| !name.is_empty());
        named.map_or_else(|| host.to_string(), Clone::clone)
    }
}

impl Daemon {
    pub fn require_repository_resolver(&self) -> Result<(), HandlerError> {
        match parse_bool(&self.setting(&REPOSITORY_RESOLVER_ENABLED)) {
            true => Ok(()),
            false => Err(REPOSITORY_RESOLVER_ENABLED.refusal().into()),
        }
    }

    pub async fn repository_machine_name(&self, host: &str) -> String {
        self.names_of_machines().await.of(self, host)
    }

    async fn names_of_machines(&self) -> MachineNames {
        MachineNames(self.machine_names_by_host().await)
    }

    /// Lists the repositories of a machine, once for all who ask at the same time.
    pub async fn scan_machine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
    ) -> Result<RepositoryScan, String> {
        let running = &self.repositories.scans.running;
        let running =
            running.get_or_init(|| SharedCalls::detached(self.life.clone(), "repositoryScan"));
        let (d, on) = (self.clone(), host.to_string());
        let scanned = running.run(ctx, host.into(), move |ctx| {
            Box::pin(async move {
                let started = d.clock.monotonic();
                let scan = d.ask_scan(&ctx, &on).await?;
                let took = d.clock.monotonic().saturating_sub(started);
                let clones = MachineClones {
                    count: scan.checkouts.len() as i64,
                    slow: took > ROUTED_PICK_WITHIN,
                    took_ms: took.as_millis() as i64,
                };
                d.repositories.scans.last.lock().insert(on, clones);
                Ok(scan)
            })
        });
        scanned.await
    }

    async fn ask_scan(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
    ) -> Result<RepositoryScan, String> {
        let locations = self.recent_locations_by_host().await;
        let used = locations.get(host).map(Vec::as_slice).unwrap_or_default();
        let name = self.names_of_machines().await.of(self, host);
        let (limited, _limit) = self.clock.with_timeout(ctx, SCAN_TIMER, SCAN_TRIPWIRE);
        let asked = RepositoryScanMessage {
            host: host.into(),
            paths: Some(recent_repositories(used).0).filter(|paths| !paths.is_empty()),
            ..RepositoryScanMessage::new()
        };
        let scanned: Result<RepositoryScan, _> = self.call(&limited, asked).await;
        scanned.map_err(|err| {
            if ctx.err().is_none() && limited.err() == Some(CtxError::DeadlineExceeded) {
                let within = SCAN_TRIPWIRE.as_secs();
                return format!("{name} did not answer repository_scan within {within}s");
            }
            format!("list the repositories on {name}: {err}")
        })
    }

    /// How the last scan of the machine went. None when none has run.
    pub fn last_scan(&self, host: &str) -> Option<MachineClones> {
        self.repositories.scans.last.lock().get(host).cloned()
    }

    /// The locations that sessions started in of late, by the id of their machine.
    pub async fn recent_locations_by_host(&self) -> HashMap<String, Vec<RecentLocation>> {
        let locations = self
            .store
            .all_recent_locations(RECENT_LOCATIONS_TRIPWIRE, false);
        let mut by_host: HashMap<String, Vec<RecentLocation>> = HashMap::new();
        for location in locations.await {
            let host = location.host.as_deref().unwrap_or_default();
            let host = self.machine_for(host).id().to_string();
            by_host.entry(host).or_default().push(location);
        }
        by_host
    }

    /// Lists the repositories of the machines and of this one.
    async fn scan_machines(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        hosts: &[String],
    ) -> Result<Scans, String> {
        let mut scans = Scans::new();
        let here = self.store.machine_id();
        for host in hosts.iter().map(String::as_str).chain([here]) {
            if !scans.contains_key(host) {
                scans.insert(host.into(), self.scan_machine(ctx, host).await?);
            }
        }
        Ok(scans)
    }

    /// The repository that the text names, with the clones of the machines that were asked about it.
    pub async fn identify_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        text: &str,
        hosts: &[String],
    ) -> Result<FoundRepository, String> {
        let arg = match parse_repo_arg(text) {
            Ok(arg) => arg,
            Err(err) => {
                let Cause::BareName(bare) = err.cause() else {
                    return Err(err.to_string());
                };
                let scans = self.scan_machines(ctx, hosts).await?;
                let names = self.names_of_machines().await;
                let refusal = bare_name_refusal(bare, &scans, &|host| names.of(self, host));
                return Err(refusal.unwrap_or_else(|| err.to_string()));
            }
        };
        let scans = self.scan_machines(ctx, hosts).await?;
        let identity = match arg {
            RepoArg::Identity(identity) => identity,
            RepoArg::Short(short) => {
                let names = self.names_of_machines().await;
                identify_short(&short, &scans, &|host| names.of(self, host))?
            }
        };
        Ok(FoundRepository { identity, scans })
    }

    /// The folder of the repository on the machine, which is cloned there when the machine has none.
    pub async fn place_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        mut found: FoundRepository,
        host: &str,
        reuse_branch: &str,
        progress: Progress<'_>,
    ) -> Result<RepositoryPlacement, String> {
        let id = found.identity.clone();
        let scan = match found.scans.get(host) {
            Some(scan) => scan.clone(),
            None => self.scan_machine(ctx, host).await?,
        };
        let locations = self.recent_locations_by_host().await;
        let used = locations.get(host).map(Vec::as_slice).unwrap_or_default();
        let uses = recent_repositories(used).1;
        let default_clone = match self.store.repository_choices().await {
            Ok(choices) => default_clone_of(&choices, &id, host),
            Err(err) => {
                self.logf(&format!("read the default clone of {id}: {err}"));
                String::new()
            }
        };
        let there = place_in_scan(&scan, &id, host, reuse_branch, &default_clone, &uses);
        if let Some(placed) = there {
            return Ok(placed);
        }
        let mut placement = RepositoryPlacement {
            identity: id.to_string(),
            host: host.into(),
            ..RepositoryPlacement::default()
        };
        if let Some((path, was)) = self.renamed_clone(ctx, &id, &scan).await {
            placement.rule = format!("its origin still names {was}, which is now {id}");
            placement.path = path;
            placement.renamed_from = Some(was.to_string());
            return Ok(placement);
        }
        let (landing, rule) = landing_folder(&scan, &id);
        let here = self.store.machine_id();
        let mut prefix = transport_prefix(&scan, &id.host);
        if prefix.is_none() && host != here {
            let own = self.scan_machine(ctx, here).await?;
            prefix = transport_prefix(&own, &id.host);
        }
        let url = clone_url(prefix, &id);
        let names = self.names_of_machines().await;
        let name = names.of(self, host);
        progress(format!("cloning {url} to {landing} on {name}")).await;
        let asked = RepositoryCloneMessage {
            host: host.into(),
            identity: id.to_string(),
            url: url.clone(),
            path: landing,
            ..RepositoryCloneMessage::new()
        };
        let cloned: Result<RepositoryCloneResult, _> = self.call(ctx, asked).await;
        match cloned {
            Ok(cloned) => {
                placement.path = cloned.path;
                placement.cloned_from = Some(url);
                placement.rule = rule;
                Ok(placement)
            }
            Err(err) => {
                if host != here
                    && !found.scans.contains_key(here)
                    && let Ok(own) = self.scan_machine(ctx, here).await
                {
                    found.scans.insert(here.into(), own);
                }
                let name_of = |host: &str| names.of(self, host);
                Err(clone_refusal(
                    &err.to_string(),
                    &url,
                    &found,
                    host,
                    &name_of,
                ))
            }
        }
    }

    /// A clone whose origin has an old name of the repository, and that name.
    async fn renamed_clone(
        &self,
        ctx: &CancelCtx,
        id: &Identity,
        scan: &RepositoryScan,
    ) -> Option<(String, Identity)> {
        let client = self.repositories.github.clients.get(&id.host)?;
        let question = RenameQuestion::about(scan, &id.host)?;
        let answer = client
            .graphql(ctx, &question.query(), Variables::new())
            .await;
        let answer = answer.map_err(|err| err.to_string());
        let renamed = answer.and_then(|answer| {
            let renamed = question.renamed_to(id, &answer);
            renamed.map_err(|err| err.to_string())
        });
        renamed.unwrap_or_else(|err| {
            self.logf(&format!("repository rename check for {id}: {err}"));
            None
        })
    }

    async fn answer_repository_resolve(
        self: Arc<Self>,
        from: From<Self>,
        m: RepositoryResolveMessage,
    ) {
        let resolved = self.resolve_repository(&m).await;
        let mut result = RepositoryResolveResultMessage {
            request_id: m.request_id,
            success: resolved.is_ok(),
            ..RepositoryResolveResultMessage::new()
        };
        match resolved {
            Ok((identity, placement)) => {
                result.identity = Some(identity);
                result.placement = placement;
            }
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn resolve_repository(
        self: &Arc<Self>,
        m: &RepositoryResolveMessage,
    ) -> Result<(String, Option<RepositoryPlacement>), HandlerError> {
        self.require_repository_resolver()?;
        let host = match m.host.as_deref().unwrap_or_default().trim() {
            "" => self.store.machine_id().to_string(),
            name => self.read_machine(name).await?.id().to_string(),
        };
        let ctx = self.life.ctx();
        let asked = std::slice::from_ref(&host);
        let found = self.identify_repository(ctx, &m.repo, asked).await?;
        let identity = found.identity.to_string();
        if !m.place {
            return Ok((identity, None));
        }
        let quiet = |_| Box::pin(async {}) as BoxFuture<()>;
        let placed = self.place_repository(ctx, found, &host, "", &quiet).await?;
        Ok((identity, Some(placed)))
    }
}
