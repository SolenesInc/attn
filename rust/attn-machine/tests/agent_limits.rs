//! How much memory each agent and all of them together get on a machine, by its setting.

use attn_machine::agent_limits::{Limits, check};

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
