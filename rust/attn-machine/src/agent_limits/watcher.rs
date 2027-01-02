//! Ends programs of the agents that use more than they may, where the kernel does not. An agent's harness is never ended.

use std::cmp::Reverse;
use std::collections::HashMap;

use attn_rt::files;

use super::{Agent, Ended, EndedBy, Hit, Met};
use crate::machine_processes::owners;
use crate::machinevitals::{Process, signal, unshared_memory};

#[derive(Default)]
pub(super) struct Watcher {
    agents: Vec<Agent>,
    shared: Option<u64>,
    hits: HashMap<i32, Hit>,
    woken: Vec<i32>,
}

/// A program to end, and the agent that runs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Over<'a> {
    pub root: i32,
    pub met: Met,
    pub program: &'a Process,
}

impl Watcher {
    pub fn watch(&mut self, agents: Vec<Agent>, shared: Option<u64>) {
        (self.agents, self.shared) = (agents, shared);
    }

    pub async fn check(&mut self, processes: &[Process]) {
        if self.agents.is_empty() {
            return;
        }
        let processes = of_agents(processes, &self.agents).await;
        for over in over_limit(&processes, &self.agents, self.shared) {
            let Process { pid, started, .. } = *over.program;
            if signal(pid, started, libc::SIGKILL).await.is_err() {
                continue;
            }
            let limit = self.agents.iter().find(|agent| agent.root == over.root);
            let hit = self.hits.entry(over.root).or_insert_with(|| Hit {
                root: over.root,
                limit: limit.and_then(|agent| agent.limit),
                met: over.met,
                count: 0,
                largest: None,
                on_memory_disks: 0,
                by: EndedBy::Attn,
            });
            hit.count += 1;
            let memory = over.program.memory;
            if hit
                .largest
                .as_ref()
                .is_none_or(|ended| ended.memory < memory)
            {
                hit.largest = Some(Ended {
                    name: over.program.name.clone(),
                    memory,
                });
            }
            if !self.woken.contains(&over.root) {
                self.woken.push(over.root);
            }
        }
    }

    /// Cancel safe.
    pub async fn next_hit(&mut self) -> i32 {
        match self.woken.pop() {
            Some(root) => root,
            None => std::future::pending().await,
        }
    }

    pub fn take_hits(&mut self) -> impl Iterator<Item = Hit> {
        self.woken.clear();
        std::mem::take(&mut self.hits).into_values()
    }
}

/// The processes of the agents, each with only the memory that it shares with no other.
async fn of_agents(processes: &[Process], agents: &[Agent]) -> Vec<Process> {
    let roots = agents.iter().map(|agent| (agent.root, ())).collect();
    let parents = processes
        .iter()
        .map(|process| (process.pid, process.parent));
    let owners = owners(parents, &roots);
    let its = processes
        .iter()
        .filter(|process| owners.contains_key(&process.pid));
    let its: Vec<Process> = its.cloned().collect();
    files::run(move |fs| {
        let alone = |process: Process| Process {
            memory: unshared_memory(fs, &process),
            ..process
        };
        its.into_iter().map(alone).collect()
    })
    .await
}

/// The largest programs of each agent over its limit, until it is within it, and then of all agents over the shared one.
/// An agent whose harness alone is over the limit loses nothing, because ending its programs would not help it.
pub fn over_limit<'a>(
    processes: &'a [Process],
    agents: &[Agent],
    shared: Option<u64>,
) -> Vec<Over<'a>> {
    let roots = agents
        .iter()
        .map(|agent| (agent.root, agent.root))
        .collect();
    let parents = processes
        .iter()
        .map(|process| (process.pid, process.parent));
    let owners = owners(parents, &roots);
    let mut programs: HashMap<i32, Vec<&Process>> = HashMap::new();
    for process in processes {
        if let Some(root) = owners.get(&process.pid) {
            programs.entry(*root).or_default().push(process);
        }
    }
    let mut over = Vec::new();
    let (mut kept, mut of_harnesses) = (Vec::new(), 0);
    for agent in agents {
        let of_agent = programs.remove(&agent.root).unwrap_or_default();
        let harness = harness(&of_agent, agent.root);
        let is_harness = |process: &&Process| harness.contains(&process.pid);
        let (harness, programs): (Vec<&Process>, _) = of_agent.into_iter().partition(is_harness);
        let harness = total(&harness);
        of_harnesses += harness;
        let programs = programs.into_iter().map(|program| (agent.root, program));
        let (ends, stays) = largest_over(programs.collect(), harness, agent.limit);
        over.extend(ends.into_iter().map(|(root, program)| Over {
            root,
            met: Met::Agent,
            program,
        }));
        kept.extend(stays);
    }
    let (ends, _) = largest_over(kept, of_harnesses, shared);
    over.extend(ends.into_iter().map(|(root, program)| Over {
        root,
        met: Met::Shared,
        program,
    }));
    over
}

type Program<'a> = (i32, &'a Process);

fn largest_over<'a>(
    mut programs: Vec<Program<'a>>,
    of_harnesses: u64,
    limit: Option<u64>,
) -> (Vec<Program<'a>>, Vec<Program<'a>>) {
    let Some(limit) = limit.filter(|limit| of_harnesses <= *limit) else {
        return (Vec::new(), programs);
    };
    programs.sort_by_key(|(_, program)| Reverse(program.memory));
    let mut used = of_harnesses
        + programs
            .iter()
            .map(|(_, program)| program.memory)
            .sum::<u64>();
    let mut ends = 0;
    while used > limit {
        used -= programs[ends].1.memory;
        ends += 1;
    }
    let stays = programs.split_off(ends);
    (programs, stays)
}

fn total(processes: &[&Process]) -> u64 {
    processes.iter().map(|process| process.memory).sum()
}

/// The root process, and the harness below it when the root is a script of the same name that starts it, as npm installs one.
fn harness(processes: &[&Process], root: i32) -> Vec<i32> {
    let script = processes.iter().find(|process| process.pid == root);
    let words = script.and_then(|script| script.command.split_once(' '));
    let script = words
        .filter(|(runs, _)| stem(runs) == "node")
        .map(|(_, rest)| stem(rest.split(' ').next().unwrap_or_default()));
    let started = processes
        .iter()
        .filter(|process| process.parent == root && Some(process.name.as_str()) == script);
    started.map(|process| process.pid).chain([root]).collect()
}

fn stem(path: &str) -> &str {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    name.strip_suffix(".js").unwrap_or(name)
}
