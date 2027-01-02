//! Settings → Delegation against a daemon that keeps the roles table as the real one does: each
//! save names the revision it edits, and one made against an older revision is refused.

use std::sync::{Arc, Mutex};

use attn_app::Action;
use attn_protocol::{
    DelegationChoice, DelegationFallback, DelegationPreferences,
    DelegationPreferencesChangedMessage, DelegationPreferencesResultMessage, DelegationRole,
    DelegationSelection, Harness, HarnessModel, HarnessModelsResultMessage, SettingsUpdatedMessage,
    TierDefaults,
};
use attn_testkit::{Request, Target, World, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

use super::harness_catalogs::{
    model, open_route, options, pick_effort, pick_model, picker_open, preview_harness,
};
use super::{accepting, click, open, press, press_action, rest, value};

const REVISION_CONFLICT: &str =
    "delegation preferences changed; reload before saving or choosing a role";
const FALLBACK_FIELD: &str = "settings.delegation.field.fallback-instructions";

type Expand = Box<dyn Fn(&[DelegationRole]) -> Vec<DelegationRole> + Send>;

/// The table the scripted daemon keeps, and how it answers.
struct Table {
    preferences: DelegationPreferences,
    templates: Vec<DelegationRole>,
    expanded: Expand,
    holding_saves: bool,
    held_saves: Vec<Request>,
    holding_loads: bool,
    held_loads: Vec<Request>,
    load_failure: String,
}

#[derive(Clone)]
struct Server(Arc<Mutex<Table>>);

#[derive(Default)]
struct Spec {
    roles: Vec<DelegationRole>,
    enabled: Option<bool>,
    templates: Vec<DelegationRole>,
    expanded: Option<Expand>,
    harnesses: Option<Vec<Harness>>,
}

fn codex() -> Harness {
    Harness {
        id: "codex".into(),
        name: "Codex".into(),
        terminal: Some(attn_protocol::HarnessAdapter {
            installation: attn_protocol::HarnessInstallation::Installed,
            offered: true,
            options: attn_protocol::HarnessOptions {
                initial_prompt: true,
                model_pin: true,
                effort_pin: true,
                discovery: true,
                ..attn_protocol::HarnessOptions::default()
            },
            ..attn_protocol::HarnessAdapter::default()
        }),
        ..Harness::default()
    }
}

fn selection(harness: &str, model: &str, effort: &str) -> DelegationSelection {
    DelegationSelection {
        harness: harness.into(),
        kind: None,
        model: model.into(),
        effort: effort.into(),
    }
}

fn choice(id: &str, name: &str, when: &str, selection: DelegationSelection) -> DelegationChoice {
    DelegationChoice {
        id: id.into(),
        name: name.into(),
        when: when.into(),
        off: None,
        selection,
    }
}

fn custom(name_of_default: &str, instructions: &str) -> DelegationRole {
    DelegationRole {
        id: "build".into(),
        name: "Build".into(),
        icon: "code".into(),
        enabled: true,
        description: "Implement a change".into(),
        instructions: instructions.into(),
        default_choice_id: "default".into(),
        choices: vec![choice(
            "default",
            name_of_default,
            "",
            DelegationSelection::default(),
        )],
        builtin: None,
    }
}

fn template() -> DelegationRole {
    DelegationRole {
        id: "builder".into(),
        builtin: Some(attn_protocol::BuiltinDelegationRole::Builder),
        name: String::new(),
        icon: String::new(),
        description: String::new(),
        instructions: String::new(),
        ..custom("Everyday", "")
    }
}

fn expanded_template() -> DelegationRole {
    DelegationRole {
        name: "Builder".into(),
        icon: "code".into(),
        description: "Implement a change\nSecond line".into(),
        instructions: "Run relevant tests".into(),
        ..template()
    }
}

fn expand(role: &DelegationRole) -> DelegationRole {
    if role.builtin.is_none() {
        return role.clone();
    }
    let shown = expanded_template();
    DelegationRole {
        name: shown.name,
        icon: shown.icon,
        description: shown.description,
        instructions: shown.instructions,
        ..role.clone()
    }
}

/// The editing tests' table: the Builder template, expanded as the daemon would.
fn with_builder(roles: Vec<DelegationRole>) -> Spec {
    Spec {
        roles,
        templates: vec![template()],
        expanded: Some(Box::new(|roles| {
            roles
                .iter()
                .map(expand)
                .chain([expanded_template()])
                .collect()
        })),
        ..Spec::default()
    }
}

impl Server {
    fn table(&self) -> std::sync::MutexGuard<'_, Table> {
        self.0.lock().unwrap()
    }

    fn preferences(&self) -> DelegationPreferences {
        self.table().preferences.clone()
    }

    fn result(table: &Table) -> Value {
        message(DelegationPreferencesResultMessage {
            success: true,
            preferences: Some(table.preferences.clone()),
            templates: Some(table.templates.clone()),
            expanded_roles: Some((table.expanded)(&table.preferences.roles)),
            workflow_skill_paths: Some(Vec::new()),
            ..DelegationPreferencesResultMessage::new()
        })
    }

    fn refusal(error: &str) -> Value {
        message(DelegationPreferencesResultMessage {
            success: false,
            error: Some(error.into()),
            ..DelegationPreferencesResultMessage::new()
        })
    }

    fn answer_save(&self, save: &Request) -> Value {
        let mut table = self.table();
        let preferences: DelegationPreferences =
            serde_json::from_value(save["preferences"].clone()).expect("a saved table");
        if preferences.revision != table.preferences.revision {
            return Server::refusal(REVISION_CONFLICT);
        }
        table.preferences = DelegationPreferences {
            revision: preferences.revision + 1,
            ..preferences
        };
        Server::result(&table)
    }

    fn answer_load(&self) -> Value {
        let table = self.table();
        if table.load_failure.is_empty() {
            Server::result(&table)
        } else {
            Server::refusal(&table.load_failure)
        }
    }

    fn change_elsewhere(&self, change: impl FnOnce(&mut DelegationPreferences)) {
        let mut table = self.table();
        change(&mut table.preferences);
        table.preferences.revision += 1;
    }

    fn announce(&self, world: &mut World) {
        let revision = self.table().preferences.revision;
        world.daemon.emit(DelegationPreferencesChangedMessage {
            revision,
            ..DelegationPreferencesChangedMessage::new()
        });
        world.settle();
    }

    fn hold_saves(&self) {
        self.table().holding_saves = true;
    }

    fn answer_held_save(&self, world: &mut World) {
        let save = {
            let mut table = self.table();
            (!table.held_saves.is_empty()).then(|| table.held_saves.remove(0))
        };
        if let Some(save) = save {
            world.daemon.reply_to(&save, self.answer_save(&save));
        }
        world.settle();
    }

    fn resume_saves(&self, world: &mut World) {
        let held = {
            let mut table = self.table();
            table.holding_saves = false;
            std::mem::take(&mut table.held_saves)
        };
        for save in held {
            world.daemon.reply_to(&save, self.answer_save(&save));
        }
        world.settle();
    }

    fn hold_loads(&self) {
        self.table().holding_loads = true;
    }

    fn resume_loads(&self, world: &mut World) {
        let held = {
            let mut table = self.table();
            table.holding_loads = false;
            std::mem::take(&mut table.held_loads)
        };
        for load in held {
            world.daemon.reply_to(&load, self.answer_load());
        }
        world.settle();
    }

    fn fail_loads(&self, reason: &str) {
        self.table().load_failure = reason.into();
    }
}

