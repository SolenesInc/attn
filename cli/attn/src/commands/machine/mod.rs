mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use std::fmt::Write as _;

use attn_protocol::{MachineProcessGroup, MachineProcesses, MachineReading, MachinesResult};

struct Machine;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    command::run_group(run, &Machine, args)
}

impl Family for Machine {
    fn group(&self) -> &'static str {
        "machine"
    }

    fn flags(&self) -> &'static [&'static str] {
        table_generated::FLAGS
    }

    fn commands(&self) -> &'static [Command] {
        table_generated::COMMANDS
    }

    fn group_help(&self) -> &'static str {
        help_generated::GROUP_HELP
    }

    fn help(&self, verb: &str) -> &'static str {
        help_generated::help(verb)
    }

    fn usage(&self, verb: &str) -> &'static str {
        help_generated::usage(verb)
    }

    fn present(
        &self,
        run: &mut Run<'_>,
        cmd: &Command,
        _parsed: &Parsed,
        reply: &Reply,
    ) -> Result<(), Stop> {
        if cmd.name == "ps" {
            let result: MachineProcesses =
                command::decode(run, self, cmd, &command::result(reply))?;
            print_stdout(&processes(&result));
            return Ok(());
        }
        let result: MachinesResult = command::decode(run, self, cmd, &command::result(reply))?;
        print_stdout(&table(&result.machines));
        Ok(())
    }
}

const HEADER: [&str; 8] = [
    "MACHINE",
    "HEALTH",
    "WHY",
    "CPU",
    "MEMORY",
    "DISK FREE",
    "AGENTS",
    "REACH",
];

fn table(machines: &[MachineReading]) -> String {
    aligned(HEADER, machines.iter().map(row).collect())
}

const PROCESS_HEADER: [&str; 5] = ["OWNER / COMMAND", "PID", "CPU", "MEMORY", "USER"];

const SHOWN_COMMAND: usize = 72;

fn processes(result: &MachineProcesses) -> String {
    let mut rows = Vec::new();
    for group in &result.groups {
        rows.push(group_row(group));
        for process in &group.processes {
            rows.push([
                format!("  {}", shortened(&process.command)),
                process.pid.to_string(),
                process
                    .cpu_cores
                    .map_or_else(|| "—".to_string(), |cores| format!("{cores:.1}")),
                process.memory.map_or_else(|| "—".to_string(), resident),
                process.user.clone(),
            ]);
        }
        if let Some(cores) = group.ended_cpu_cores {
            rows.push([
                "  (ended since the last reading)".to_string(),
                String::new(),
                format!("{cores:.1}"),
                String::new(),
                String::new(),
            ]);
        }
    }
    let shown: usize = result
        .groups
        .iter()
        .map(|group| group.processes.len())
        .sum();
    let mut out = aligned(PROCESS_HEADER, rows);
    let _ = writeln!(
        out,
        "{shown} of {} processes. CPU is busy cores over the last {:.1} s.",
        result.total,
        seconds(result.cpu_window_ms)
    );
    if result
        .groups
        .iter()
        .any(|group| most(group).is_some_and(|(_, own)| own))
    {
        let _ = writeln!(
            out,
            "+ A marked agent or terminal has a memory limit of its own until it closes."
        );
    }
    out
}

fn group_row(group: &MachineProcessGroup) -> [String; 5] {
    let owner = group.owner.as_ref().map_or_else(
        || "not started by attn".to_string(),
        |owner| match &owner.kind {
            attn_protocol::MachineProcessOwnerKind::Attn => "attn".to_string(),
            kind => format!("{} ({kind})", owner.name),
        },
    );
    let count = match group.count {
        1 => "1 process".to_string(),
        n => format!("{n} processes"),
    };
    [
        owner,
        String::new(),
        format!("{:.1}", group.cpu_cores),
        match most(group) {
            None => resident(group.memory),
            Some((limit, own)) => {
                let mark = if own { " +" } else { "" };
                format!("{} of {}{mark}", resident(group.memory), resident(limit))
            }
        },
        count,
    ]
}

/// The most memory the group may use, and whether that is a limit of its own.
fn most(group: &MachineProcessGroup) -> Option<(i64, bool)> {
    let owner = group.owner.as_ref()?;
    let limit = owner.memory_limit.filter(|limit| *limit > 0)?;
    Some((limit, owner.memory_limit_own.unwrap_or_default()))
}

fn shortened(command: &str) -> String {
    let command = command.split_whitespace().collect::<Vec<_>>().join(" ");
    if command.chars().count() <= SHOWN_COMMAND {
        return command;
    }
    let kept: String = command.chars().take(SHOWN_COMMAND - 1).collect();
    format!("{kept}…")
}

#[allow(clippy::cast_precision_loss)]
fn resident(value: i64) -> String {
    if value < 1_000_000_000 {
        format!("{:.0} MB", value as f64 / 1e6)
    } else {
        bytes(value)
    }
}

#[allow(clippy::cast_precision_loss)]
fn seconds(milliseconds: i64) -> f64 {
    milliseconds as f64 / 1000.0
}

fn aligned<const N: usize>(header: [&str; N], rows: Vec<[String; N]>) -> String {
    let mut widths = header.map(str::len);
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut out = String::new();
    for cells in std::iter::once(header.map(String::from)).chain(rows) {
        let line: Vec<String> = cells
            .iter()
            .zip(widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        out.push_str(line.join("   ").trim_end());
        out.push('\n');
    }
    out
}

fn row(machine: &MachineReading) -> [String; 8] {
    let agents = match machine.agents.working {
        0 => machine.agents.live.to_string(),
        working => format!("{} ({working} working)", machine.agents.live),
    };
    let (cpu, memory, disk) = machine.vitals.as_ref().map_or_else(
        || ("—".to_string(), "—".to_string(), "—".to_string()),
        |vitals| {
            let disk = vitals
                .disks
                .iter()
                .map(|disk| disk.free)
                .min()
                .map_or_else(|| "—".to_string(), bytes);
            (
                format!("{:.1} of {}", vitals.cpu_busy_cores, vitals.capacity.cores),
                format!(
                    "{} available of {}",
                    bytes(vitals.memory_available),
                    gigabytes_whole(vitals.capacity.memory)
                ),
                disk,
            )
        },
    );
    [
        machine.name.clone(),
        machine.health.to_string(),
        machine.reason.clone().unwrap_or_default(),
        cpu,
        memory,
        disk,
        agents,
        machine.reach.to_string(),
    ]
}

#[allow(clippy::cast_precision_loss)]
fn bytes(value: i64) -> String {
    let gigabytes = value as f64 / 1e9;
    if gigabytes < 10.0 {
        format!("{gigabytes:.1} GB")
    } else {
        format!("{gigabytes:.0} GB")
    }
}

#[allow(clippy::cast_precision_loss)]
fn gigabytes_whole(value: i64) -> String {
    format!("{:.0}", value as f64 / 1e9)
}
