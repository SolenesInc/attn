//! What a launch and a delegation put into the texts that an agent reads. The words themselves are free to change.

use attn_foundation::setting;
use attn_protocol::{DelegationRole, DelegationRolesResult};
use attn_transcript::prompts::{self, Launch, LaunchBot};
use serde_json::json;

fn bot(change: impl FnOnce(&mut LaunchBot)) -> Launch {
    let mut bot = LaunchBot {
        id: "bot-1".into(),
        name: "Ada".into(),
        folder: "/bots/ada".into(),
        ..LaunchBot::default()
    };
    change(&mut bot);
    Launch {
        bot,
        chat: true,
        ..Launch::default()
    }
}

#[test]
fn each_part_of_a_launch_changes_what_its_agent_is_told() {
    let plain = Launch::default;
    let garden = || Launch {
        garden: true,
        garden_v2: true,
        ..plain()
    };
    let vent = || Launch {
        vent: true,
        ..plain()
    };
    let shows = |shows: &str| {
        bot(|bot| {
            bot.in_bot_chat = true;
            bot.shows = shows.into();
        })
    };
    let with = |setting: &str| Launch {
        settings: vec![setting.into()],
        ..plain()
    };
    let last = shows(setting::BOT_CHAT_SHOWS_LAST);
    let sent = shows(setting::BOT_CHAT_SHOWS_SENT);
    let changes = [
        (
            "pull requests",
            plain(),
            Launch {
                self_report_pull_requests: true,
                ..plain()
            },
        ),
        (
            "garden",
            plain(),
            Launch {
                garden: true,
                ..plain()
            },
        ),
        (
            "garden v2",
            Launch {
                garden: true,
                ..plain()
            },
            garden(),
        ),
        (
            "beds",
            garden(),
            Launch {
                garden_beds: "land, ink".into(),
                ..garden()
            },
        ),
        (
            "asks",
            plain(),
            Launch {
                asks: true,
                ..plain()
            },
        ),
        ("vent", plain(), vent()),
        (
            "tool vents",
            vent(),
            Launch {
                tool_vents: true,
                ..vent()
            },
        ),
        (
            "chat",
            plain(),
            Launch {
                chat: true,
                ..plain()
            },
        ),
        (
            "crew",
            plain(),
            Launch {
                crew: "Keel keeps the ship.".into(),
                ..plain()
            },
        ),
        (
            "agent tools",
            garden(),
            Launch {
                agent_tools: true,
                ..garden()
            },
        ),
        (
            "peer tools",
            plain(),
            Launch {
                claude_code_peer_tools: true,
                ..plain()
            },
        ),
        ("modules", plain(), with("modules_enabled")),
        ("surfaces", plain(), with("surfaces_enabled")),
        ("artifacts", plain(), with("artifacts_enabled")),
        (
            "bot",
            Launch {
                chat: true,
                ..plain()
            },
            bot(|_| {}),
        ),
        ("cleared bot", bot(|_| {}), bot(|bot| bot.cleared = true)),
        ("bot chat", bot(|_| {}), last.clone()),
        ("what a bot chat shows", last, sent),
    ];
    for (part, without, with) in changes {
        assert_ne!(without.instructions(), with.instructions(), "{part}");
    }
}

#[test]
fn a_launch_carries_the_words_it_is_given() {
    let launch = Launch {
        garden: true,
        garden_v2: true,
        garden_beds: "land, ink".into(),
        agent_tools: true,
        crew: "Keel keeps the ship.".into(),
        intent_map: "Reach for the map.".into(),
        ..bot(|bot| bot.instructions = "Water the plants.".into())
    };
    let told = launch.instructions();
    for given in [
        "land, ink",
        "Keel keeps the ship.",
        "Reach for the map.",
        "Ada",
        "bot-1",
        "/bots/ada",
        "Water the plants.",
    ] {
        assert!(told.contains(given), "{given} is not in\n{told}");
    }
    assert!(!told.contains("{{"), "{told}");
}

#[test]
fn a_built_in_role_speaks_attns_words_and_an_own_role_its_own() {
    let templates = prompts::delegation_role_templates();
    let expanded = prompts::expand_delegation_roles(&templates);
    assert!(!expanded.is_empty());
    for role in &expanded {
        for text in [
            &role.name,
            &role.icon,
            &role.description,
            &role.instructions,
        ] {
            assert!(!text.trim().is_empty(), "{role:?}");
        }
    }
    let mut own = templates[0].clone();
    own.builtin = None;
    own.name = "Mine".into();
    own.instructions = "Do it my way.".into();
    let kept: Vec<DelegationRole> = prompts::expand_delegation_roles(std::slice::from_ref(&own));
    assert_eq!(json!(kept), json!([own]));
}

#[test]
fn the_roles_an_agent_reads_name_each_choice_and_the_fallback() {
    let result: DelegationRolesResult = serde_json::from_value(json!({
        "guidance": "Pick by the work.",
        "roles": [{"id": "mine", "enabled": true, "name": "Mine", "icon": "star", "description": "Digs.",
            "instructions": "Dig {{deep}}.", "default_choice_id": "b", "choices": [
                {"id": "a", "name": "Small", "when": "The hole is small.", "selection": {"harness": "codex", "model": "m-1", "effort": "high"}},
                {"id": "b", "name": "Large", "when": "Never shown.", "selection": {"harness": "claude", "model": "m-2", "effort": ""}}]}],
        "fallback": {"selection": {"harness": "codex", "model": "m-3", "effort": ""}, "instructions": "Fall back."}
    }))
    .unwrap();
    let told = prompts::delegation_roles_text(&result);
    for given in [
        "Pick by the work.",
        "Mine",
        "Digs.",
        "Dig {{deep}}.",
        "Small",
        "The hole is small.",
        "m-1",
        "Large",
        "m-2",
        "m-3",
        "Fall back.",
    ] {
        assert!(told.contains(given), "{given} is not in\n{told}");
    }
    assert!(!told.contains("Never shown."), "{told}");
}

#[test]
fn a_delegate_opens_with_its_task_and_the_guidance_of_its_role() {
    let guidance = prompts::delegation_execution_guidance("Builder", "Build it.");
    assert!(guidance.contains("Builder") && guidance.contains("Build it."));
    assert!(prompts::delegation_execution_guidance("", "Do it.").contains("Do it."));
    assert_eq!(prompts::delegation_execution_guidance("", " \n"), "");
    let opening = prompts::delegation_opening_with_guidance("Fix {{this}}.", &guidance);
    assert!(opening.contains("Fix {{this}}.") && opening.contains(guidance.trim()));
}
