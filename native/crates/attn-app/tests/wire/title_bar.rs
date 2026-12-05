use attn_protocol::{
    InitialStateMessage, MachineAgents, MachineReading, MachinesReadResultMessage, Profile,
    SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World, message};

fn world() -> World {
    World::start(Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            ..Profile::default()
        }]),
        ..InitialStateMessage::new()
    }))
}

fn left_to_right(world: &mut World, keys: &[&str]) -> Vec<String> {
    let mut placed: Vec<(f64, String)> = keys
        .iter()
        .map(|key| (world.rect(key)[0], (*key).to_owned()))
        .collect();
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    placed.into_iter().map(|(_, key)| key).collect()
}

#[test]
fn the_title_bar_keeps_its_tools_left_and_its_panels_right() {
    let mut world = world();
    let tools = [
        "titlebar.new",
        "titlebar.commands",
        "titlebar.flow",
        "titlebar.sidebar",
        "titlebar.notifications",
    ];
    let panels = [
        "titlebar.garden",
        "titlebar.notebook",
        "titlebar.ledger",
        "titlebar.automations",
        "titlebar.asks",
        "titlebar.profile",
    ];
    let all: Vec<&str> = tools.iter().chain(panels.iter()).copied().collect();
    assert_eq!(left_to_right(&mut world, &all), all);

    let window = world.rect("window");
    let tools_end = world.rect("titlebar.notifications");
    let panels_start = world.rect("titlebar.garden");
    let pill = world.rect("titlebar.profile");
    assert!(
        tools_end[0] + tools_end[2] < window[2] / 2.0 && panels_start[0] > window[2] / 2.0,
        "the tools sit at the window's left and the panels at its right"
    );
    let right = world.rect("titlebar.right");
    assert_eq!(
        pill[0] + pill[2],
        right[0] + right[2],
        "the profile pill ends the title bar"
    );
}

fn machine(id: &str, name: &str, health: &str) -> MachineReading {
    MachineReading {
        id: id.into(),
        name: name.into(),
        health: health.into(),
        reach: "reachable".into(),
        agents: MachineAgents {
            live: 4,
            working: 1,
        },
        ..MachineReading::default()
    }
}

fn world_with_three_machines_not_ok() -> World {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            ..Profile::default()
        }]),
        settings: Some([("machines_enabled".to_owned(), "true".to_owned())].into()),
        ..InitialStateMessage::new()
    });
    daemon.on("machines_read", |_| {
        message(MachinesReadResultMessage {
            success: true,
            machines: vec![
                machine("home-id", "home", "busy"),
                machine("oma", "oma", "strained"),
                machine("sandbox", "ai-sandbox", "unreachable"),
            ],
            ..MachinesReadResultMessage::new()
        })
    });
    World::start_sized(daemon, (1280.0, 800.0))
}

#[test]
fn the_machines_chip_leaves_the_panels_in_the_window() {
    let mut world = world_with_three_machines_not_ok();
    let chip = world.screen().find(Target::key("titlebar.machines"));
    assert_eq!(
        chip.and_then(|n| n.name).as_deref(),
        Some("Machines: ai-sandbox unreachable +2")
    );
    for (platform, leading, trailing) in [
        ("macOS", super::MACOS_WINDOW_CONTROLS, 0.0),
        ("Linux", 0.0, LINUX_CAPTION_BUTTONS),
    ] {
        world.window_controls_take(leading, trailing);
        let edge = world.rect("window")[2] - f64::from(trailing);
        for key in [
            "titlebar.machines",
            "titlebar.garden",
            "titlebar.notebook",
            "titlebar.ledger",
            "titlebar.automations",
            "titlebar.asks",
            "titlebar.instance",
            "titlebar.profile",
        ] {
            let [x, _, w, _] = world.rect(key);
            assert!(
                x >= 0.0 && x + w <= edge,
                "on {platform} {key} spans {x}..{}, past the edge at {edge}",
                x + w
            );
        }
    }
}

/// What Rune's own Linux frame reports its minimize, maximize and close buttons take of the title
/// bar's trailing edge, where the compositor draws no frame (WSLg, GNOME): a 7 point pad, three
/// 34 point cells and the two 3 point gaps between them.
const LINUX_CAPTION_BUTTONS: f32 = 115.0;

#[test]
fn the_title_bar_stands_one_gap_clear_of_the_windows_own_controls_at_either_edge_at_every_text_size_and_is_even_without_them()
 {
    let mut world = world();
    let mut clear_by = Vec::new();
    for (controls, leading, trailing) in [
        ("macOS's traffic lights", super::MACOS_WINDOW_CONTROLS, 0.0),
        ("Linux's caption buttons", 0.0, LINUX_CAPTION_BUTTONS),
    ] {
        world.window_controls_take(leading, trailing);
        let mut gaps = Vec::new();
        for tenths in 7..=15 {
            let scale = format!("{}", f64::from(tenths) / 10.0);
            world.daemon.emit(SettingsUpdatedMessage {
                settings: Some([("uiScale".to_owned(), scale.clone())].into()),
                ..SettingsUpdatedMessage::new()
            });
            world.settle();
            let zoom = f64::from(world.runtime().zoom());
            assert!((zoom - f64::from(tenths) / 10.0).abs() < 1e-6, "{scale}");
            let window = world.rect("window");
            let new = world.rect("titlebar.new");
            let pill = world.rect("titlebar.profile");
            let gap = if leading > 0.0 {
                new[0] * zoom - f64::from(leading)
            } else {
                (window[2] - (pill[0] + pill[2])) * zoom - f64::from(trailing)
            };
            gaps.push((scale, gap));
        }
        let first = gaps[0].1;
        assert!(first > 0.0, "the bar reaches under {controls}: {gaps:?}");
        for (scale, gap) in &gaps {
            assert!(
                (gap - first).abs() < 0.05,
                "at {scale} the bar stands {gap} window points clear of {controls}, not {first}: {gaps:?}"
            );
        }
        clear_by.push((controls, first));
    }
    assert!(
        (clear_by[0].1 - clear_by[1].1).abs() < 0.05,
        "the bar stands as far clear of the controls at either edge: {clear_by:?}"
    );

    world.window_controls_take(0.0, 0.0);
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some([("uiScale".to_owned(), "1".to_owned())].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    let window = world.rect("window");
    let pill = world.rect("titlebar.profile");
    assert_eq!(
        world.rect("titlebar.new")[0],
        window[2] - (pill[0] + pill[2]),
        "without the lights New starts as far in as the profile pill ends"
    );
}