fn everyday_catalog() -> HarnessModelsResultMessage {
    HarnessModelsResultMessage {
        success: true,
        models: vec![model(
            "codex",
            "model-a",
            "Everyday model",
            None,
            &["medium", "high"],
        )],
        detail: "Reported by Codex".into(),
        ..HarnessModelsResultMessage::new()
    }
}

/// The app on Settings → Delegation over a daemon keeping `spec`'s table.
fn on_delegation(spec: Spec) -> (World, Server) {
    let (daemon, _) = accepting(&[]);
    let enabled = spec.enabled.unwrap_or(!spec.roles.is_empty());
    let initial_harnesses = spec.harnesses.unwrap_or_else(|| vec![codex()]);
    daemon.set_harnesses(initial_harnesses.clone());
    let server = Server(Arc::new(Mutex::new(Table {
        preferences: DelegationPreferences {
            enabled,
            revision: 0,
            workflow_skill_enabled: false,
            roles: spec.roles,
            fallback: DelegationFallback::default(),
        },
        templates: spec.templates,
        expanded: spec
            .expanded
            .unwrap_or_else(|| Box::new(|roles| roles.to_vec())),
        holding_saves: false,
        held_saves: Vec::new(),
        holding_loads: false,
        held_loads: Vec::new(),
        load_failure: String::new(),
    })));
    let loads = server.clone();
    daemon.on("delegation_preferences_get", move |r| {
        if loads.table().holding_loads {
            loads.table().held_loads.push(r.clone());
            return Vec::new();
        }
        vec![loads.answer_load()]
    });
    let saves = server.clone();
    daemon.on("delegation_preferences_save", move |r| {
        if saves.table().holding_saves {
            saves.table().held_saves.push(r.clone());
            return Vec::new();
        }
        vec![saves.answer_save(r)]
    });
    daemon.on("harness_models", |_| message(everyday_catalog()));
    let mut world = World::start(daemon);
    server.hold_loads();
    open(&mut world);
    click(&mut world, "settings.nav.delegation");
    server.resume_loads(&mut world);
    (world, server)
}

fn saves(world: &World) -> Vec<Request> {
    world.daemon.sent_of("delegation_preferences_save")
}

fn saved(save: &Request) -> DelegationPreferences {
    serde_json::from_value(save["preferences"].clone()).unwrap()
}

fn last_saved(world: &World) -> DelegationPreferences {
    saved(saves(world).last().expect("a save"))
}

fn loads(world: &World) -> usize {
    world.daemon.sent_of("delegation_preferences_get").len()
}

