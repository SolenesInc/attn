use attn_protocol::{
    ChatProvidersMessage, ChatProvidersResultMessage, HarnessModelsChangedMessage,
    SetSettingMessage, SettingsUpdatedMessage,
};
use attn_testworld::World;

#[test]
fn attnx_names_each_keys_start_and_which_models_the_plan_and_balance_pay_for() {
    let mut world = World::with_attnx_providers();
    let app = world.app();
    let set = |key: &str, value: &str| {
        let change = SetSettingMessage {
            key: key.into(),
            value: value.into(),
            request_id: Some(key.into()),
            ..SetSettingMessage::new()
        };
        let reply = app.request(&change, "settings_updated", |m: &SettingsUpdatedMessage| {
            m.request_id == change.request_id
        });
        assert_eq!(reply.success, Some(true), "{:?}", reply.error);
    };
    set("chat_agents_enabled", "true");
    set("attnx_chat_enabled", "true");
    let connections = || {
        let get = ChatProvidersMessage {
            agent: "attnx".into(),
            request_id: "account".into(),
            ..ChatProvidersMessage::new()
        };
        let reply = app.request(
            &get,
            "chat_providers_result",
            |m: &ChatProvidersResultMessage| m.request_id == get.request_id,
        );
        assert!(reply.success, "{:?}", reply.error);
        reply.provider.unwrap().connections.unwrap()
    };
    let signed_out = connections();
    let starts: Vec<_> = signed_out
        .iter()
        .map(|c| (c.id.as_str(), c.key_starts.as_ref().unwrap()[0].as_str()))
        .collect();
    assert_eq!(
        starts,
        [
            ("openai", "sk-"),
            ("anthropic", "sk-ant-"),
            ("opencode", "oc_sk_")
        ]
    );
    let payers_for = |key| {
        set("attnx.opencode_key", key);
        app.await_event(
            "harness_models_changed",
            |m: &HarnessModelsChangedMessage| m.harness == "attnx",
        );
        connections()
            .into_iter()
            .find(|c| c.id == "opencode")
            .unwrap()
            .payers
            .unwrap()
    };
    let subscribed = payers_for("subscribed");
    let [plan, balance] = subscribed.as_slice() else {
        panic!("{subscribed:?}")
    };
    assert_eq!(
        (plan.serves.as_str(), plan.name.as_str(), plan.per_token),
        ("opencode-go", "Go plan", false)
    );
    assert_eq!(
        (
            balance.serves.as_str(),
            balance.name.as_str(),
            balance.per_token
        ),
        ("opencode", "Pay as you go", true)
    );
    let only = payers_for("balance");
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].label, "OpenCode balance");
}
