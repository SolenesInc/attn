//! Each agent gets a systemd scope of its own, in one slice that holds all agents of the attn instance.

use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::time::Duration;

use attn_foundation::session_bus::{connect, told};
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::os_error;
use futures_util::StreamExt;
use zbus::message::Body;
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream};

use super::{Agent, Asked, Failure};
use crate::machine_processes::owners;
use crate::machinevitals::{is_running, parents};

// systemd gives the programs of a user 200, and 1000 is the most.
const ENDS_FIRST: i32 = 300;

// Receipt: s-g1ks0p F5.
const SWAP: u64 = 1_000_000_000;

const NO_LIMIT: u64 = u64::MAX;

// A tripwire for a user manager that hangs. Receipt: s-g1ks0p F6.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

const SYSTEMD: &str = "org.freedesktop.systemd1";
const MANAGER_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";

type Properties<'a> = Vec<(&'a str, Value<'a>)>;

pub struct Limiter {
    slice: String,
    set: HashMap<String, Option<u64>>,
}

struct Tree {
    agent: Agent,
    cgroup: String,
}

/// An instance's slice lies in the one of the production instance, so what that allows holds for both.
fn slice_of(instance: &str) -> String {
    match instance {
        "" => "attnagents.slice".into(),
        // systemd reads a dash in the name of a slice as the slice above it.
        name => format!("attnagents-{}.slice", name.replace('-', "\\x2d")),
    }
}

/// An agent can start attn again from its shell. The daemon, and what it starts, is the user's and not the agent's.
pub async fn leave_agent(instance: &str) -> Result<(), String> {
    let me = std::process::id() as i32;
    let here = files::run(move |fs| cgroup(fs, me)).await;
    let (above, _) = here
        .as_deref()
        .unwrap_or_default()
        .rsplit_once('/')
        .unwrap_or_default();
    if !above.ends_with(&format!("/{}", slice_of(instance))) {
        return Ok(());
    }
    let left = attn_rt::realtime::io_timeout(ANSWER_WITHIN, async {
        let scope = format!("attnd-{me}.scope");
        Systemd::open()
            .await?
            .start_scope(&scope, me, Vec::new())
            .await
    });
    left.await.unwrap_or_else(|_| Err(no_answer()))
}

/// Ends this process no sooner than the daemon before it, when an agent started it. Returns what the next one goes by.
pub fn end_as_before(fs: &Fs, before: Option<i32>) -> Option<i32> {
    let me = std::process::id() as i32;
    order_end(fs, me, false, before.unwrap_or(ENDS_FIRST));
    end_order(fs, me).filter(|order| *order < ENDS_FIRST)
}

fn no_answer() -> String {
    format!("the systemd user manager did not answer within {ANSWER_WITHIN:?}")
}

impl Limiter {
    pub fn new(instance: &str) -> Limiter {
        Limiter {
            slice: slice_of(instance),
            set: HashMap::new(),
        }
    }

    pub async fn apply(&mut self, asked: Asked) -> Vec<Failure> {
        let trees = match look(asked.agents, asked.ends_agents_first).await {
            Ok(trees) => trees,
            Err(why) => return vec![Failure::Unavailable(why)],
        };
        let scopes = trees.iter().filter_map(|tree| self.scope_of(tree));
        let scopes: HashSet<String> = scopes.collect();
        self.set
            .retain(|unit, _| *unit == self.slice || scopes.contains(unit));
        let was_limited = self.set.get(&self.slice).is_some_and(Option::is_some);
        if asked.shared.is_none() && scopes.is_empty() && !was_limited {
            return Vec::new();
        }
        let applied = attn_rt::realtime::io_timeout(ANSWER_WITHIN, async {
            let systemd = Systemd::open().await?;
            Ok(self.apply_with(&systemd, trees, asked.shared).await)
        });
        match applied.await {
            Ok(Ok(failures)) => failures,
            Ok(Err(why)) => vec![Failure::Unavailable(why)],
            Err(_) => vec![Failure::Unavailable(no_answer())],
        }
    }

    async fn apply_with(
        &mut self,
        systemd: &Systemd,
        trees: Vec<Tree>,
        shared: Option<u64>,
    ) -> Vec<Failure> {
        let mut failures = Vec::new();
        let slice = self.slice.clone();
        if let Err(why) = self.set_limit(systemd, slice, shared).await {
            failures.push(Failure::Shared(why));
        }
        for tree in trees {
            let limited = match (self.scope_of(&tree), tree.agent.limit) {
                (Some(scope), limit) => self.set_limit(systemd, scope, limit).await,
                (None, Some(limit)) => self.place(systemd, &tree, limit).await,
                (None, None) => Ok(()),
            };
            if let Err(why) = limited {
                let Agent { id, root, .. } = tree.agent;
                failures.push(Failure::Agent { root, id, why });
            }
        }
        failures
    }