fn models_asked(world: &World) -> Vec<String> {
    let asked = world.daemon.sent_of("harness_models");
    assert!(
        asked.iter().all(|r| r["machine_models"] == true),
        "roles, stored once for every profile, pick from the machine's own models: {asked:?}"
    );
    (asked.iter())
        .map(|r| r["harness"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn press_named(world: &mut World, role: &str, name: &str) {
    world
        .automate("press", json!({"target": {"role": role, "name": name}}))
        .unwrap_or_else(|why| panic!("press the {role} {name}: {why}"));
}

fn button(world: &mut World, name: &str) {
    press_named(world, "button", name);
}

fn has_button(world: &World, name: &str) -> bool {
    world
        .screen()
        .find(Target::role("button").name(name))
        .is_some()
}

fn shown(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn alert(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("settings.delegation.error"))
        .and_then(|n| n.name)
}

fn described(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .description
        .unwrap_or_default()
}

fn status(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .name
        .unwrap_or_default()
}

/// Types `text` into the field `key` in place of what it holds, as one edit; each newline
/// goes in as Return.
fn type_into(world: &mut World, key: &str, text: &str) {
    click(world, key);
    for _ in 0..value(world, key).chars().count() {
        press(world, Key::Backspace);
    }
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            press(world, Key::Enter);
        }
        world.gesture(|app| app.type_text(line));
    }
}

/// Moves the focus out of the field `key`, by pressing its label.
fn leave_field(world: &mut World, key: &str) {
    click(world, &format!("{key}.label"));
    world.settle();
}

/// Focuses the field, replaces its text and leaves it.
fn write(world: &mut World, key: &str, text: &str) {
    type_into(world, key, text);
    leave_field(world, key);
}

fn open_fallback(spec: Spec) -> (World, Server) {
    let (mut world, server) = on_delegation(spec);
    button(&mut world, "Anything else");
    (world, server)
}

fn show_section_again(world: &mut World) {
    click(world, "settings.nav.connectivity");
    click(world, "settings.nav.delegation");
    world.settle();
}

fn sent_instructions(world: &World) -> Vec<(i64, String)> {
    saves(world)
        .iter()
        .map(saved)
        .map(|p| (p.revision, p.fallback.instructions))
        .collect()
}

#[test]
fn a_field_saves_when_the_window_loses_focus_and_keeps_taking_typing_when_it_comes_back() {
    let (mut world, server) = open_fallback(Spec::default());
    type_into(&mut world, FALLBACK_FIELD, "first");
    world.gesture(|app| app.runtime.window_focus(false));
    assert_eq!(server.preferences().fallback.instructions, "first");

    world.gesture(|app| app.runtime.window_focus(true));
    world.gesture(|app| app.type_text(" and more"));
    assert_eq!(value(&world, FALLBACK_FIELD), "first and more");
    leave_field(&mut world, FALLBACK_FIELD);
    assert_eq!(server.preferences().fallback.instructions, "first and more");
    assert_eq!(saves(&world).len(), 2);
    rest(&mut world);
}

#[test]
fn words_still_being_typed_are_saved_when_the_settings_shortcut_closes_the_page() {
    let (mut world, server) = open_fallback(Spec::default());
    type_into(&mut world, FALLBACK_FIELD, "Ask first");
    assert!(saves(&world).is_empty());
    press_action(&mut world, Action::UiOpenSettings);
    world.settle();
    assert!(!shown(&world, FALLBACK_FIELD), "the page is closed");
    assert_eq!(server.preferences().fallback.instructions, "Ask first");
    rest(&mut world);
}

#[test]
fn edits_made_during_a_save_collapse_into_one_follow_up_carrying_the_returned_revision() {
    let (mut world, server) = open_fallback(Spec::default());
    server.hold_saves();
    write(&mut world, FALLBACK_FIELD, "one");
    write(&mut world, FALLBACK_FIELD, "two");
    write(&mut world, FALLBACK_FIELD, "three");
    assert_eq!(value(&world, FALLBACK_FIELD), "three");
    assert_eq!(sent_instructions(&world), [(0, "one".to_owned())]);

    server.resume_saves(&mut world);
    assert_eq!(
        sent_instructions(&world),
        [(0, "one".to_owned()), (1, "three".to_owned())]
    );
    assert_eq!(server.preferences().fallback.instructions, "three");
    assert_eq!(loads(&world), 1);

    write(&mut world, FALLBACK_FIELD, "four");
    assert_eq!(sent_instructions(&world)[2], (2, "four".to_owned()));
    rest(&mut world);
}

#[test]
fn an_install_queued_behind_a_running_save_survives_the_edits_that_collapse_into_it() {
    let (mut world, server) = open_fallback(Spec {
        templates: vec![DelegationRole {
            name: "Builder".into(),
            ..template()
        }],
        ..Spec::default()
    });
    server.hold_saves();
    write(&mut world, FALLBACK_FIELD, "one");
    button(&mut world, "Add Attn roles");
    write(&mut world, FALLBACK_FIELD, "three");
    server.resume_saves(&mut world);
    let sent: Vec<(String, Option<bool>)> = saves(&world)
        .iter()
        .map(|s| {
            (
                saved(s).fallback.instructions,
                s["install_workflow_skill"].as_bool(),
            )
        })
        .collect();
    assert_eq!(
        sent,
        [("one".to_owned(), None), ("three".to_owned(), Some(true))]
    );
    let builtins: Vec<Option<attn_protocol::BuiltinDelegationRole>> = server
        .preferences()
        .roles
        .into_iter()
        .map(|r| r.builtin)
        .collect();
    assert_eq!(
        builtins,
        [Some(attn_protocol::BuiltinDelegationRole::Builder)]
    );
    rest(&mut world);
}

#[test]
fn an_edit_made_while_the_conflict_reload_is_loading_is_discarded() {
    let (mut world, server) = open_fallback(Spec::default());
    server.change_elsewhere(|_| {});
    server.hold_saves();
    server.hold_loads();
    write(&mut world, FALLBACK_FIELD, "one");
    server.answer_held_save(&mut world);
    assert!(alert(&world).unwrap().contains("reload before saving"));

    write(&mut world, FALLBACK_FIELD, "two");
    server.resume_loads(&mut world);
    assert_eq!(saves(&world).len(), 1);
    assert_eq!(server.preferences().fallback.instructions, "");
    assert_eq!(value(&world, FALLBACK_FIELD), "");
    assert!(alert(&world).unwrap().contains("reload before saving"));
    rest(&mut world);
}

#[test]
fn a_conflict_drops_the_local_edit_and_reloads_the_table() {
    let (mut world, server) = open_fallback(Spec::default());
    server.change_elsewhere(|p| p.fallback.instructions = "theirs".into());
    write(&mut world, FALLBACK_FIELD, "mine");
    assert!(alert(&world).unwrap().contains("reload before saving"));
    assert_eq!(value(&world, FALLBACK_FIELD), "theirs");
    assert_eq!(loads(&world), 2);

    write(&mut world, FALLBACK_FIELD, "mine again");
    assert_eq!(
        sent_instructions(&world),
        [(0, "mine".to_owned()), (1, "mine again".to_owned())]
    );
    rest(&mut world);
}

#[test]
fn a_reload_asked_for_during_a_save_waits_for_the_save_to_drain() {
    let (mut world, server) = open_fallback(Spec::default());
    server.hold_saves();
    write(&mut world, FALLBACK_FIELD, "one");
    show_section_again(&mut world);
    button(&mut world, "Anything else");
    write(&mut world, FALLBACK_FIELD, "two");
    assert_eq!(loads(&world), 1);

    server.answer_held_save(&mut world);
    assert_eq!(saves(&world).len(), 2);
    assert_eq!(loads(&world), 1);
    assert_eq!(value(&world, FALLBACK_FIELD), "two");

    write(&mut world, FALLBACK_FIELD, "two!");
    server.resume_saves(&mut world);
    assert_eq!(server.preferences().fallback.instructions, "two!");
    assert_eq!(value(&world, FALLBACK_FIELD), "two!");
    assert_eq!(loads(&world), 2);
    rest(&mut world);
}

#[test]
fn a_failed_save_whose_recovery_load_fails_too_shows_the_last_confirmed_table() {
    let (mut world, server) = open_fallback(Spec::default());
    server.change_elsewhere(|p| p.fallback.instructions = "theirs".into());
    server.fail_loads("daemon unreachable");
    server.hold_saves();
    write(&mut world, FALLBACK_FIELD, "mine");
    assert_eq!(value(&world, FALLBACK_FIELD), "mine");

    server.resume_saves(&mut world);
    assert_eq!(loads(&world), 2);
    assert!(alert(&world).unwrap().contains("daemon unreachable"));
    assert_eq!(value(&world, FALLBACK_FIELD), "");

    server.fail_loads("");
    show_section_again(&mut world);
    button(&mut world, "Anything else");
    assert_eq!(alert(&world), None);
    assert_eq!(value(&world, FALLBACK_FIELD), "theirs");
    rest(&mut world);
}

#[test]
fn copying_a_maintained_role_keeps_its_configured_model_and_state_not_the_template() {
    let configured = DelegationRole {
        enabled: false,
        choices: vec![choice(
            "default",
            "Default",
            "",
            selection("codex", "model-a", "high"),
        )],
        ..template()
    };
    let (mut world, _) = on_delegation(with_builder(vec![configured]));
    button(&mut world, "Builder");
    button(&mut world, "Make an editable copy");
    assert_eq!(saves(&world).len(), 1);
    let copy = last_saved(&world).roles[1].clone();
    assert_eq!(copy.builtin, None);
    assert_eq!(copy.name, "Builder (custom)");
    assert_eq!(copy.instructions, "Run relevant tests");
    assert!(!copy.enabled);
    let s = &copy.choices[0].selection;
    assert_eq!(
        (&*s.harness, &*s.model, &*s.effort),
        ("codex", "model-a", "high")
    );
    rest(&mut world);
}

#[test]
fn a_focused_draft_outlasts_a_reload_from_elsewhere_and_saves_when_the_focus_leaves() {
    let (mut world, server) =
        on_delegation(with_builder(vec![custom("Everyday", "Run relevant tests")]));
    button(&mut world, "Build");
    let field = "settings.delegation.field.instructions.build";
    type_into(&mut world, field, "Typed here");
    server.change_elsewhere(|p| p.roles[0].instructions = "Changed elsewhere".into());
    server.announce(&mut world);
    assert_eq!(loads(&world), 2);
    assert_eq!(value(&world, field), "Typed here");
    leave_field(&mut world, field);
    assert_eq!(saves(&world).len(), 1);
    assert_eq!(saved(&saves(&world)[0]).revision, 1);
    assert_eq!(server.preferences().roles[0].instructions, "Typed here");
    rest(&mut world);
}

#[test]
fn the_empty_table_adopts_the_maintained_roles_with_the_install_and_shows_their_guidance_read_only()
{
    let (mut world, _) = on_delegation(with_builder(Vec::new()));
    assert!(shown(&world, "settings.delegation.empty.heading"));
    assert!(models_asked(&world).is_empty());
    button(&mut world, "Add Attn roles");
    let all = saves(&world);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0]["install_workflow_skill"], true);
    let adopted = saved(&all[0]);
    assert!(adopted.workflow_skill_enabled);
    assert_eq!(
        adopted.roles[0].builtin,
        Some(attn_protocol::BuiltinDelegationRole::Builder)
    );
    assert_eq!(adopted.roles[0].instructions, "");

    let row = described(&world, "settings.delegation.role.builder");
    assert!(row.contains("Implement a change"), "{row}");
    assert!(row.contains("Needs a model"), "{row}");
    button(&mut world, "Builder");
    assert!(shown(&world, "settings.delegation.head"));
    assert_eq!(
        status(&world, "settings.delegation.role.builder.instructions"),
        "Run relevant tests"
    );
    assert!(!shown(
        &world,
        "settings.delegation.field.instructions.builder"
    ));
    assert!(has_button(&world, "Make an editable copy"));
    rest(&mut world);
}

