//! How much memory each agent and all of them together get on a machine, by its setting.

use std::time::SystemTime;

use attn_machine::agent_limits::{Agent, Limits, Met, check, over_limit};
use attn_machine::machinevitals::Process;

const GB: u64 = 1_000_000_000;

#[test]
fn an_agent_gets_three_quarters_and_all_of_them_leave_the_system_its_reserve() {
    let cases = [
        (2, "", Some((1_000, 1_000))),
        (4, "", Some((2_000, 2_000))),
        (8, "", Some((6_000, 6_000))),
        (16, "", Some((12_000, 14_000))),
        (24, "", Some((18_000, 21_600))),
        (64, "", Some((48_000, 57_600))),
        (64, "50%", Some((32_000, 57_600))),
        (64, "100%", Some((57_600, 57_600))),
        (64, "12GB", Some((12_000, 57_600))),
        (64, " 1.5 gb ", Some((1_500, 57_600))),
        (64, "400MB", Some((400, 57_600))),
        (64, "60GB", Some((57_600, 57_600))),
        (8, "1TB", Some((6_000, 6_000))),
        (64, "off", None),
    ];
    for (memory, setting, want) in cases {
        let limits = Limits::of(memory * GB, setting).unwrap();
        let megabytes = limits.map(|limits| (limits.agent / 1_000_000, limits.shared / 1_000_000));
        assert_eq!(megabytes, want, "{memory} GB with {setting:?}");
    }
}

#[test]
fn a_limit_that_would_end_every_agent_or_means_nothing_is_refused() {
    for setting in [
        "0%",
        "101%",
        "12",
        "12MB",
        "-5GB",
        "GB",
        "infGB",
        "nan%",
        "on",
        "75 percent",
    ] {
        assert!(check(setting).is_err(), "{setting:?} was taken");
    }
}

fn process(pid: i32, parent: i32, command: &str, megabytes: u64) -> Process {
    let program = command.split(' ').next().unwrap();
    Process {
        pid,
        parent,
        started: SystemTime::UNIX_EPOCH,
        name: program.rsplit('/').next().unwrap().into(),
        command: command.into(),
        user: "me".into(),
        cpu_cores: 0.0,
        ended_cores: 0.0,
        memory: megabytes * 1_000_000,
        unreadable: false,
    }
}

fn agent(root: i32, megabytes: u64) -> Agent {
    Agent {
        id: root.to_string(),
        root,
        limit: Some(megabytes * 1_000_000),
    }
}

#[test]
fn the_largest_programs_end_until_the_agent_is_within_its_limit_and_its_harness_never() {
    let ended = |processes: &[Process], agents: &[Agent], shared: u64| -> Vec<(i32, Met)> {
        over_limit(processes, agents, Some(shared * 1_000_000))
            .iter()
            .map(|over| (over.program.pid, over.met))
            .collect()
    };
    let build = [
        process(10, 1, "claude", 250),
        process(11, 10, "make", 5),
        process(12, 11, "rustc", 300),
        process(13, 11, "rustc", 200),
        process(14, 11, "rustc", 100),
        process(20, 1, "claude", 100),
        process(21, 20, "cargo", 250),
        process(99, 1, "firefox", 900),
    ];
    let own = |met| (12, met);
    assert_eq!(ended(&build, &[agent(10, 900), agent(20, 900)], 2000), []);
    assert_eq!(
        ended(&build, &[agent(10, 800), agent(20, 800)], 2000),
        [own(Met::Agent)]
    );
    assert_eq!(
        ended(&build, &[agent(10, 400), agent(20, 800)], 2000),
        [own(Met::Agent), (13, Met::Agent)]
    );
    assert_eq!(
        ended(&build, &[agent(10, 1000), agent(20, 1000)], 1000),
        [own(Met::Shared)]
    );
    assert_eq!(ended(&build, &[agent(10, 240)], 2000), []);

    let from_npm = [
        process(10, 1, "node /usr/bin/codex.js app-server", 50),
        process(11, 10, "/opt/codex/bin/codex app-server", 600),
        process(12, 11, "node server.js", 200),
        process(13, 12, "node worker.js", 150),
    ];
    assert_eq!(
        ended(&from_npm, &[agent(10, 900)], 2000),
        [(12, Met::Agent)]
    );
}
