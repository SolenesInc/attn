use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{
    Profile, ProfileActionResultMessage, ProfileCreateMessage, ProfileDeleteMessage, ProfileID,
    ProfileSelectMessage, Session, SessionListMessage, SessionListResult, SessionListResultMessage,
};
use attn_testworld::{App, World};
use serde_json::json;
use uuid::Uuid;

pub fn create_profile(app: &App, name: &str) -> Profile {
    let req = ProfileCreateMessage {
        name: name.into(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileCreateMessage::new()
    };
    let created = app.request(
        &req,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == req.request_id,
    );
    assert!(created.success, "{created:?}");
    created.profile.expect("created profile")
}

pub fn select_profile(app: &App, profile_id: &str) {
    let req = ProfileSelectMessage {
        profile_id: ProfileID::new(profile_id),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileSelectMessage::new()
    };
    let selected = app.request(
        &req,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == req.request_id,
    );
    assert!(selected.success, "{selected:?}");
}

pub fn delete_profile(app: &App, profile: &Profile) {
    let req = ProfileDeleteMessage {
        profile_id: profile.id.clone(),
        expected_revision: profile.revision,
        request_id: Uuid::new_v4().to_string(),
        ..ProfileDeleteMessage::new()
    };
    let deleted = app.request(
        &req,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == req.request_id,
    );
    assert!(deleted.success, "{deleted:?}");
}

fn ws_session_list(app: &App, msg: SessionListMessage) -> SessionListResultMessage {
    let request_id = Uuid::new_v4().to_string();
    let req = SessionListMessage {
        request_id: Some(request_id.clone()),
        ..msg
    };
    app.request(
        &req,
        "session_list_result",
        |r: &SessionListResultMessage| r.request_id == request_id,
    )
}

fn sorted_ids(page: &SessionListResult) -> Vec<String> {
    let mut ids: Vec<String> = page
        .entries
        .iter()
        .map(|entry| entry.id.as_str().to_owned())
        .collect();
    ids.sort();
    ids
}

fn sorted_tree_ids(page: &SessionListResult) -> Vec<String> {
    let mut ids: Vec<String> = page
        .tree
        .iter()
        .flatten()
        .flat_map(|group| {
            group
                .rows
                .iter()
                .map(|row| row.session_id.as_str().to_owned())
        })
        .collect();
    ids.sort();
    ids
}

fn inject(w: &World, id: &str, profile_id: &str) {
    w.client().inject_session(Session {
        id: attn_protocol::SessionID::new(id),
        label: id.into(),
        directory: w.path(id).to_str().unwrap().into(),
        agent: "claude".into(),
        profile_id: ProfileID::new(profile_id),
        ..Session::default()
    });
}

#[test]
fn session_ledger_resolves_profile_by_name_or_id_across_all_paths() {
    let mut w = World::new(&[]);
    let app = w.trusted_app();
    let cli = w.client();

    let home_id = app.selected_profile();
    let home_name = app
        .initial
        .profiles
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find(|p| p.id.as_str() == home_id)
        .expect("selected profile in initial state")
        .name
        .clone();

    let work = create_profile(&app, "Work");
    let work_app = w.trusted_app();
    select_profile(&work_app, work.id.as_str());

    let archived = create_profile(&app, "Archived");

    inject(&w, "home-session", &home_id);
    inject(&w, "work-session", work.id.as_str());
    inject(&w, "archived-session", archived.id.as_str());
    cli.unregister("archived-session");

    let archived_app = w.trusted_app();
    select_profile(&archived_app, archived.id.as_str());
    let archived_current = w
        .trusted_app()
        .initial
        .profiles
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find(|p| p.id == archived.id)
        .cloned()
        .expect("archived profile before delete");
    delete_profile(&app, &archived_current);

    for selector in ["Work", "work", work.id.as_str()] {
        let cmd_page: SessionListResult =
            cli.run("session list", json!({ "all": true, "profile": selector }));
        assert_eq!(
            sorted_ids(&cmd_page),
            vec!["work-session"],
            "unbound session list --profile {selector}"
        );

        let sock_page = cli.session_list(&SessionListMessage {
            all: Some(true),
            profile_id: Some(attn_protocol::ProfileRef::new(selector)),
            ..SessionListMessage::new()
        });
        assert_eq!(
            sorted_ids(&sock_page),
            vec!["work-session"],
            "raw socket session list profile {selector}"
        );

        let tree_page: SessionListResult =
            cli.run("session list", json!({ "tree": true, "profile": selector }));
        assert_eq!(
            sorted_tree_ids(&tree_page),
            vec!["work-session"],
            "unbound --tree --profile {selector}"
        );
    }

    let refused_list = cli.refusal(
        "session list",
        json!({ "all": true, "profile": "NoSuchProfile" }),
    );
    assert_eq!(refused_list.code, REFUSAL_INVALID_INPUT, "{refused_list:?}");

    let refused_tree = cli.refusal(
        "session list",
        json!({ "tree": true, "profile": "NoSuchProfile" }),
    );
    assert_eq!(refused_tree.code, REFUSAL_INVALID_INPUT, "{refused_tree:?}");

    let refused_sock = cli.try_session_list(&SessionListMessage {
        all: Some(true),
        profile_id: Some(attn_protocol::ProfileRef::new("NoSuchProfile")),
        ..SessionListMessage::new()
    });
    assert!(!refused_sock.ok, "{refused_sock:?}");
    assert_eq!(
        refused_sock.error_code.as_deref(),
        Some(REFUSAL_INVALID_INPUT),
        "{refused_sock:?}"
    );
    assert_eq!(
        refused_sock.refusal,
        Some(attn_protocol::Refusal::InvalidInput),
        "{refused_sock:?}"
    );

    let deleted_cmd: SessionListResult = cli.run(
        "session list",
        json!({ "all": true, "profile": archived.id }),
    );
    assert_eq!(sorted_ids(&deleted_cmd), vec!["archived-session"]);

    let deleted_sock = cli.session_list(&SessionListMessage {
        all: Some(true),
        profile_id: Some(attn_protocol::ProfileRef::new(archived.id.as_str())),
        ..SessionListMessage::new()
    });
    assert_eq!(sorted_ids(&deleted_sock), vec!["archived-session"]);

    let refused_deleted_name = cli.refusal(
        "session list",
        json!({ "all": true, "profile": "Archived" }),
    );
    assert_eq!(
        refused_deleted_name.code, REFUSAL_INVALID_INPUT,
        "{refused_deleted_name:?}"
    );

    let reused_live = create_profile(&app, "Archived");
    inject(&w, "reused-live-session", reused_live.id.as_str());
    let by_reused_name: SessionListResult = cli.run(
        "session list",
        json!({ "all": true, "profile": "Archived" }),
    );
    assert_eq!(sorted_ids(&by_reused_name), vec!["reused-live-session"]);
    let by_deleted_id: SessionListResult = cli.run(
        "session list",
        json!({ "all": true, "profile": archived.id }),
    );
    assert_eq!(sorted_ids(&by_deleted_id), vec!["archived-session"]);

    let home_lower = home_name.to_lowercase();
    for selector in [home_name.as_str(), home_lower.as_str(), home_id.as_str()] {
        let own_page: SessionListResult = cli.run_in_profile(
            &home_id,
            "session list",
            json!({ "all": true, "profile": selector }),
        );
        assert_eq!(
            sorted_ids(&own_page),
            vec!["home-session"],
            "bound profile session list own {selector}"
        );

        let own_as_session: SessionListResult = cli.run_as(
            "home-session",
            "session list",
            json!({ "all": true, "profile": selector }),
        );
        assert_eq!(
            sorted_ids(&own_as_session),
            vec!["home-session"],
            "bound session list own {selector}"
        );

        let own_tree: SessionListResult = cli.run_in_profile(
            &home_id,
            "session list",
            json!({ "tree": true, "profile": selector }),
        );
        assert_eq!(
            sorted_tree_ids(&own_tree),
            vec!["home-session"],
            "bound --tree own {selector}"
        );
    }

    for selector in ["Work", "work"] {
        let ws_own = ws_session_list(
            &work_app,
            SessionListMessage {
                all: Some(true),
                profile_id: Some(attn_protocol::ProfileRef::new(selector)),
                ..SessionListMessage::new()
            },
        );
        assert!(ws_own.success, "ws own name {selector}: {ws_own:?}");
        assert_eq!(
            sorted_ids(ws_own.result.as_ref().expect("ws result")),
            vec!["work-session"],
            "ws own name {selector}"
        );
    }

    for foreign in [
        "Work",
        work.id.as_str(),
        archived.id.as_str(),
        "NoSuchProfile",
    ] {
        let list_page: SessionListResult = cli.run_in_profile(
            &home_id,
            "session list",
            json!({ "all": true, "profile": foreign }),
        );
        assert!(
            list_page.entries.is_empty(),
            "bound session list {foreign}: {list_page:?}"
        );

        let tree_page: SessionListResult = cli.run_in_profile(
            &home_id,
            "session list",
            json!({ "tree": true, "profile": foreign }),
        );
        assert!(
            sorted_tree_ids(&tree_page).is_empty(),
            "bound --tree {foreign}: {tree_page:?}"
        );
    }
}
