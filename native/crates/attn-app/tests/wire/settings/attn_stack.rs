use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use attn_protocol::go_values::ATTN_STACK;
use attn_protocol::{DelegationPreferences, DelegationPreferencesResultMessage, DelegationRole};
use attn_testkit::{Daemon, Request, Target, World, message};
use serde_json::Value;

use super::{Settings, click, keeping, open, rest, write, writes};

const SWITCH: &str = "settings.feature.attn_stack_enabled";
const INSTALL_REFUSED: &str =
    "install attn-workflow at /home/you/.agents/skills/attn-workflow: permission denied";
const STACK_REFUSED: &str = "install the Attn Stack: remove a-discuss at /home/you/.agents/skills/a-discuss: permission denied";
const LEFT_BEHIND: &str = "The Attn Stack is off, but attn could not remove its skills from /home/you/work/skills (permission denied). Once attn can reach the folder, turn the Attn Stack off again to remove them: attn settings set attn_stack_enabled false.";

fn result(preferences: &DelegationPreferences) -> Value {
    message(DelegationPreferencesResultMessage {
        success: true,
        preferences: Some(preferences.clone()),
        templates: Some(Vec::new()),
        expanded_roles: Some(preferences.roles.clone()),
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

/// A daemon keeping the delegation table `table`, whose first `refused_installs` saves fail
/// as an install that could not write, and whose `attn_stack_enabled` writes `stack` answers.
fn serving(
    settings: &[(&str, &str)],
    table: DelegationPreferences,
    refused_installs: usize,
    stack: impl Fn(&str) -> Option<String> + Send + 'static,
) -> Daemon {
    let (daemon, _) = keeping(settings, move |key, value| {
        (key == "attn_stack_enabled")
            .then(|| stack(value))
            .flatten()
    });
    let kept = Arc::new(Mutex::new(table));
    let read = kept.clone();
    daemon.on("delegation_preferences_get", move |_| {
        vec![result(&read.lock().unwrap())]
    });
    let refusals = AtomicUsize::new(refused_installs);
    daemon.on("delegation_preferences_save", move |r: &Request| {
        if refusals.load(Ordering::SeqCst) > 0 {
            refusals.fetch_sub(1, Ordering::SeqCst);
            return vec![refusal(INSTALL_REFUSED)];
        }
        let saved: DelegationPreferences =
            serde_json::from_value(r["preferences"].clone()).unwrap();
        let mut table = kept.lock().unwrap();
        *table = DelegationPreferences {
            revision: saved.revision + 1,
            ..saved
        };
        vec![result(&table)]
    });
    daemon
}

fn on_skills(daemon: Daemon) -> World {
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.skills");
    world
}

fn my_role() -> DelegationRole {
    DelegationRole {
        id: "mine".into(),
        name: "Mine".into(),
        enabled: true,
        ..DelegationRole::default()
    }
}

fn shown(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn name(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .name
        .unwrap_or_default()
}

fn press(world: &mut World, name: &str) {
    world
        .automate(
            "press",
            serde_json::json!({"target": {"role": "button", "name": name}}),
        )
        .unwrap_or_else(|why| panic!("press {name}: {why}"));
}

fn installs(world: &World) -> Vec<Request> {
    world.daemon.sent_of("delegation_preferences_save")
}

#[test]
fn the_attn_stack_waits_for_attn_workflow_which_installs_on_its_own_and_offers_retry_when_it_fails()
{
    let table = DelegationPreferences {
        enabled: false,
        workflow_skill_enabled: false,
        roles: vec![my_role()],
        ..DelegationPreferences::default()
    };
    let mut world = on_skills(serving(&[], table, 1, |_| None));

    assert!(world.screen().get(Target::key(SWITCH)).is("disabled"));
    assert!(shown(&world, "settings.skills.attn-stack.needs"));
    click(&mut world, SWITCH);
    assert!(
        writes(&world).is_empty(),
        "a locked switch wrote {:?}",
        writes(&world)
    );
    for leaf in ATTN_STACK {
        assert!(
            shown(&world, &format!("settings.skills.skill.{}", leaf.name)),
            "{} is not listed",
            leaf.name
        );
    }

    press(&mut world, "Install attn-workflow");
    assert!(name(&world, "settings.refusal.attn-workflow").contains(INSTALL_REFUSED));
    assert!(!shown(&world, "settings.skills.workflow.install"));
    assert!(world.screen().get(Target::key(SWITCH)).is("disabled"));

    click(&mut world, "settings.retry.attn-workflow");
    let sent = installs(&world);
    assert_eq!(sent.len(), 2);
    for install in &sent {
        assert_eq!(install["install_workflow_skill"], true);
        let saved: DelegationPreferences =
            serde_json::from_value(install["preferences"].clone()).unwrap();
        assert!(
            saved.workflow_skill_enabled && !saved.enabled,
            "the install turned delegation on: {saved:?}"
        );
        assert_eq!(
            install["preferences"]["roles"],
            serde_json::to_value(vec![my_role()]).unwrap(),
            "the install changed the roles"
        );
    }
    assert_eq!(name(&world, "settings.skills.workflow.state"), "Installed");
    assert!(!shown(&world, "settings.skills.attn-stack.needs"));
    assert!(!shown(&world, "settings.refusal.attn-workflow"));

    click(&mut world, SWITCH);
    assert_eq!(
        writes(&world),
        [("attn_stack_enabled".to_owned(), "true".to_owned())]
    );
    assert!(world.screen().get(Target::key(SWITCH)).is("checked"));
    rest(&mut world);
}

#[test]
fn an_attn_stack_install_that_fails_is_the_switchs_refusal_with_the_daemons_words_and_retry() {
    let table = DelegationPreferences {
        workflow_skill_enabled: true,
        ..DelegationPreferences::default()
    };
    let mut world = on_skills(serving(&[], table, 0, |value| {
        (value == "true").then(|| STACK_REFUSED.to_owned())
    }));

    click(&mut world, SWITCH);
    assert!(name(&world, "settings.refusal.attn_stack_enabled").contains(STACK_REFUSED));
    assert!(
        world
            .screen()
            .descendants(Target::key("settings.skills.attn-stack"))
            .iter()
            .any(|n| n.key.as_deref() == Some("settings.refusal.attn_stack_enabled")),
        "the refusal is not on the Attn Stack's card"
    );
    assert!(!world.screen().get(Target::key(SWITCH)).is("checked"));
    click(&mut world, "settings.retry.attn_stack_enabled");
    assert_eq!(writes(&world).len(), 2);
    rest(&mut world);
}

#[test]
fn an_attn_stack_left_on_without_attn_workflow_still_turns_off() {
    let table = DelegationPreferences {
        workflow_skill_enabled: false,
        ..DelegationPreferences::default()
    };
    let mut world = on_skills(serving(&[("attn_stack_enabled", "true")], table, 0, |_| {
        None
    }));

    assert!(!world.screen().get(Target::key(SWITCH)).is("disabled"));
    assert!(!shown(&world, "settings.skills.attn-stack.needs"));
    click(&mut world, SWITCH);
    assert_eq!(
        writes(&world),
        [("attn_stack_enabled".to_owned(), "false".to_owned())]
    );
    rest(&mut world);
}

#[test]
fn turning_the_attn_stack_off_shows_the_folders_it_could_not_clean_until_the_next_write() {
    let table = DelegationPreferences {
        workflow_skill_enabled: true,
        ..DelegationPreferences::default()
    };
    let daemon = serving(&[("attn_stack_enabled", "true")], table, 0, |_| None);
    let stored: Settings = Arc::new(Mutex::new(BTreeMap::from([(
        "attn_stack_enabled".to_owned(),
        "true".to_owned(),
    )])));
    daemon.on("set_setting", move |r: &Request| {
        let mut replies = write(&stored, &|_: &str, _: &str| None, r);
        if r["value"] == "false" {
            replies[0]["notice"] = LEFT_BEHIND.into();
        }
        replies
    });
    let mut world = on_skills(daemon);

    click(&mut world, SWITCH);
    assert!(!world.screen().get(Target::key(SWITCH)).is("checked"));
    assert_eq!(
        name(&world, "settings.notice.attn_stack_enabled"),
        LEFT_BEHIND
    );
    assert!(
        world
            .screen()
            .descendants(Target::key("settings.skills.attn-stack"))
            .iter()
            .any(|n| n.key.as_deref() == Some("settings.notice.attn_stack_enabled")),
        "the notice is not on the Attn Stack's card"
    );
    assert!(!shown(&world, "settings.refusal.attn_stack_enabled"));

    click(&mut world, SWITCH);
    assert!(world.screen().get(Target::key(SWITCH)).is("checked"));
    assert!(!shown(&world, "settings.notice.attn_stack_enabled"));
    rest(&mut world);
}
