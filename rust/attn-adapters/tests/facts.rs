//! What the harnesses state of themselves, against the recorded facts.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;

use attn_adapters::builtinfacts;
use attn_adapters::chatdef::{self, Definition, EffortSource, Terminal};
use attn_harness::Named;
use attn_harness::harness::{
    AdapterFacts, AgentTools, Kind, Provider, Recovery, StateAuthority, TurnStarts,
};
use serde_json::{Value, json};

const TOOLS_URL: &str = "http://127.0.0.1:1/mcp?a=<b>&c";

macro_rules! words {
    ($($value:expr),* $(,)?) => {
        [$($value.to_string()),*].join("|")
    };
}

fn shown_facts(facts: Option<AdapterFacts>) -> Value {
    let Some(f) = facts else {
        return Value::Null;
    };
    let efforts = f.tier_efforts.iter();
    let efforts: Vec<_> = efforts
        .map(|(tier, effort)| format!("{tier}:{effort}"))
        .collect();
    let server = f.server_terminal.as_ref().map(|at| at("work"));
    let (o, s) = (&f.options, &f.signals);
    json!({
        "options": words![o.resume, o.yolo, o.auto_approve, o.auto_approve_unreviewed, o.automation_executable, o.initial_prompt, o.launch_instructions, o.model_pin, o.effort_pin, o.model_efforts, o.context_cap, o.picker, o.advisor],
        "signals": words![s.turn_starts == TurnStarts::Reported, s.state_authority == StateAuthority::ByHarness, s.reports_tools, s.reports_background_tasks, s.reports_steps, s.confirms_first_turn, s.stops_readable, s.stops_classified, s.forgets_recovered_claim, s.launches_working],
        "facts": words![f.recovery == Recovery::ByServer, f.model_discovery, f.activity, f.agent_tools, f.tool_images, f.conversation_is_session],
        "texts": words![f.executable.default, f.executable.env, f.executable.own, f.scroll_to_bottom, f.caller.scope, f.caller.conversation, server.unwrap_or_default(), s.titles.map_or("", Named::as_str), s.fork_start],
        "millis": words![s.heartbeat.as_millis(), s.reviewer_dwell.as_millis()],
        "tier_efforts": format!("map[{}]", efforts.join(" ")),
    })
}

fn shown_provider(provider: Option<&Provider>) -> [String; 3] {
    let provider = provider.cloned().unwrap_or_default();
    [provider.id, provider.name, provider.logo.hash()]
}

fn shown_terminal(at: Option<&Terminal>) -> Value {
    at.map_or(Value::Null, |at| {
        json!([at.of_terminal.to_string(), at.beside, at.args.join(" ")])
    })
}

fn shown_definition(def: &Definition) -> Value {
    let skills = def.harness.skill_dirs.as_ref().unwrap();
    let skills = skills(&|_| String::new(), "/home/me").unwrap().join(" ");
    let [provider, provider_name, provider_logo] = shown_provider(def.harness.provider.as_ref());
    let kind = |name: &str| (name.to_string(), def.command_kind(name));
    let kinds = ["review", "$review", "skill:review", "skill", ""].map(kind);
    let pick = |mode: &str| (mode.to_string(), def.permission_mode(mode));
    let picked = ["", "accept_edits", "auto", "yolo", "never"].map(pick);
    let tools = AgentTools {
        url: TOOLS_URL.into(),
        credential: "secret".into(),
        ..AgentTools::default()
    };
    json!({
        "harness": words![def.harness.id, def.harness.display_name, def.harness.logo.hash(), provider, provider_name, provider_logo, def.harness.owner, skills, def.provider_id()],
        "texts": words![def.protocol.as_str(), def.feature.map_or("", |feature| &feature.key), def.args.join(" "), def.pi_command, def.approved_prefix, def.skill_prefix, def.instructions_meta.join(" "), def.startup_meta.join(" "), def.approved_tools().join(" ")],
        "flags": words![def.reloads_at_compaction, def.http_tools, def.attn_server_in_env, def.map_at_launch, def.marks_background, def.steers_by_prompt, def.stop_drops_steers, def.models, def.sign_in_unconfirmed, def.updates_itself, def.close.is_some()],
        "efforts": match def.efforts {
            EffortSource::None => 0,
            EffortSource::BySwitching => 1,
            EffortSource::InDiscovery => 2,
        },
        "login": shown_terminal(def.login.as_ref()),
        "logout": shown_terminal(def.logout.as_ref()),
        "modes": def.modes,
        "offered": def.permission_modes(),
        "picked": BTreeMap::from(picked),
        "kinds": BTreeMap::from(kinds),
        "download": def.download,
        "env": [def.extra_env(None), def.extra_env(Some(&tools))],
    })
}

fn shown_callers() -> String {
    let mut callers = builtinfacts::caller_envs();
    callers.sort_by(|a, b| a.scope.cmp(&b.scope));
    let shown = callers.iter();
    let shown: Vec<_> = shown
        .map(|caller| format!("{{{} {}}}", caller.scope, caller.conversation))
        .collect();
    format!("[{}]", shown.join(" "))
}