#[test]
fn the_row_saves_a_picked_model_an_alternative_with_its_condition_and_the_switch() {
    let (mut world, server) =
        on_delegation(with_builder(vec![custom("Everyday", "Run relevant tests")]));
    open_route(&mut world, "Model for Build");
    assert!(
        world
            .screen()
            .descendants(Target::key("settings.route-picker"))
            .iter()
            .any(|n| n.name.as_deref() == Some("No agent, so this stays off"))
    );
    preview_harness(&mut world, "Codex");
    assert!(saves(&world).is_empty());
    assert_eq!(models_asked(&world), ["codex"]);
    pick_model(&mut world, "Everyday model");
    assert_eq!(saves(&world).len(), 1);
    open_route(&mut world, "Model for Build");
    pick_effort(&mut world, "medium");
    assert_eq!(saves(&world).len(), 2);
    let s = last_saved(&world).roles[0].choices[0].selection.clone();
    assert_eq!(
        (&*s.harness, &*s.model, &*s.effort),
        ("codex", "model-a", "medium")
    );
    assert!(!described(&world, "settings.delegation.role.build").contains("Needs a model"));
    assert!(!picker_open(&world));

    button(&mut world, "Build");
    button(&mut world, "+ Alternative model");
    assert_eq!(saves(&world).len(), 3);
    let alt = last_saved(&world).roles[0].choices[1].id.clone();
    write(
        &mut world,
        &format!("settings.delegation.field.alternative-name.build/{alt}"),
        "Hard verification",
    );
    assert_eq!(saves(&world).len(), 4);
    write(
        &mut world,
        &format!("settings.delegation.field.when.build/{alt}"),
        "Verification is difficult\n\nOr requirements are ambiguous.",
    );
    assert_eq!(saves(&world).len(), 5);
    let alternative = server.preferences().roles[0].choices[1].clone();
    assert_eq!(alternative.name, "Hard verification");
    assert!(alternative.when.contains("ambiguous"));
    let s = alternative.selection;
    assert_eq!(
        (&*s.harness, &*s.model, &*s.effort),
        ("codex", "model-a", "medium")
    );
    assert_eq!(
        described(
            &world,
            &format!("settings.delegation.alternative.build/{alt}")
        ),
        "Verification is difficult"
    );

    button(&mut world, "Build");
    assert!(has_button(&world, "+1 alternative"));
    assert!(status(&world, "settings.delegation.live").starts_with("Agents see 1 of 1 role."));

    press_named(&mut world, "switch", "Delegation preferences");
    assert!(!server.preferences().enabled);
    assert!(
        !world
            .screen()
            .get(Target::role("switch").name("Delegation preferences"))
            .is("checked")
    );
    assert_eq!(server.preferences().roles[0].choices.len(), 2);
    assert_eq!(
        models_asked(&world),
        ["codex", "codex"],
        "each opening of the picker asks Codex again, and nothing else does"
    );
    rest(&mut world);
}

#[test]
fn a_deleted_role_comes_back_with_undo_and_a_conflict_reloads_the_table() {
    let (mut world, server) =
        on_delegation(with_builder(vec![custom("Everyday", "Run relevant tests")]));
    button(&mut world, "Build");
    button(&mut world, "Delete");
    assert!(server.preferences().roles.is_empty());
    assert!(shown(&world, "settings.delegation.empty.heading"));
    button(&mut world, "Undo");
    assert_eq!(server.preferences().roles.len(), 1);
    assert!(has_button(&world, "Build"));

    server.change_elsewhere(|_| {});
    button(&mut world, "Build");
    button(&mut world, "Turn off");
    assert!(alert(&world).unwrap().contains("reload before saving"));
    assert!(server.preferences().roles[0].enabled);
    assert_eq!(loads(&world), 2);
    assert!(!described(&world, "settings.delegation.role.build").contains("Off"));
    rest(&mut world);
}

