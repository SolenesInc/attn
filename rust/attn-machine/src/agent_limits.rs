//! How much memory an agent, with everything it starts, may use, and all agents of a machine together.

#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "macos")]
use darwin as system;
#[cfg(target_os = "linux")]
use linux as system;

use std::collections::HashSet;

pub use system::{Limiter, end_as_before, leave_agent};

const DEFAULT_SHARE: f64 = 0.75;

// Receipt: s-g1ks0p F3.
const RESERVED_SHARE: f64 = 0.10;
const RESERVED_AT_LEAST: f64 = 2.0 * GIGABYTE;

// A lower limit would end every agent at once. Receipt: s-vyjc74.
const SMALLEST: f64 = 300.0 * MEGABYTE;

const MEGABYTE: f64 = 1e6;
const GIGABYTE: f64 = 1e9;
const TERABYTE: f64 = 1e12;

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub id: String,
    pub root: i32,
    pub limit: Option<u64>,
}

pub struct Asked {
    /// Whether the kernel ends programs of agents before the user's when the whole machine runs out of memory.
    pub ends_agents_first: bool,
    pub agents: Vec<Agent>,
    pub shared: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    Unavailable(String),
    Agent {
        root: i32,
        id: String,
        why: String,
    },
    Shared(String),
    /// The limits hold, but what they end stays untold.
    Unnoticed(String),
}

#[derive(Default)]
pub struct Applied {
    /// The root processes of the agents that have the limit they were asked to have.
    pub limited: HashSet<i32>,
    pub failures: Vec<Failure>,
}

/// The kernel ended programs of an agent, all within a short time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub root: i32,
    /// The agent's own.
    pub limit: Option<u64>,
    pub met: Met,
    pub count: u64,
    pub largest: Option<Ended>,
    pub on_memory_disks: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Met {
    Agent,
    Shared,
    Machine,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ended {
    pub name: String,
    pub memory: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub agent: u64,
    pub shared: u64,
    pub memory: u64,
}

impl Limits {
    pub fn of(capacity: u64, setting: &str) -> Result<Option<Limits>, String> {
        let memory = capacity as f64;
        let Some(agent) = parse(setting)?.of(memory) else {
            return Ok(None);
        };
        let reserved = (memory * RESERVED_SHARE).max(RESERVED_AT_LEAST);
        let shared = memory - reserved.min(memory / 2.0);
        Ok(Some(Limits {
            agent: agent.min(shared) as u64,
            shared: shared as u64,
            memory: capacity,
        }))
    }

    /// The limit of an agent that was given one of its own. It can be above the shared one.
    pub fn own(&self, limit: &str) -> Result<u64, String> {
        check_own(limit)?;
        let own = parse(limit)?.of(self.memory as f64);
        Ok(own.unwrap_or_default() as u64)
    }
}

impl Ceiling {
    fn of(self, memory: f64) -> Option<f64> {
        match self {
            Ceiling::Off => None,
            Ceiling::Share(share) => Some(memory * share),
            Ceiling::Size(size) => Some(size),
        }
    }
}

enum Ceiling {
    Share(f64),
    Size(f64),
    Off,
}

pub fn check(setting: &str) -> Result<(), String> {
    parse(setting).map(|_| ())
}

pub fn check_own(limit: &str) -> Result<(), String> {
    match parse(limit)? {
        Ceiling::Off => Err("you cannot turn the limit off for one agent: give a size such as 60GB, or a percentage such as 90%".into()),
        _ => Ok(()),
    }
}

fn parse(setting: &str) -> Result<Ceiling, String> {
    let text = setting.trim().to_ascii_lowercase();
    match text.as_str() {
        "" => return Ok(Ceiling::Share(DEFAULT_SHARE)),
        "off" => return Ok(Ceiling::Off),
        _ => {}
    }
    let refused = || {
        let given = attn_rt::golang::quote(setting.trim());
        format!(
            "{given} is not a memory limit: give a percentage such as 75%, a size such as 12GB, or off"
        )
    };
    let units = [
        ("%", 0.01),
        ("mb", MEGABYTE),
        ("gb", GIGABYTE),
        ("tb", TERABYTE),
    ];
    let split = |(unit, scale)| Some((text.strip_suffix(unit)?.trim_end(), unit, scale));
    let (number, unit, scale) = units.into_iter().find_map(split).ok_or_else(refused)?;
    if !number.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(refused());
    }
    let amount = number.parse::<f64>().map_err(|_| refused())?;
    match unit {
        "%" if (1.0..=100.0).contains(&amount) => Ok(Ceiling::Share(amount * scale)),
        "%" => Err("a percentage of the machine's memory must be from 1% to 100%".into()),
        _ if amount * scale >= SMALLEST => Ok(Ceiling::Size(amount * scale)),
        _ => Err("an agent needs at least 300MB to run".into()),
    }
}

/// A size as people read it, and never more than it is, so that a limit named in it can be asked for.
pub fn said(bytes: u64) -> String {
    let (size, unit) = match bytes as f64 {
        bytes if bytes < GIGABYTE => ((bytes / MEGABYTE).floor(), "MB"),
        bytes => ((bytes / GIGABYTE * 10.0).floor() / 10.0, "GB"),
    };
    format!("{size} {unit}")
}
