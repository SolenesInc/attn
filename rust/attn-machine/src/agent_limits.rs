//! How much memory an agent, with everything it starts, may use, and all agents of a machine together.

#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "macos")]
use darwin as system;
#[cfg(target_os = "linux")]
use linux as system;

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
    Agent { root: i32, id: String, why: String },
    Shared(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub agent: u64,
    pub shared: u64,
}

impl Limits {
    pub fn of(memory: u64, setting: &str) -> Result<Option<Limits>, String> {
        let memory = memory as f64;
        let agent = match parse(setting)? {
            Ceiling::Off => return Ok(None),
            Ceiling::Share(share) => memory * share,
            Ceiling::Size(size) => size,
        };
        let reserved = (memory * RESERVED_SHARE).max(RESERVED_AT_LEAST);
        let shared = memory - reserved.min(memory / 2.0);
        Ok(Some(Limits {
            agent: agent.min(shared) as u64,
            shared: shared as u64,
        }))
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
        "%" => Err("a percentage of the machine's memory goes from 1% to 100%".into()),
        _ if amount * scale >= SMALLEST => Ok(Ceiling::Size(amount * scale)),
        _ => Err("an agent needs at least 300MB to run".into()),
    }
}