#[test]
fn a_maintained_role_shows_by_its_built_in_kind_and_a_missing_one_is_offered_by_name() {
    let configured = DelegationRole {
        id: "orchestrator".into(),
        builtin: Some(attn_protocol::BuiltinDelegationRole::Pathfinder),
        ..template()
    };
    let pathfinder = DelegationRole {
        name: "Pathfinder".into(),
        icon: "search".into(),
        description: "Investigate the path".into(),
        instructions: "Find the path".into(),
        ..configured.clone()
    };
    let orchestrator = DelegationRole {
        id: "orchestrator".into(),
        builtin: Some(attn_protocol::BuiltinDelegationRole::Orchestrator),
        name: "Orchestrator".into(),
        icon: "spark".into(),
        description: "Coordinate work".into(),
        instructions: "Coordinate".into(),
        ..template()
    };
    let views = vec![pathfinder, orchestrator.clone()];
    let (mut world, _) = on_delegation(Spec {
        roles: vec![configured],
        templates: vec![orchestrator],
        expanded: Some(Box::new(move |_| views.clone())),
        harnesses: Some(Vec::new()),
        ..Spec::default()
    });
    assert!(has_button(&world, "Pathfinder"));
    assert!(!has_button(&world, "Orchestrator"));
    button(&mut world, "+ Orchestrator");
    let builtins: Vec<Option<attn_protocol::BuiltinDelegationRole>> = saved(&saves(&world)[0])
        .roles
        .into_iter()
        .map(|r| r.builtin)
        .collect();
    assert_eq!(
        builtins,
        [
            Some(attn_protocol::BuiltinDelegationRole::Pathfinder),
            Some(attn_protocol::BuiltinDelegationRole::Orchestrator)
        ]
    );
    rest(&mut world);
}

#[test]
fn undo_outlasts_the_reload_announcing_its_own_save_and_a_reload_from_elsewhere_withdraws_it() {
    let (mut world, server) =
        on_delegation(with_builder(vec![custom("Everyday", "Run relevant tests")]));
    button(&mut world, "Build");
    button(&mut world, "Delete");
    assert!(server.preferences().roles.is_empty());
    assert!(has_button(&world, "Undo"));

    server.announce(&mut world);
    assert_eq!(loads(&world), 2);
    assert!(has_button(&world, "Undo"));

    server.change_elsewhere(|_| {});
    server.announce(&mut world);
    assert_eq!(loads(&world), 3);
    assert!(!has_button(&world, "Undo"));
    assert!(server.preferences().roles.is_empty());
    rest(&mut world);
}

#[test]
fn the_delegation_switch_saving_withdraws_undo() {
    let (mut world, server) =
        on_delegation(with_builder(vec![custom("Everyday", "Run relevant tests")]));
    button(&mut world, "Build");
    button(&mut world, "Delete");
    assert!(has_button(&world, "Undo"));

    press_named(&mut world, "switch", "Delegation preferences");
    assert!(!server.preferences().enabled);
    assert!(!has_button(&world, "Undo"));
    rest(&mut world);
}

#[test]
fn making_an_alternative_the_default_keeps_the_former_default_as_an_alternative() {
    let role = DelegationRole {
        choices: vec![
            choice("default", "Everyday", "", selection("codex", "model-a", "")),
            choice(
                "careful",
                "Hard verification",
                "Verification is difficult.",
                selection("codex", "model-b", "high"),
            ),
        ],
        ..custom("Everyday", "Run relevant tests")
    };
    let (mut world, server) = on_delegation(with_builder(vec![role]));
    button(&mut world, "Build");
    button(&mut world, "Hard verification");
    button(&mut world, "Make default");
    assert_eq!(saves(&world).len(), 1);
    let saved_role = server.preferences().roles[0].clone();
    assert_eq!(saved_role.default_choice_id, "careful");
    let ids: Vec<String> = saved_role.choices.into_iter().map(|c| c.id).collect();
    assert_eq!(ids, ["default", "careful"]);
    assert!(has_button(&world, "Everyday"));
    assert!(!has_button(&world, "Hard verification"));
    assert_eq!(
        described(&world, "settings.delegation.alternative.build/default"),
        "No condition yet. The agent cannot pick this."
    );
    assert_eq!(
        status(&world, "settings.delegation.undo"),
        "Made Hard verification the default for Build."
    );
    button(&mut world, "Undo");
    assert_eq!(saves(&world).len(), 2);
    assert_eq!(server.preferences().roles[0].default_choice_id, "default");
    assert!(models_asked(&world).is_empty());
    rest(&mut world);
}

#[test]
fn an_alternative_turned_off_keeps_its_content_and_turns_on_again() {
    let role = DelegationRole {
        choices: vec![
            choice("default", "Everyday", "", selection("codex", "model-a", "")),
            choice(
                "copywriter",
                "Copywriter",
                "Only words change.",
                selection("codex", "model-b", "high"),
            ),
        ],
        ..custom("Everyday", "Run relevant tests")
    };
    let (mut world, server) = on_delegation(with_builder(vec![role]));
    let before = server.preferences().roles;
    let row = "settings.delegation.alternative.build/copywriter";
    let turn = format!("{row}.turn");
    button(&mut world, "Build");
    button(&mut world, "Copywriter");

    click(&mut world, &turn);
    let mut off = before.clone();
    off[0].choices[1].off = Some(true);
    assert_eq!(json!(last_saved(&world).roles), json!(off));
    assert_eq!(described(&world, row), "Off · Only words change.");
    assert_eq!(status(&world, &turn), "Turn on");
    assert!(!has_button(&world, "Make default"));
    assert!(status(&world, "settings.delegation.live").contains("1 alternative off."));

    button(&mut world, "Build");
    button(&mut world, "+1 alternative, 1 off");
    button(&mut world, "Copywriter");
    click(&mut world, &turn);
    assert_eq!(json!(last_saved(&world).roles), json!(before));
    assert_eq!(described(&world, row), "Only words change.");
    assert!(has_button(&world, "Make default"));
    rest(&mut world);
}

