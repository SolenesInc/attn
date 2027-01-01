use attn_protocol::{CommandOutcome, CommandOutcomeEvent};
use attn_testworld::{CLAUDE, World};
use serde_json::{Value, json};

use super::mcp::{mcp_endpoint, mcp_script_call};

#[test]
fn every_way_to_make_change_or_remove_a_bot_is_refused_with_the_setting_that_is_off() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let (addr, auth) = mcp_endpoint(&w.launched(&session));
    let set = json!({"bot": "Ledger", "instructions": "Rhyme."});
    let revert = json!({"bot": "Ledger", "what": "instructions"});
    let changes = [
        ("new", json!({"name": "Ledger"})),
        ("set", set),
        ("revert", revert),
        ("remove", json!({"bot": "Ledger"})),
    ];

    let refuses_naming = |step: &str, setting: &str| {
        let refused = cli.refusal("bot ls", json!({}));
        assert!(
            refused.message.contains(setting),
            "{step}: bot ls = {refused:?}"
        );
        for (verb, args) in &changes {
            let refused = cli.refusal(&format!("bot {verb}"), args);
            assert!(
                refused.message.contains(setting),
                "{step}: attn bot {verb} = {refused:?}"
            );
            let tool = format!("bot_{verb}");
            let script = format!(
                "try {{ {tool}({args}); return 'done' }} catch (e) {{ return 'refused: ' + e.message }}"
            );
            let reply = mcp_script_call(&addr, &auth, "attn_do", &script);
            assert!(
                reply.contains("refused: ") && reply.contains(setting),
                "{step}: the tool {tool} = {reply}"
            );
            let request = format!("{verb}-{setting}");
            let mut message = args.clone();
            message["cmd"] = Value::String(tool.clone());
            message["request_id"] = Value::String(request.clone());
            let answer: CommandOutcomeEvent =
                app.request(&message, "command_outcome", |e: &CommandOutcomeEvent| {
                    e.request_id == request
                });
            assert!(
                answer.outcome == CommandOutcome::Refused
                    && answer
                        .reason
                        .as_deref()
                        .is_some_and(|r| r.contains(setting)),
                "{step}: the app's {tool} = {answer:?}"
            );
        }
    };

    refuses_naming("with every setting off", "bots_enabled");
    app.set("bots_enabled", "true");
    refuses_naming("with bots on and chats off", "chat_agents_enabled");
    app.set("chat_agents_enabled", "true");
    let listed: Value = cli.run("bot ls", json!({}));
    assert_eq!(
        listed["bots"],
        json!([]),
        "with every setting on and no bot made"
    );
}