    /// The scope that an earlier placement gave the agent. Its name keeps the session that the agent had then.
    fn scope_of(&self, tree: &Tree) -> Option<String> {
        let (above, scope) = tree.cgroup.rsplit_once('/')?;
        let its = scope.ends_with(&format!("-{}.scope", tree.agent.root));
        (its && above.ends_with(&format!("/{}", self.slice))).then(|| scope.to_owned())
    }

    async fn set_limit(
        &mut self,
        systemd: &Systemd,
        unit: String,
        limit: Option<u64>,
    ) -> Result<(), String> {
        if self.set.get(&unit) == Some(&limit) {
            return Ok(());
        }
        systemd.set_limit(&unit, limit, unit == self.slice).await?;
        self.set.insert(unit, limit);
        Ok(())
    }

    async fn place(&mut self, systemd: &Systemd, tree: &Tree, limit: u64) -> Result<(), String> {
        let Agent { id, root, .. } = &tree.agent;
        let scope = format!("attn-{id}-{root}.scope");
        let limits = vec![
            ("Slice", self.slice.as_str().into()),
            ("MemoryMax", limit.into()),
            ("MemorySwapMax", SWAP.into()),
        ];
        if let Err(why) = systemd.start_scope(&scope, *root, limits).await {
            return match runs(*root).await {
                true => Err(why),
                false => Ok(()),
            };
        }
        self.set.insert(scope.clone(), Some(limit));
        let mut refused = HashMap::new();
        loop {
            let mut left = left_in(tree.cgroup.clone(), *root).await?;
            left.retain(|pid| !refused.contains_key(pid));
            if left.is_empty() {
                break;
            }
            for pid in left {
                if let Err(why) = systemd.attach(&scope, pid).await {
                    refused.insert(pid, why);
                }
            }
        }
        for (pid, why) in refused {
            if runs(pid).await {
                return Err(format!("process {pid} of it stays outside: {why}"));
            }
        }
        Ok(())
    }
}

async fn runs(pid: i32) -> bool {
    files::run(move |fs| is_running(fs, pid)).await
}

fn cgroup(fs: &Fs, pid: i32) -> Option<String> {
    let raw = fs.read(format!("/proc/{pid}/cgroup")).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let unified = text.lines().find_map(|line| line.strip_prefix("0::"));
    unified.map(str::to_owned)
}

async fn look(agents: Vec<Agent>, ends_first: bool) -> Result<Vec<Tree>, String> {
    files::run(move |fs| {
        let roots = agents
            .iter()
            .map(|agent| (agent.root, agent.root))
            .collect();
        let own = end_order(fs, std::process::id() as i32).unwrap_or_default();
        let mut found = owners(parents(fs)?.into_iter(), &roots);
        // A process has the order of the one that started it, which may have been the old one until just now.
        while found
            .keys()
            .filter(|pid| order_end(fs, **pid, ends_first, own))
            .count()
            > 0
        {
            found = owners(parents(fs)?.into_iter(), &roots);
        }
        let trees = agents.into_iter().filter_map(|agent| {
            let cgroup = cgroup(fs, agent.root)?;
            Some(Tree { agent, cgroup })
        });
        Ok(trees.collect())
    })
    .await
}

/// The processes of the agent that are still where it was. Leaves out what it put into another cgroup itself, such as a
/// container.
async fn left_in(place: String, root: i32) -> Result<Vec<i32>, String> {
    files::run(move |fs| {
        let found = owners(parents(fs)?.into_iter(), &HashMap::from([(root, root)]));
        let its = found.into_keys().filter(|pid| *pid != root);
        Ok(its
            .filter(|pid| cgroup(fs, *pid).as_ref() == Some(&place))
            .collect())
    })
    .await
}

fn end_order_file(pid: i32) -> String {
    format!("/proc/{pid}/oom_score_adj")
}

fn end_order(fs: &Fs, pid: i32) -> Option<i32> {
    let raw = fs.read(end_order_file(pid)).ok()?;
    String::from_utf8_lossy(&raw).trim().parse().ok()
}