fn picker_harnesses() -> Vec<Harness> {
    let mut house = codex();
    house.id = "house".into();
    house.name = "House".into();
    let options = &mut house.terminal.as_mut().unwrap().options;
    options.model_pin = false;
    options.effort_pin = false;
    options.discovery = false;

    let mut plug = codex();
    plug.id = "plug".into();
    plug.name = "Plug".into();
    plug.terminal.as_mut().unwrap().options.discovery = false;

    let mut opencode = house.clone();
    opencode.id = "opencode".into();
    opencode.name = "OpenCode".into();
    opencode.chat = opencode.terminal.take();

    vec![
        Harness {
            id: "claude".into(),
            name: "Claude".into(),
            ..codex()
        },
        house,
        plug,
        opencode,
    ]
}

fn claude_model(
    id: &str,
    name: &str,
    tier: Option<&str>,
    efforts: &[&str],
) -> attn_protocol::HarnessModel {
    model("claude", id, name, tier, efforts)
}

fn claude_catalog() -> HarnessModelsResultMessage {
    let both = &["medium", "high"];
    HarnessModelsResultMessage {
        success: true,
        tier_defaults: TierDefaults {
            deep: Some("claude-opus-5-5".into()),
            standard: Some("claude-sonnet-5-5".into()),
            light: Some("claude-haiku-5-5".into()),
        },
        models: vec![
            claude_model("claude-opus-5-5", "Opus", Some("deep"), both),
            claude_model("deep-two", "Second deep", Some("deep"), both),
            claude_model("claude-haiku-5-5", "Haiku", Some("light"), &[]),
            claude_model("claude-sonnet-5-5", "Sonnet", Some("standard"), &[]),
            claude_model("new-id", "New release", None, both),
        ],
        detail: "Reported by Claude".into(),
        ..HarnessModelsResultMessage::new()
    }
}

fn build_on(selection: DelegationSelection) -> DelegationRole {
    DelegationRole {
        choices: vec![choice("default", "Everyday", "", selection)],
        ..custom("Everyday", "Run relevant tests")
    }
}

/// The Build role on `selection`, its picker open over the harnesses and the Claude catalog;
/// `held` leaves each discovery unanswered.
fn picker(selection: DelegationSelection, held: bool) -> (World, Server, Arc<Mutex<Vec<Request>>>) {
    let (mut world, server) = on_delegation(Spec {
        roles: vec![build_on(selection)],
        harnesses: Some(picker_harnesses()),
        ..Spec::default()
    });
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let asked = requests.clone();
    world.daemon.on("harness_models", move |r| {
        if held {
            asked.lock().unwrap().push(r.clone());
            return Vec::new();
        }
        vec![message(claude_catalog())]
    });
    open_route(&mut world, "Model for Build");
    (world, server, requests)
}

#[test]
fn a_role_without_a_model_checks_what_attn_launches_the_harness_on_and_picking_it_saves_that_model()
{
    let (mut world, _server) = on_delegation(Spec {
        roles: vec![build_on(selection("claude", "", ""))],
        harnesses: Some(picker_harnesses()),
        ..Spec::default()
    });
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(
            [
                (
                    "default_terminal_model_claude".to_owned(),
                    "claude-sonnet-5-5".to_owned(),
                ),
                (
                    "default_terminal_effort_claude".to_owned(),
                    "high".to_owned(),
                ),
            ]
            .into(),
        ),
        ..SettingsUpdatedMessage::new()
    });
    world.daemon.on("harness_models", |_| {
        let efforts = &["medium", "high"];
        message(HarnessModelsResultMessage {
            success: true,
            models: vec![
                HarnessModel {
                    default: Some(true),
                    ..claude_model("claude-opus-5-5", "Opus", Some("deep"), efforts)
                },
                claude_model("claude-sonnet-5-5", "Sonnet", Some("standard"), efforts),
            ]
            .into_iter()
            .map(|m| HarnessModel {
                default_effort: Some("medium".into()),
                ..m
            })
            .collect(),
            ..HarnessModelsResultMessage::new()
        })
    });
    world.settle();
    let chosen = |world: &World, list: &str| -> Vec<String> {
        (options(world, list).into_iter())
            .filter(|(_, selected, _)| *selected)
            .map(|(name, ..)| name)
            .collect()
    };
    open_route(&mut world, "Model for Build");
    assert_eq!(
        (chosen(&world, "models"), chosen(&world, "efforts")),
        (vec!["Sonnet".to_owned()], vec!["high".to_owned()]),
        "a role that names nothing runs the default model and effort from Agents"
    );
    pick_model(&mut world, "Opus");
    assert_eq!(
        build_route(&world),
        route_of("claude", "claude-opus-5-5", ""),
        "the model Claude marks as its own saves by its id"
    );
    open_route(&mut world, "Model for Build");
    pick_effort(&mut world, "medium");
    assert_eq!(
        build_route(&world),
        route_of("claude", "claude-opus-5-5", "medium")
    );
    open_route(&mut world, "Model for Build");
    pick_effort(&mut world, "high");
    assert_eq!(
        build_route(&world),
        route_of("claude", "claude-opus-5-5", "")
    );
    open_route(&mut world, "Model for Build");
    pick_model(&mut world, "Sonnet");
    assert_eq!(
        build_route(&world),
        route_of("claude", "claude-sonnet-5-5", ""),
        "the role keeps Sonnet when the default in Agents changes"
    );
    rest(&mut world);
}

fn build_route(world: &World) -> (String, String, String) {
    let s = last_saved(world).roles[0].choices[0].selection.clone();
    (s.harness, s.model, s.effort)
}

fn route_of(harness: &str, model: &str, effort: &str) -> (String, String, String) {
    (harness.into(), model.into(), effort.into())
}

fn close_picker(world: &mut World) {
    press(world, Key::Escape);
}

/// The effort the picker marks as the route's.
fn effort_field(world: &World) -> Option<String> {
    options(world, "efforts")
        .into_iter()
        .find(|(_, chosen, _)| *chosen)
        .map(|(name, _, _)| name)
}

const BUILD_CHIP: &str = "settings.route.delegation.build/default";

#[test]
fn a_stored_missing_model_and_effort_stay_shown_without_a_save_on_open() {
    let (mut world, _, _) = picker(selection("claude", "retired", "future-effort"), false);
    assert!(
        options(&world, "models")
            .iter()
            .any(|(name, selected, _)| name.contains("retired") && *selected)
    );
    assert_eq!(effort_field(&world).as_deref(), Some("future-effort"));
    assert!(saves(&world).is_empty());
    rest(&mut world);
}

