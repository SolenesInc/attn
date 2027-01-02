#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use attn_protocol::{DelegateRolesChangeResult, DelegateRolesResult, DelegationPreferences};
use attn_testworld::{CLAUDE, Client, World};
use serde_json::{Value, json};

const MODEL: &str = "claude-sonnet-fake";

fn offered(cli: &Client) -> Vec<String> {
    let listed: DelegateRolesResult = cli.run("delegate roles", json!({}));
    let choices = listed.roles.into_iter().flat_map(|role| role.choices);
    choices.map(|choice| choice.id).collect()
}

fn change(cli: &Client, command: &str, args: Value) -> (DelegationPreferences, Vec<String>) {
    let changed: DelegateRolesChangeResult = cli.run(&format!("delegate roles {command}"), args);
    (changed.preferences, changed.changes)
}

#[test]
fn an_alternative_that_is_off_keeps_its_content_and_is_neither_offered_nor_started() {
    let mut w = World::new(&[CLAUDE]);
    let cli = w.client();
    let selection = json!({"harness": CLAUDE, "model": MODEL});
    let saved_before_alternatives_turned_off = json!({
        "revision": 0,
        "enabled": true,
        "roles": [{
            "id": "builder",
            "name": "Builder",
            "enabled": true,
            "default_choice_id": "default",
            "choices": [
                {"id": "default", "name": "Default", "when": "", "selection": selection},
                {"id": "copywriter", "name": "Copywriter", "when": "Only words change", "selection": selection},
            ],
        }],
        "fallback": {"selection": selection},
    });
    let args = json!({"table": saved_before_alternatives_turned_off});
    let (before, _) = change(&cli, "apply", args);
    assert_eq!(offered(&cli), ["default", "copywriter"]);

    let copywriter = json!({"role": "builder/copywriter"});
    let (off, told) = change(&cli, "disable", copywriter.clone());
    assert_eq!(told, ["builder/copywriter: turned off"]);
    w.restart();
    let cli = w.client();
    assert_eq!(offered(&cli), ["default"]);

    let folder = w.path("shop");
    std::fs::create_dir_all(&folder).unwrap();
    let asked = json!({"role": "builder", "choice": "copywriter", "brief": "Reword the sign", "cwd": folder});
    let refused = cli.refusal("delegate", asked).message;
    let said = r#"choice "copywriter" of role "builder" is turned off"#;
    assert!(refused.contains(said), "{refused}");
    assert!(
        cli.query().is_empty(),
        "the refused choice started an agent"
    );

    let default = json!({"role": "builder/default"});
    let refused = cli.refusal("delegate roles disable", default).message;
    assert!(refused.contains("cannot turn off its default"), "{refused}");
    let unknown = json!({"role": "builder/nobody"});
    let refused = cli.refusal("delegate roles disable", unknown);
    assert_eq!(refused.code, "no_alternative");

    let (on, told) = change(&cli, "enable", copywriter);
    assert_eq!(told, ["builder/copywriter: turned on"]);
    assert_eq!(on.revision, off.revision + 1);
    assert_eq!(json!(on.roles), json!(before.roles));
    assert_eq!(offered(&cli), ["default", "copywriter"]);

    change(&cli, "rollback", json!({}));
    assert_eq!(offered(&cli), ["default"]);
    let exported: Value = cli.run("delegate roles show", json!({}));
    let args = json!({"table": {
        "revision": exported["revision"],
        "enabled": exported["enabled"],
        "workflow_skill_enabled": exported["workflow_skill_enabled"],
        "roles": exported["roles"],
        "fallback": exported["fallback"],
    }});
    let (_, told) = change(&cli, "apply", args);
    assert_eq!(told, Vec::<String>::new());
    assert_eq!(offered(&cli), ["default"]);
}
