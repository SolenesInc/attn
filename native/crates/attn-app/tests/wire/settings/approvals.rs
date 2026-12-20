use std::sync::{Arc, Mutex};

use attn_testkit::{Target, World};
use serde_json::{Value, json};

use super::{accepting, click, named, open, press_close};

fn rule(id: &str, pattern: &str, scope: &str) -> Value {
    json!({"id": id, "tool": "Bash", "pattern": pattern, "scope": scope,
           "made_in": "sess-gone", "made_at": "2026-12-20T10:00:00Z"})
}

fn on_approvals(listed: Vec<Value>) -> (World, Arc<Mutex<Vec<Value>>>) {
    let (daemon, _) = accepting(&[
        ("chat_agents_enabled", "true"),
        ("chat_approvals_enabled", "true"),
    ]);
    let listed = Arc::new(Mutex::new(listed));
    let read = listed.clone();
    let revoked = listed.clone();
    daemon.on("approval_rules", move |r| {
        json!({"event": "chat_result", "request_id": r["request_id"], "success": true,
               "rules": *read.lock().unwrap()})
    });
    daemon.on("approval_rule_revoke", move |r| {
        revoked.lock().unwrap().retain(|rule| rule["id"] != r["id"]);
        json!({"event": "chat_result", "request_id": r["request_id"], "success": true})
    });
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.approvals");
    (world, listed)
}

#[test]
fn lists_every_rule_with_its_scope_and_chat_and_revoke_ends_it() {
    let (mut world, listed) = on_approvals(vec![
        rule("rule-1", "git push *", "always"),
        rule("rule-2", "", "session"),
    ]);
    assert_eq!(
        named(&world, "settings.approvals.rule.rule-1").as_deref(),
        Some("git push *")
    );
    let copy = named(&world, "settings.approvals.rule.rule-1.copy").unwrap_or_default();
    assert!(
        copy.starts_with("Bash · Always, in every chat · made in a closed chat · "),
        "{copy}"
    );
    assert_eq!(
        named(&world, "settings.approvals.rule.rule-2").as_deref(),
        Some("every Bash call")
    );

    click(&mut world, "settings.approvals.rule.rule-1.revoke");
    let revoked: Vec<Value> = (world.daemon.sent_of("approval_rule_revoke").iter())
        .map(|sent| sent["id"].clone())
        .collect();
    assert_eq!(revoked, [json!("rule-1")]);
    assert!(
        world
            .screen()
            .find(Target::key("settings.approvals.rule.rule-1"))
            .is_none(),
        "the list reads the rules again after a revoke"
    );
    assert!(
        world
            .screen()
            .find(Target::key("settings.approvals.rule.rule-2"))
            .is_some()
    );

    listed
        .lock()
        .unwrap()
        .push(rule("rule-3", "make *", "always"));
    press_close(&mut world);
    world.settle();
    open(&mut world);
    assert_eq!(
        named(&world, "settings.approvals.rule.rule-3").as_deref(),
        Some("make *"),
        "opening Settings again reads a rule kept elsewhere"
    );
}