#[test]
fn a_known_unsupported_manual_model_is_refused_while_an_unknown_one_is_accepted() {
    for by_enter in [false, true] {
        let mut house = codex();
        house.id = "house".into();
        house.name = "House".into();
        let (mut world, _) = on_delegation(Spec {
            roles: vec![build_on(selection("house", "", ""))],
            harnesses: Some(vec![house]),
            ..Spec::default()
        });
        world.daemon.on("harness_models", |_| {
            let blocked = |provider: &str, name: &str, access: &str| attn_protocol::HarnessModel {
                provider: provider.into(),
                access: attn_protocol::ModelCapabilitySupport::from_wire(access),
                ..model(
                    "house",
                    &format!("{provider}/blocked"),
                    name,
                    Some("deep"),
                    &["medium", "high"],
                )
            };
            message(HarnessModelsResultMessage {
                success: true,
                models: vec![
                    blocked("vendor", "Blocked model", "unsupported"),
                    blocked("other", "Other provider model", "supported"),
                ],
                ..HarnessModelsResultMessage::new()
            })
        });
        open_route(&mut world, "Model for Build");
        let submit = |world: &mut World, query: &str| {
            if by_enter {
                press(world, Key::Enter);
            } else {
                click(world, &typed_row(world, query).0);
            }
        };
        let retype = |world: &mut World, text: &str| {
            let key = "settings.route-picker.filter";
            for _ in 0..value(world, key).chars().count() {
                press(world, Key::Backspace);
            }
            world.gesture(|app| app.type_text(text));
        };
        retype(&mut world, "vendor/blocked");
        assert!(
            !typed_row(&world, "vendor/blocked").1,
            "by enter {by_enter}: the refused id is offered disabled"
        );
        submit(&mut world, "vendor/blocked");
        assert!(saves(&world).is_empty(), "by enter {by_enter}");
        retype(&mut world, "unknown/blocked");
        submit(&mut world, "unknown/blocked");
        assert_eq!(
            build_route(&world),
            route_of("house", "unknown/blocked", ""),
            "by enter {by_enter}"
        );
        rest(&mut world);
    }
}

/// The search's row that uses `id` as the model: its key, and whether it takes a press.
fn typed_row(world: &World, id: &str) -> (String, bool) {
    let name = format!("Use “{id}”");
    let node = world
        .screen()
        .descendants(Target::key("settings.route-picker.found"))
        .into_iter()
        .find(|n| n.role == "list-box-option" && n.name.as_deref() == Some(name.as_str()))
        .unwrap_or_else(|| panic!("no row {name}: {}", world.screen()));
    let enabled = !node.is("disabled");
    (node.key.unwrap_or_default(), enabled)
}

#[test]
fn a_choice_saved_as_a_chat_lists_the_models_of_its_harness_s_chat_adapter() {
    let mut harnesses = picker_harnesses();
    let claude = &mut harnesses[0];
    claude.chat = claude.terminal.clone();
    let (mut world, _server) = on_delegation(Spec {
        roles: vec![build_on(DelegationSelection {
            kind: Some(attn_protocol::SessionKind::Chat),
            ..selection("claude", "chat-model", "")
        })],
        harnesses: Some(harnesses),
        ..Spec::default()
    });
    world.daemon.on("harness_models", |r| {
        let (id, name) = if r["kind"] == "chat" {
            ("chat-model", "Chat model")
        } else {
            ("terminal-model", "Terminal model")
        };
        vec![message(HarnessModelsResultMessage {
            success: true,
            models: vec![claude_model(id, name, None, &["medium"])],
            ..HarnessModelsResultMessage::new()
        })]
    });
    open_route(&mut world, "Model for Build");
    let models: Vec<String> = (options(&world, "models").into_iter())
        .map(|(name, ..)| name)
        .collect();
    assert!(
        models.iter().any(|m| m.starts_with("Chat model"))
            && !models.iter().any(|m| m.starts_with("Terminal model")),
        "a chat choice picks from what its harness runs in a chat: {models:?}"
    );
    rest(&mut world);
}

/// The Build role on Claude's Opus in a terminal, its picker open where Claude also runs in chats.
fn picker_with_claude_chats() -> World {
    let mut harnesses = picker_harnesses();
    let claude = &mut harnesses[0];
    claude.chat = claude.terminal.clone();
    let (mut world, _server) = on_delegation(Spec {
        roles: vec![build_on(selection("claude", "claude-opus-5-5", "high"))],
        harnesses: Some(harnesses),
        ..Spec::default()
    });
    world
        .daemon
        .on("harness_models", |_| vec![message(claude_catalog())]);
    open_route(&mut world, "Model for Build");
    world
}

fn browses(world: &World) -> &'static str {
    let chat = world
        .screen()
        .get(Target::key("settings.route-picker.kind.chat"))
        .is("checked");
    if chat { "chat" } else { "terminal" }
}

fn build_selection(world: &World) -> DelegationSelection {
    last_saved(world).roles[0].choices[0].selection.clone()
}

#[test]
fn a_role_moves_from_a_terminal_to_a_chat_on_the_same_harness_and_model() {
    let mut world = picker_with_claude_chats();
    assert_eq!(browses(&world), "terminal");
    press(&mut world, Key::Tab);
    assert_eq!(browses(&world), "chat");
    assert!(saves(&world).is_empty(), "browsing a kind saves nothing");
    assert!(
        (options(&world, "models").iter()).all(|(_, chosen, _)| !chosen),
        "nothing is marked saved in a kind the role does not run in"
    );
    press(&mut world, Key::Enter);
    assert!(!picker_open(&world));
    let saved = build_selection(&world);
    assert_eq!(
        (saved.harness.as_str(), saved.kind.as_ref()),
        ("claude", Some(&attn_protocol::SessionKind::Chat))
    );
    assert_eq!(
        (saved.model.as_str(), saved.effort.as_str()),
        ("claude-opus-5-5", "high")
    );
    let shown = world
        .screen()
        .get(Target::key(BUILD_CHIP))
        .value
        .unwrap_or_default();
    assert!(shown.ends_with("Chat"), "{shown}");
    rest(&mut world);
}

