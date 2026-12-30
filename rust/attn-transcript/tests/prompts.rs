//! What a launch and a delegation put into the texts that an agent reads. The words themselves are free to change.

use attn_protocol::{DelegationRole, DelegationRolesResult};
use attn_transcript::prompts::{self, Launch, LaunchBot, LaunchProfileInstructions};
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
        ..plain()
    };
    let vent = || Launch {
        vent: true,
        ..plain()
    };
    let with = |setting: &str| Launch {
        settings: vec![setting.into()],
        ..plain()
    };
    let profile_instructions = |text: &str, cut| Launch {
        profile_instructions: LaunchProfileInstructions {
            text: text.into(),
            cut,
        },
        ..plain()
    };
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
        (
            "bot's worker",
            Launch {
                asks: true,
                ..plain()
            },
            Launch {
                asks: true,
                bot_worker: true,
                ..plain()
            },
        ),
        (
            "profile instructions",
            plain(),
            profile_instructions("Answer in Swedish.", false),
        ),
        (
            "cut profile instructions",
            profile_instructions("Answer in Swedish.", false),
            profile_instructions("Answer in Swedish.", true),
        ),
        ("modules", plain(), with("modules_enabled")),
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
        ("bot chat", bot(|_| {}), bot(|bot| bot.in_bot_chat = true)),
    ];
    for (part, without, with) in changes {
        assert_ne!(without.instructions(), with.instructions(), "{part}");
    }
}

#[test]
fn a_launch_carries_the_words_it_is_given() {
    let launch = Launch {
        garden: true,
        garden_beds: "land, ink".into(),
        agent_tools: true,
        crew: "Keel keeps the ship.".into(),
        intent_map: "Reach for the map.".into(),
        ..bot(|bot| {
            bot.instructions = "Water the plants.".into();
            bot.skills = "- Repot: When a root shows.".into();
        })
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
        "- Repot: When a root shows.",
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
fn chat_presentation_and_chat_place_stay_scoped_to_chats() {
    let prefix = |text: &'static str| text.split("{{").next().unwrap().trim();
    let presentation = prefix(include_str!(
        "../../../internal/prompts/content/agents/chat/presentation.md"
    ));
    let presentation_artifact =
        include_str!("../../../internal/prompts/content/agents/chat/presentation-artifact.md")
            .trim();
    let presentation_surface =
        include_str!("../../../internal/prompts/content/agents/chat/presentation-surface.md")
            .trim();
    let open_tell_tools =
        include_str!("../../../internal/prompts/content/agents/chat/open-tell-tools.md").trim();
    let open_tell_cli =
        include_str!("../../../internal/prompts/content/agents/chat/open-tell-cli.md").trim();
    let ask_visuals_terminal = prefix(include_str!(
        "../../../internal/prompts/content/agents/ask/visuals.md"
    ));
    let ask_visuals_chat = prefix(include_str!(
        "../../../internal/prompts/content/agents/ask/visuals-chat.md"
    ));
    let ask_visuals_chat_artifact =
        include_str!("../../../internal/prompts/content/agents/ask/visuals-chat-artifact.md")
            .trim();
    let ask_visuals_chat_surface =
        include_str!("../../../internal/prompts/content/agents/ask/visuals-chat-surface.md").trim();
    let ask_rules = prefix(include_str!(
        "../../../internal/prompts/content/agents/ask/rules.md"
    ));

    let all_settings: Vec<String> = prompts::hint_settings()
        .into_iter()
        .map(String::from)
        .collect();
    let terminal_cli = Launch {
        garden: true,
        asks: true,
        settings: all_settings.clone(),
        ..Launch::default()
    };
    let terminal_tools = Launch {
        agent_tools: true,
        ..terminal_cli.clone()
    };
    for (name, launch) in [
        ("terminal CLI", &terminal_cli),
        ("terminal tools", &terminal_tools),
    ] {
        let told = launch.instructions();
        assert!(
            told.contains(ask_visuals_terminal)
                && !told.contains(presentation)
                && !told.contains(ask_visuals_chat),
            "{name} leaked chat presentation or chat ask visuals:\n{told}"
        );
        assert!(
            !launch.shell_hints().contains("attn chat place"),
            "{name} shell hints include attn chat place:\n{}",
            launch.shell_hints()
        );
        assert!(
            !told.contains("attn chat place") && !told.contains("chat_place"),
            "{name} mentions chat_place:\n{told}"
        );
    }

    let chat_tools = Launch {
        chat: true,
        ..terminal_tools.clone()
    };
    let chat_told = chat_tools.instructions();
    for want in [
        presentation,
        presentation_artifact,
        presentation_surface,
        open_tell_tools,
        ask_visuals_chat,
        ask_visuals_chat_artifact,
        ask_visuals_chat_surface,
    ] {
        assert!(
            chat_told.contains(want),
            "chat tools launch omits {want:?}:\n{chat_told}"
        );
    }
    assert!(
        !chat_told.contains(ask_visuals_terminal),
        "chat tools launch includes terminal ask visuals:\n{chat_told}"
    );

    let chat_cli = Launch {
        chat: true,
        ..terminal_cli.clone()
    };
    assert!(
        chat_cli.shell_hints().contains("`attn chat place`"),
        "chat CLI shell hints with modules_enabled on omit attn chat place:\n{}",
        chat_cli.shell_hints()
    );
    let chat_cli_told = chat_cli.instructions();
    assert!(
        chat_cli_told.contains(presentation) && chat_cli_told.contains(open_tell_cli),
        "chat CLI launch omits presentation or CLI open/tell spellings:\n{chat_cli_told}"
    );
    let chat_cli_no_settings = Launch {
        settings: Vec::new(),
        ..chat_cli.clone()
    };
    assert!(
        !chat_cli_no_settings
            .shell_hints()
            .contains("attn chat place"),
        "chat CLI shell hints without modules_enabled include attn chat place"
    );

    let chat_no_asks = Launch {
        asks: false,
        settings: Vec::new(),
        ..chat_tools.clone()
    };
    let no_asks_told = chat_no_asks.instructions();
    assert!(no_asks_told.contains(presentation));
    for omitted in [
        ask_rules,
        ask_visuals_chat,
        presentation_artifact,
        presentation_surface,
    ] {
        assert!(
            !no_asks_told.contains(omitted),
            "chat launch with asks, artifacts, and modules off includes {omitted:?}"
        );
    }

    for (name, launch) in [
        ("bot chat", bot(|b| b.in_bot_chat = true)),
        ("bot routine", bot(|_| {})),
        (
            "bot worker chat",
            Launch {
                bot_worker: true,
                ..chat_tools
            },
        ),
    ] {
        let launch = Launch {
            asks: true,
            agent_tools: true,
            settings: all_settings.clone(),
            ..launch
        };
        let told = launch.instructions();
        assert!(
            !told.contains(presentation) && !told.contains(ask_visuals_chat),
            "{name} includes chat presentation or chat ask visuals"
        );
    }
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
