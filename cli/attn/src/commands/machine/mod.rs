mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use attn_protocol::{MachineReading, MachinesResult};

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
    let rows: Vec<[String; 8]> = machines.iter().map(row).collect();
    let mut widths = HEADER.map(str::len);
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut out = String::new();
    for cells in std::iter::once(HEADER.map(String::from)).chain(rows) {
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
        machine.health.clone(),
        machine.reason.clone().unwrap_or_default(),
        cpu,
        memory,
        disk,
        agents,
        machine.reach.clone(),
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