#[test]
fn a_search_keeps_a_result_marked_as_the_person_moves_between_kinds_and_harnesses() {
    let mut world = picker_with_claude_chats();
    let marked = |world: &World| world.screen().active_option().and_then(|n| n.name);
    let next_harness = |world: &mut World| {
        world.gesture(|app| {
            app.key(KeyEvent {
                key: Key::Down,
                mods: Mods {
                    cmd: true,
                    ..Mods::default()
                },
            })
        });
    };
    world.gesture(|app| app.type_text("haiku"));
    press(&mut world, Key::Tab);
    assert_eq!(browses(&world), "chat");
    assert_eq!(marked(&world).as_deref(), Some("Haiku"));

    press(&mut world, Key::Tab);
    press(&mut world, Key::Escape);
    next_harness(&mut world);
    world.gesture(|app| app.type_text("unlisted"));
    assert_eq!(marked(&world), None, "House takes no model ID");
    next_harness(&mut world);
    assert_eq!(marked(&world).as_deref(), Some("Use “unlisted”"));
    rest(&mut world);
}

#[test]
fn picking_a_chat_only_harness_while_terminals_are_browsed_saves_a_chat() {
    let mut world = picker_with_claude_chats();
    assert!(shown(&world, "settings.route-picker.source.opencode.only"));
    preview_harness(&mut world, "OpenCode");
    let saved = build_selection(&world);
    assert_eq!(
        (saved.harness.as_str(), saved.kind.as_ref()),
        ("opencode", Some(&attn_protocol::SessionKind::Chat))
    );
    rest(&mut world);
}

#[test]
fn browsing_chats_from_a_terminal_only_harness_moves_to_one_that_runs_in_them() {
    let mut world = picker_with_claude_chats();
    for key in [Key::Left, Key::Down, Key::Down, Key::Tab] {
        press(&mut world, key);
    }
    assert_eq!(browses(&world), "chat");
    let highlighted = world.screen().active_option().and_then(|n| n.name);
    assert!(
        highlighted
            .as_deref()
            .is_some_and(|n| n.starts_with("Claude")),
        "{highlighted:?}"
    );
    rest(&mut world);
}

#[test]
fn the_picker_offers_no_kind_while_no_harness_runs_in_a_chat() {
    let (mut world, _server) = on_delegation(Spec {
        roles: vec![build_on(selection("codex", "", ""))],
        ..Spec::default()
    });
    open_route(&mut world, "Model for Build");
    assert!(picker_open(&world));
    assert!(
        world
            .screen()
            .find(Target::key("settings.route-picker.kind.chat"))
            .is_none()
    );
    rest(&mut world);
}

#[test]
fn a_harness_that_lists_no_models_is_picked_alone() {
    let (mut world, _, _) = picker(DelegationSelection::default(), false);
    preview_harness(&mut world, "House");
    assert_eq!(build_route(&world), route_of("house", "", ""));
    assert!(!picker_open(&world), "picking it closes the picker");
    assert!(
        !models_asked(&world).iter().any(|h| h == "house"),
        "a harness without discovery is asked for no models"
    );
    rest(&mut world);
}

#[test]
fn a_discovery_in_flight_is_shared_over_a_close_and_reopen() {
    let (mut world, _, requests) = picker(selection("claude", "", ""), true);
    assert_eq!(
        status(&world, "settings.route-picker.loading"),
        "Discovering models…"
    );
    close_picker(&mut world);
    open_route(&mut world, "Model for Build");
    let held = requests.lock().unwrap().clone();
    assert_eq!(held.len(), 1);
    world.daemon.reply_to(&held[0], claude_catalog());
    world.settle();
    assert!(
        options(&world, "models")
            .iter()
            .any(|(name, _, _)| name.starts_with("Opus"))
    );
    rest(&mut world);
}

#[test]
fn the_picker_moves_between_sources_and_columns_and_return_takes_a_typed_id_or_clears_on_none() {
    let (mut world, _, _) = picker(selection("claude", "claude-opus-5-5", ""), false);
    let active = |world: &World| {
        world
            .screen()
            .active_option()
            .and_then(|n| n.name)
            .unwrap_or_default()
    };
    let names = |world: &World, column: &str| -> Vec<String> {
        options(world, column)
            .into_iter()
            .map(|(name, ..)| name)
            .collect()
    };
    assert_eq!(
        active(&world),
        "Opus",
        "the picker opens on the stored model"
    );
    assert!(
        world.runtime_is_at_rest(),
        "the open picker draws nothing while it sits"
    );
    super::super::chat_tile::press_chord(&mut world, "mod+up");
    assert_eq!(active(&world), "None");
    press(&mut world, Key::Down);
    assert_eq!(
        active(&world),
        "Claude",
        "None lists no models, so the arrows stay in the sources"
    );
    press(&mut world, Key::Right);
    assert_eq!(active(&world), "Opus");
    press(&mut world, Key::Left);
    assert_eq!(active(&world), "Claude");
    press(&mut world, Key::Up);
    assert_eq!(active(&world), names(&world, "sources")[0]);
    assert!(shown(&world, "settings.route-picker.none"));
    press(&mut world, Key::Down);
    press(&mut world, Key::Down);
    assert_eq!(active(&world), "House");
    assert!(
        names(&world, "models").is_empty(),
        "a harness that lists no models offers no row for its default"
    );
    press(&mut world, Key::Right);
    assert_eq!(
        active(&world),
        "House",
        "with no models, Right stays in the sources"
    );
    super::super::chat_tile::press_chord(&mut world, "mod+down");
    assert_eq!(active(&world), "Plug", "Command-Down moves to Plug");
    world.gesture(|app| app.type_text("my-model"));
    world.settle();
    assert_eq!(names(&world, "found"), ["Use “my-model”"]);
    assert!(saves(&world).is_empty(), "browsing writes nothing");
    press(&mut world, Key::Enter);
    assert_eq!(build_route(&world), route_of("plug", "my-model", ""));
    assert!(!picker_open(&world));
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(BUILD_CHIP),
        "closing gives the keyboard back to the chip"
    );

    open_route(&mut world, "Model for Build");
    for _ in 0..3 {
        super::super::chat_tile::press_chord(&mut world, "mod+up");
    }
    assert_eq!(active(&world), "None");
    press(&mut world, Key::Enter);
    assert_eq!(
        build_route(&world),
        route_of("", "", ""),
        "Return on None, reached with Command-Up, clears the pin"
    );
    rest(&mut world);
}