fn order_end(fs: &Fs, pid: i32, first: bool, own: i32) -> bool {
    let now = end_order(fs, pid);
    let wanted = match first {
        true => now.filter(|now| *now < ENDS_FIRST).map(|_| ENDS_FIRST),
        false => now
            .filter(|now| *now == ENDS_FIRST && own < ENDS_FIRST)
            .map(|_| own),
    };
    let mut file = OpenOptions::new();
    file.write(true);
    wanted.is_some_and(|wanted| {
        fs.open(&file, end_order_file(pid))
            .and_then(|mut file| file.write_all(wanted.to_string().as_bytes()))
            .is_ok()
    })
}

/// The user's systemd, on the bus of the session.
struct Systemd {
    conn: Connection,
}

impl Systemd {
    async fn open() -> Result<Systemd, String> {
        let systemd = Systemd {
            conn: connect().await?,
        };
        // Without it systemd sends no JobRemoved. It refuses a second one on the same connection.
        systemd.call_on(MANAGER, "Subscribe", &()).await?;
        let cgroup = systemd.cgroup().await?;
        let controllers = format!("/sys/fs/cgroup{cgroup}/cgroup.controllers");
        let read = files::run(move |fs| fs.read(&controllers)).await;
        let read =
            read.map_err(|err| format!("no cgroup v2 for the user manager: {}", os_error(&err)))?;
        let controllers = String::from_utf8_lossy(&read);
        match controllers.split_whitespace().any(|name| name == "memory") {
            true => Ok(systemd),
            false => Err("the systemd user manager may not limit memory".into()),
        }
    }

    async fn cgroup(&self) -> Result<String, String> {
        let asked = (MANAGER, "ControlGroup");
        let properties = "org.freedesktop.DBus.Properties";
        let answer = self.call_on(properties, "Get", &asked).await?;
        let value: OwnedValue = answer.deserialize().map_err(told)?;
        String::try_from(value).map_err(|err| err.to_string())
    }

    async fn call_on(
        &self,
        interface: &str,
        method: &str,
        args: &(impl serde::Serialize + DynamicType),
    ) -> Result<Body, String> {
        let called =
            self.conn
                .call_method(Some(SYSTEMD), MANAGER_PATH, Some(interface), method, args);
        Ok(called.await.map_err(told)?.body())
    }

    async fn start_scope(
        &self,
        scope: &str,
        root: i32,
        more: Properties<'_>,
    ) -> Result<(), String> {
        let ended = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(MANAGER)
            .and_then(|rule| rule.member("JobRemoved"))
            .map_err(told)?
            .build();
        let ended = MessageStream::for_match_rule(ended, &self.conn, None).await;
        let mut ended = ended.map_err(told)?;
        let mut properties: Properties = vec![
            ("Description", format!("attn {scope}").into()),
            ("PIDs", vec![root as u32].into()),
            // Without it systemd takes no more processes into the scope, and ends all of the scope when the kernel ends one
            // program.
            ("Delegate", true.into()),
            // systemd-oomd ends all of a scope too.
            ("ManagedOOMPreference", "omit".into()),
            ("CollectMode", "inactive-or-failed".into()),
        ];
        properties.extend(more);
        let others: Vec<(&str, Properties)> = Vec::new();
        let asked = (scope, "fail", properties, others);
        let job = self.call_on(MANAGER, "StartTransientUnit", &asked).await?;
        let job: OwnedObjectPath = job.deserialize().map_err(told)?;
        while let Some(message) = ended.next().await {
            let body = message.map_err(told)?.body();
            let removed: Result<(u32, OwnedObjectPath, String, String), _> = body.deserialize();
            match removed {
                Ok((_, path, _, result)) if path == job => {
                    return match result.as_str() {
                        "done" => Ok(()),
                        result => Err(format!("the start of {scope} ended as {result}")),
                    };
                }
                _ => {}
            }
        }
        Err("the systemd user manager hung up".into())
    }

    async fn attach(&self, scope: &str, pid: i32) -> Result<(), String> {
        let asked = (scope, "", vec![pid as u32]);
        let attached = self.call_on(MANAGER, "AttachProcessesToUnit", &asked).await;
        attached.map(|_| ())
    }

    async fn set_limit(
        &self,
        unit: &str,
        limit: Option<u64>,
        is_slice: bool,
    ) -> Result<(), String> {
        let mut properties: Properties = vec![("MemoryMax", limit.unwrap_or(NO_LIMIT).into())];
        if !is_slice {
            let swap = limit.map_or(NO_LIMIT, |_| SWAP);
            properties.push(("MemorySwapMax", swap.into()));
        }
        let until_reboot = true;
        let asked = (unit, until_reboot, properties);
        let set = self.call_on(MANAGER, "SetUnitProperties", &asked).await;
        set.map(|_| ())
    }
}
