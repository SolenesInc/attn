use attn_protocol::{
    Desktop, DesktopCreateMessage, DesktopSetOrderMessage, ProfileActionResultMessage,
};
use attn_testworld::{App, World};
use serde::Serialize;

#[test]
fn a_numbered_desktop_opens_between_two_that_were_sorted() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    let first = first_desktop(&app);
    let home = format!("{}/home", first.profile_id);
    let third = opened(&app, first.profile_id.as_str(), 3);
    let sort = DesktopSetOrderMessage {
        desktop_ids: vec![home.clone(), first.id.clone(), third.clone()],
        profile_id: attn_protocol::ProfileRef::new(first.profile_id.as_str()),
        request_id: "sort".into(),
        ..DesktopSetOrderMessage::default()
    };
    acted(&app, &sort, "sort");
    let second = opened(&app, first.profile_id.as_str(), 2);
    assert_eq!(in_order(&mut w), [home, first.id, second, third]);
}

fn opened(app: &App, profile: &str, number: i64) -> String {
    let request = format!("open {number}");
    let open = DesktopCreateMessage {
        profile_id: attn_protocol::ProfileRef::new(profile),
        request_id: request.clone(),
        shortcut_slot: Some(number),
        ..DesktopCreateMessage::default()
    };
    let profile = acted(app, &open, &request).profile;
    profile.unwrap().current_desktop_id
}

fn acted(app: &App, command: &impl Serialize, request: &str) -> ProfileActionResultMessage {
    let result = |told: &ProfileActionResultMessage| told.request_id == request;
    let told = app.request(command, "profile_action_result", result);
    assert!(told.success, "{request}: {:?}", told.error);
    told
}

fn first_desktop(app: &App) -> Desktop {
    app.initial
        .desktops
        .as_deref()
        .unwrap()
        .iter()
        .find(|d| d.kind != attn_protocol::DesktopKind::Home)
        .cloned()
        .expect("an ordinary desktop")
}

fn in_order(w: &mut World) -> Vec<String> {
    let mut desktops = w.app().initial.desktops.clone().unwrap();
    desktops.sort_by(|a, b| a.order_key.cmp(&b.order_key));
    desktops.into_iter().map(|desktop| desktop.id).collect()
}
