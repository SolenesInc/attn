#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::BTreeMap;

use attn_protocol::{DelegationRole, DelegationRolesResult};
use attn_rt::golang;
use attn_transcript::prompts::{self, Files, Launch, LaunchBot};
use attn_transcript::{activity, classifier, hooks};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
struct Go {
    filled: String,
    blank: String,
    events: Vec<Event>,
    launches: Vec<Launched>,
    skills: Vec<Skill>,
    attn_stack: Vec<Leaf>,
    hint_settings: Vec<String>,
    attn_map: [String; 2],
    delegation: BTreeMap<String, BTreeMap<String, String>>,
    asked: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Event {
    recipient: String,
    event: String,
    variables: Vec<String>,
    masks: Vec<u64>,
    sha256: String,
}

#[derive(Deserialize)]
struct Launched {
    launch: GoLaunch,
    instructions: String,
    shell_hints: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct GoLaunch {
    self_report_pull_requests: bool,
    garden: bool,
    garden_v2: bool,
    garden_beds: String,
    asks: bool,
    vent: bool,
    tool_vents: bool,
    settings: Option<Vec<String>>,
    chat: bool,
    crew: String,
    bot: GoBot,
    agent_tools: bool,
    intent_map: String,
    claude_code_peer_tools: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct GoBot {
    #[serde(rename = "ID")]
    id: String,
    name: String,
    folder: String,
    instructions: String,
    cleared: bool,
    in_bot_chat: bool,
    shows: String,
}

#[derive(Deserialize)]
struct Skill {
    name: String,
    leaf: bool,
    description: String,
    files: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Leaf {
    name: String,
    description: String,
}

fn go() -> Go {
    serde_json::from_str(include_str!("../testdata/prompts.json")).unwrap()
}

fn hash(text: impl AsRef<[u8]>) -> String {
    let sum = Sha256::digest(text);
    sum.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hash_files(files: &Files) -> String {
    let mut all = Vec::new();
    for (path, text) in files.iter() {
        all.extend([path.as_bytes(), b"\0", text, b"\0"].concat());
    }
    hash(all)
}

#[test]
fn every_prompt_renders_as_go_renders_it() {
    let go = go();
    let catalog = prompts::builtin();
    let recipients = catalog.recipients().iter();
    let events = recipients.flat_map(|recipient| {
        let events = recipient.events.iter();
        events.map(|event| (&recipient.id[..], &event.id[..]))
    });
    let told = go.events.iter();
    let told = told.map(|event| (&event.recipient[..], &event.event[..]));
    assert_eq!(events.collect::<Vec<_>>(), told.collect::<Vec<_>>());
    for of in &go.events {
        let fields = catalog.fields(&of.recipient, &of.event).unwrap();
        let mut results = String::new();
        for mask in &of.masks {
            let value = |field: &&prompts::Field| {
                let at = of.variables.iter().position(|name| *name == field.name);
                let on = at.is_some_and(|at| mask & (1 << at) != 0);
                match at {
                    _ if field.kind == "flag" => {
                        if on {
                            "true"
                        } else {
                            "false"
                        }
                    }
                    Some(_) if !on => &go.blank[..],
                    _ => &go.filled[..],
                }
            };
            let values = fields.iter().map(|field| (&field.name[..], value(field)));
            let values: Vec<_> = values.collect();
            let rendered = catalog.render(&of.recipient, &of.event, &values).unwrap();
            results += &golang::json(&rendered).unwrap();
        }
        assert_eq!(hash(results), of.sha256, "{}/{}", of.recipient, of.event);
    }
}

#[test]
fn a_launch_is_instructed_as_go_instructs_it() {
    for Launched {
        launch: of,
        instructions,
        shell_hints,
    } in go().launches
    {
        let told = format!("{of:?}");
        let launch = Launch {
            self_report_pull_requests: of.self_report_pull_requests,
            garden: of.garden,
            garden_v2: of.garden_v2,
            garden_beds: of.garden_beds,
            asks: of.asks,
            vent: of.vent,
            tool_vents: of.tool_vents,
            settings: of.settings.unwrap_or_default(),
            chat: of.chat,
            crew: of.crew,
            bot: LaunchBot {
                id: of.bot.id,
                name: of.bot.name,
                folder: of.bot.folder,
                instructions: of.bot.instructions,
                cleared: of.bot.cleared,
                in_bot_chat: of.bot.in_bot_chat,
                shows: of.bot.shows,
            },
            agent_tools: of.agent_tools,
            intent_map: of.intent_map,
            claude_code_peer_tools: of.claude_code_peer_tools,
        };
        assert_eq!(hash(launch.shell_hints()), shell_hints, "{told}");
        assert_eq!(hash(launch.instructions()), instructions, "{told}");
    }
}

#[test]
fn the_skills_are_those_that_go_bundles() {
    let go = go();
    let (attn, workflow) = go.skills.split_first().unwrap();
    assert_eq!(hash_files(&prompts::attn_skill_files()), attn.files);
    let skills = prompts::workflow_skills();
    assert_eq!(skills.len(), workflow.len());
    for (skill, want) in skills.iter().zip(workflow) {
        assert_eq!((skill.name, skill.leaf), (&want.name[..], want.leaf));
        assert_eq!(prompts::skill_description(skill.name), want.description);
        assert_eq!(hash_files(&skill.files), want.files, "{}", want.name);
    }
    let stack = prompts::attn_stack();
    let stack = stack.iter().map(|leaf| (leaf.name, leaf.description));
    let want = go.attn_stack.iter();
    let want = want.map(|leaf| (&leaf.name[..], &leaf.description[..]));
    assert_eq!(stack.collect::<Vec<_>>(), want.collect::<Vec<_>>());
    assert_eq!(prompts::hint_settings(), go.hint_settings);
    assert_eq!(
        [false, true].map(|tools| hash(prompts::attn_map(tools, &[]))),
        go.attn_map
    );
}

#[test]
fn delegation_roles_are_told_as_go_tells_them() {
    fn roles(question: &str) -> Vec<DelegationRole> {
        serde_json::from_str(question).unwrap()
    }
    let answer = |name: &str, question: &str| {
        let two = || question.split_once('|').unwrap();
        match name {
            "templates" => golang::json(&prompts::delegation_role_templates()).unwrap(),
            "guidance" => hash(prompts::delegation_routing_guidance()),
            "expanded" => {
                let roles = prompts::expand_delegation_roles(&roles(question));
                hash(golang::json(&roles).unwrap())
            }
            "roles_text" => {
                let result: DelegationRolesResult = serde_json::from_str(question).unwrap();
                hash(prompts::delegation_roles_text(&result))
            }
            "execution" => hash(prompts::delegation_execution_guidance(two().0, two().1)),
            "opening" => hash(prompts::delegation_opening_with_guidance(two().0, two().1)),
            _ => panic!("nothing compares {name}"),
        }
    };
    for (name, questions) in go().delegation {
        for (question, want) in questions {
            assert_eq!(answer(&name, &question), want, "{name} of {question:?}");
        }
    }
}

#[test]
fn a_model_is_asked_what_go_asks_it() {
    let line = activity::render(&activity::Input {
        state: "working".into(),
        state_reason: "a reason".into(),
        window: "[user] hi {{state}}".into(),
        previous: "Fixing tests".into(),
    });
    let first = activity::render(&activity::Input {
        state: "idle".into(),
        ..activity::Input::default()
    });
    let asked = [
        ("activity system", line.system),
        ("activity user", line.user),
        ("activity first", first.user),
        ("classifier", classifier::build_prompt("Done. {{message}}")),
        ("garden guidance", hooks::garden_guidance()),
    ];
    let asked = asked.map(|(name, text)| (name.to_string(), hash(text)));
    assert_eq!(BTreeMap::from(asked), go().asked);
}