const WINDOWS: [i64; 12] = [
    -1,
    0,
    1,
    15_999,
    100_000,
    106_667,
    200_000,
    258_400,
    272_000,
    1_000_000,
    1_050_000,
    i64::MAX,
];

#[test]
fn the_harnesses_state_what_go_states() {
    let go: Value = serde_json::from_str(include_str!("../testdata/facts.json")).unwrap();
    assert_eq!(json!(builtinfacts::ids()), go["ids"]);
    assert_eq!(json!(shown_callers()), go["callers"]);
    for (asked, want) in go["facts"].as_object().unwrap() {
        let [set, id, kind] = asked.splitn(3, '|').collect::<Vec<_>>()[..] else {
            panic!("{asked} names no kind");
        };
        let variable = set.split_once('=');
        if let Some((name, value)) = variable {
            // SAFETY: this test is alone in its process.
            unsafe { std::env::set_var(name, value) };
        }
        let facts = match Kind::read(kind) {
            Some(kind) => builtinfacts::adapter(id, kind),
            None => builtinfacts::new_session_adapter(id),
        };
        assert_eq!(
            builtinfacts::has(id),
            builtinfacts::new_session_adapter(id).is_some()
        );
        assert_eq!(shown_facts(facts), *want, "the facts of {asked}");
        if let Some((name, _)) = variable {
            // SAFETY: as above.
            unsafe { std::env::remove_var(name) };
        }
    }
    let definitions = chatdef::definitions().iter();
    let definitions: serde_json::Map<_, _> = definitions
        .map(|def| (def.id().clone(), shown_definition(def)))
        .collect();
    for (id, want) in go["definitions"].as_object().unwrap() {
        assert_eq!(definitions[id], *want, "the definition of {id}");
    }
    assert_eq!(definitions.len(), builtinfacts::ids().len());
    for (asked, want) in go["compact"].as_object().unwrap() {
        let (id, model) = asked.split_once('|').unwrap();
        let at =
            WINDOWS.map(|window| format!("{} ", chatdef::compact_threshold(id, model, window)));
        assert_eq!(json!(at.concat()), *want, "where {asked} compacts");
    }
}

#[test]
fn chat_mode_wider_ordering_across_builtin_definitions() {
    let cases = [
        (
            "opencode",
            "build",
            "accept_edits",
            Some("yolo"),
            Some("yolo"),
        ),
        ("opencode", "build", "yolo", Some("yolo"), None),
        ("opencode", "build", "", Some("yolo"), None),
        (
            "opencode",
            "accept-edits",
            "yolo",
            Some("accept_edits"),
            None,
        ),
        (
            "opencode",
            "accept-edits",
            "accept_edits",
            Some("accept_edits"),
            None,
        ),
        ("opencode", "plan", "accept_edits", None, None),
        ("opencode", "", "accept_edits", None, None),
        ("codex", "agent", "accept_edits", Some("auto"), Some("auto")),
        ("codex", "agent", "auto", Some("auto"), None),
        ("codex", "agent", "yolo", Some("auto"), None),
        (
            "codex",
            "workspace-write",
            "auto",
            Some("accept_edits"),
            None,
        ),
        (
            "codex",
            "workspace-write",
            "accept_edits",
            Some("accept_edits"),
            None,
        ),
        (
            "codex",
            "workspace-write",
            "yolo",
            Some("accept_edits"),
            None,
        ),
        (
            "claude",
            "bypassPermissions",
            "accept_edits",
            Some("yolo"),
            Some("yolo"),
        ),
        (
            "claude",
            "bypassPermissions",
            "auto",
            Some("yolo"),
            Some("yolo"),
        ),
        ("claude", "auto", "accept_edits", Some("auto"), Some("auto")),
        ("claude", "acceptEdits", "auto", Some("accept_edits"), None),
        ("agy", "auto", "accept_edits", Some("auto"), Some("auto")),
        ("agy", "auto", "auto", Some("auto"), None),
        (
            "agy",
            "accept-edits",
            "accept_edits",
            Some("accept_edits"),
            None,
        ),
        ("agy", "accept-edits", "yolo", Some("accept_edits"), None),
        ("agy", "default", "accept_edits", None, None),
        ("pi", "build", "accept_edits", None, None),
        ("attnx", "yolo", "accept_edits", None, None),
    ];
    for (id, agent_mode, wanted, expected_chat, expected_wider) in cases {
        let def = chatdef::of(id).unwrap_or_else(|| panic!("missing builtin def {id}"));
        assert_eq!(
            def.chat_mode_for(agent_mode),
            expected_chat,
            "{id}: chat_mode_for({agent_mode:?})"
        );
        assert_eq!(
            def.wider_permission_mode(agent_mode, wanted),
            expected_wider,
            "{id}: wider_permission_mode({agent_mode:?}, {wanted:?})"
        );
    }
}
