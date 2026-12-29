use attn_protocol::{
    OutpostsUpdatedMessage, RoutingResultMessage, SetMachineGroupsMessage, SetSettingMessage,
    SettingsUpdatedMessage,
};
use attn_testworld::{App, World};
use uuid::Uuid;

const LIST: &str = "outposts_updated";

#[test]
fn an_app_is_sent_the_outposts_list_again_only_when_it_says_something_new() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    turn_routing_on(&app);

    group_home(&app, "studio");
    app.await_event(LIST, |list| shows(list, "studio"));
    group_home(&app, "studio");
    group_home(&app, "attic");
    app.await_event(LIST, |list| shows(list, "attic"));

    let lists: Vec<OutpostsUpdatedMessage> = app.take_events(LIST);
    let repeated: Vec<_> = lists.iter().filter(|list| shows(list, "studio")).collect();
    assert!(
        repeated.is_empty(),
        "the app had this list already: {repeated:?}"
    );
}

fn shows(list: &OutpostsUpdatedMessage, group: &str) -> bool {
    list.home_groups.as_deref() == Some(&[group.to_owned()])
}

fn turn_routing_on(app: &App) {
    let request_id = Uuid::new_v4().to_string();
    let command = SetSettingMessage {
        request_id: Some(request_id.clone()),
        key: "delegation_routing_enabled".into(),
        value: "true".into(),
        ..SetSettingMessage::new()
    };
    let ack: SettingsUpdatedMessage = app.request(
        &command,
        "settings_updated",
        |ack: &SettingsUpdatedMessage| ack.request_id.as_ref() == Some(&request_id),
    );
    assert_eq!(ack.success, Some(true), "{ack:?}");
}

fn group_home(app: &App, group: &str) {
    let request_id = Uuid::new_v4().to_string();
    let command = SetMachineGroupsMessage {
        request_id: request_id.clone(),
        machine: "home".into(),
        groups: vec![group.into()],
        ..SetMachineGroupsMessage::new()
    };
    let done: RoutingResultMessage =
        app.request(&command, "routing_result", |done: &RoutingResultMessage| {
            done.request_id == request_id
        });
    assert!(done.success, "{done:?}");
}
