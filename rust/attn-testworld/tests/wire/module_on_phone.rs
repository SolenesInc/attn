//! The card of a module, as the home gives it to a phone whose app may not draw it.

use attn_protocol::{InstallPluginMessage, PluginActionResultMessage, ReloadPluginMessage};
use attn_testworld::{App, Phone, World};
use serde_json::{Value, json};

const PLUGIN: &str = "card-kit";
const MODULE: &str = "card";

const PLUGIN_MANIFEST: &str = r#"name = "card-kit"
version = "0.1.0"
attn_api_version = 7
description = "A card for the chat"

[[modules]]
name = "card"
path = "card"
"#;

fn write_plugin(w: &World, module_api: i64) -> String {
    let module = format!(
        r#"name = "{MODULE}"
title = "Card"
api = {module_api}

[screen.reply]
place = "chat"
script = "reply.luau"
"#
    );
    let files = [
        ("attn-plugin.toml", PLUGIN_MANIFEST),
        ("card/module.toml", &module),
        (
            "card/reply.luau",
            "return function() return ui.text { text = \"Reply\" } end\n",
        ),
    ];
    let folder = w.write_folder("checkout", &files);
    folder.to_str().unwrap().into()
}

fn await_done(app: &App, action: &str) {
    let done = app.await_event(
        "plugin_action_result",
        |result: &PluginActionResultMessage| result.action == action,
    );
    assert!(done.success, "{action}: {:?}", done.error);
}

fn link(w: &World, app: &App, module_api: i64) {
    app.send(&InstallPluginMessage {
        source: write_plugin(w, module_api),
        link: Some(true),
        ..InstallPluginMessage::new()
    });
    await_done(app, "link");
}

fn reload(w: &World, app: &App, module_api: i64) {
    write_plugin(w, module_api);
    app.send(&ReloadPluginMessage {
        name: PLUGIN.into(),
        ..ReloadPluginMessage::new()
    });
    await_done(app, "reload");
}

fn watch(phone: Phone) -> Phone {
    phone.send(&json!({"cmd": "card_watch", "module": MODULE}));
    phone
}

/// Whether the phone gets the module's screens to draw. Without them it keeps the text of the card.
fn draws(phone: &Phone) -> bool {
    let told: Value = phone.await_event("module_changed", |told| told["module"] == MODULE);
    let gone = told["gone"] == true;
    assert_eq!(gone, told["source"].is_null(), "{told}");
    !gone
}

#[test]
fn a_phone_keeps_the_text_of_a_card_while_the_home_refuses_the_api_of_its_module() {
    let mut w = World::with_cloud(&[]);
    let app = w.app();
    link(&w, &app, 7);
    let phone = watch(w.phone(&app));
    assert!(!draws(&phone), "on connecting");

    reload(&w, &app, 1);
    assert!(draws(&phone), "once the home supports the module");

    reload(&w, &app, 7);
    assert!(!draws(&phone), "once the home refuses it again");
    assert!(!draws(&watch(w.phone(&app))), "on connecting again");
}

#[test]
fn a_phone_older_than_the_api_of_a_module_keeps_the_text_of_its_card() {
    let mut w = World::with_cloud(&[]);
    let app = w.app();
    link(&w, &app, 1);
    let old = watch(w.phone_of_api(&app, 54));
    assert!(draws(&old), "module API 1 at phone 54");

    for (module_api, last_without, first_with) in [
        (2, 54, 55),
        (3, 61, 62),
        (4, 63, 64),
        (5, 67, 68),
        (6, 70, 71),
    ] {
        reload(&w, &app, module_api);
        let without = watch(w.phone_of_api(&app, last_without));
        assert!(!draws(&without), "API {module_api} at {last_without}");
        let with = watch(w.phone_of_api(&app, first_with));
        assert!(draws(&with), "API {module_api} at {first_with}");
    }
    assert!(!draws(&old), "the phone 54 that was connected all along");
}
