use std::collections::BTreeMap;

use attn_protocol::{
    ActorRef, ActorView, AgentCloseRule, ApprovalRuleScope, ApprovalRulesKeepMessage, AttachPolicy,
    AttachSessionMessage, GitFailure, GitOperation, GitOperationKind, GitOperationStatus,
    HarnessAdapter, HarnessInstallation, PartyRef, PartyView, ProfileActionResultMessage,
    ProfileErrorCode, SessionID, SessionReopen, SessionReopenAction, SessionReopenMessage,
    TerminalID,
};

#[test]
fn wire_enum_round_trips_known_unknown_and_escaped_strings() {
    let cases = [
        (AttachPolicy::FreshSpawn, "fresh_spawn"),
        (AttachPolicy::RelaunchRestore, "relaunch_restore"),
        (AttachPolicy::SameAppRemount, "same_app_remount"),
        (AttachPolicy::Revive, "revive"),
    ];
    for (variant, wire) in cases {
        let json = serde_json::to_string(&variant).expect("serialize known enum");
        assert_eq!(json, format!("\"{wire}\""));
        assert_eq!(variant.as_str(), wire);
        assert_eq!(variant.to_string(), wire);
        assert_eq!(format!("{variant:<20}"), format!("{wire:<20}"));
        assert_eq!(format!("{variant:>20}"), format!("{wire:>20}"));
        assert_eq!(variant.as_ref(), wire);
        assert!(!variant.is_empty());
        assert_eq!(AttachPolicy::parse_known(wire), Some(variant.clone()));
        assert_eq!(AttachPolicy::from_wire(wire), variant);
        let decoded: AttachPolicy = serde_json::from_str(&json).expect("deserialize known enum");
        assert_eq!(decoded, variant);
    }

    assert_eq!(AttachPolicy::parse_known("future_policy"), None);
    assert_eq!(AttachPolicy::parse_known(""), None);

    let unknown: AttachPolicy =
        serde_json::from_str(r#""future_policy""#).expect("deserialize unknown enum");
    assert_eq!(unknown, AttachPolicy::Unrecognized("future_policy".into()));
    assert_eq!(unknown.as_str(), "future_policy");
    assert_eq!(format!("{unknown:<16}"), format!("{:<16}", "future_policy"));
    assert_eq!(format!("{unknown:>16}"), format!("{:>16}", "future_policy"));
    assert_eq!(
        serde_json::to_string(&unknown).expect("serialize unknown enum"),
        r#""future_policy""#
    );

    let escaped_known: ApprovalRuleScope =
        serde_json::from_str(r#""al\u0077ays""#).expect("deserialize escaped known enum");
    assert_eq!(escaped_known, ApprovalRuleScope::Always);

    let escaped_unknown: ApprovalRuleScope =
        serde_json::from_str(r#""fut\u0075re""#).expect("deserialize escaped unknown enum");
    assert_eq!(
        escaped_unknown,
        ApprovalRuleScope::Unrecognized("future".into())
    );

    let wrong_type = serde_json::from_str::<ApprovalRuleScope>("42")
        .expect_err("non-string must fail enum deserialization");
    assert!(
        wrong_type.to_string().contains("expected a string"),
        "{wrong_type}"
    );
}

#[test]
fn wire_enum_defaults_to_empty_unrecognized_and_preserves_missing_as_zero() {
    let default_scope = ApprovalRuleScope::default();
    assert_eq!(
        default_scope,
        ApprovalRuleScope::Unrecognized(String::new())
    );
    assert!(default_scope.is_empty());
    assert_eq!(default_scope.as_str(), "");
    assert_eq!(
        serde_json::to_string(&default_scope).expect("serialize default enum"),
        r#""""#
    );

    let default_adapter = HarnessAdapter::default();
    assert_eq!(
        default_adapter.installation,
        HarnessInstallation::Unrecognized(String::new())
    );
    assert!(default_adapter.available());
    assert!(
        HarnessAdapter {
            installation: HarnessInstallation::Installed,
            ..HarnessAdapter::default()
        }
        .available()
    );
    assert!(
        HarnessAdapter {
            installation: HarnessInstallation::Checking,
            ..HarnessAdapter::default()
        }
        .available()
    );
    assert!(
        HarnessAdapter {
            installation: HarnessInstallation::Unrecognized("future".into()),
            ..HarnessAdapter::default()
        }
        .available()
    );
    assert!(
        !HarnessAdapter {
            installation: HarnessInstallation::Missing,
            ..HarnessAdapter::default()
        }
        .available()
    );

    let missing_scope = serde_json::from_str::<ApprovalRulesKeepMessage>(
        r#"{"cmd":"approval_rules_keep","patterns":["p"],"session_id":"s1","tool":"bash"}"#,
    );
    #[cfg(feature = "missing_as_zero")]
    assert_eq!(
        missing_scope.expect("missing_as_zero fills default").scope,
        ApprovalRuleScope::Unrecognized(String::new())
    );
    #[cfg(not(feature = "missing_as_zero"))]
    assert!(
        missing_scope
            .expect_err("required enum field must fail when missing")
            .to_string()
            .starts_with("missing field `scope`")
    );
}

#[test]
fn pilot_structs_and_vec_enum_preserve_wire_json() {
    let reopen_json = r#"{"actions":["reopen","recreate_worktree_and_reopen","future_action"],"directory_state":"missing","profile_deleted":false,"profile_id":"p1","reopenable":true}"#;
    let reopen: SessionReopen = serde_json::from_str(reopen_json).expect("decode SessionReopen");
    assert_eq!(
        reopen.actions,
        vec![
            SessionReopenAction::Reopen,
            SessionReopenAction::RecreateWorktreeAndReopen,
            SessionReopenAction::Unrecognized("future_action".into()),
        ]
    );
    assert_eq!(
        serde_json::to_string(&reopen).expect("encode SessionReopen"),
        reopen_json
    );

    let null_actions_json = r#"{"actions":null,"directory_state":"missing","profile_deleted":false,"profile_id":"p1","reopenable":false}"#;
    let null_actions: SessionReopen =
        serde_json::from_str(null_actions_json).expect("decode null actions");
    assert_eq!(null_actions.actions, Vec::new());

    #[cfg(feature = "missing_as_zero")]
    {
        let null_element: SessionReopen = serde_json::from_str(
            r#"{"actions":["reopen",null],"directory_state":"missing","profile_deleted":false,"profile_id":"p1","reopenable":true}"#,
        )
        .expect("missing_as_zero decodes null element in Vec<Enum>");
        assert_eq!(
            null_element.actions,
            vec![
                SessionReopenAction::Reopen,
                SessionReopenAction::Unrecognized(String::new()),
            ]
        );
    }

    let git_op_json = r#"{"failure":"dirty_worktree","id":"op-1","kind":"status","started_at":"2026-01-01T00:00:00Z","status":"failed"}"#;
    let git_op: GitOperation = serde_json::from_str(git_op_json).expect("decode GitOperation");
    assert_eq!(git_op.failure, Some(GitFailure::DirtyWorktree));
    assert_eq!(git_op.kind, GitOperationKind::Unrecognized("status".into()));
    assert_eq!(git_op.status, GitOperationStatus::Failed);
    assert_eq!(
        serde_json::to_string(&git_op).expect("encode GitOperation"),
        git_op_json
    );

    let profile_err_json = r#"{"action":"delete","error_code":"last_profile","event":"profile_action_result","request_id":"r1","success":false}"#;
    let profile_err: ProfileActionResultMessage =
        serde_json::from_str(profile_err_json).expect("decode ProfileActionResultMessage");
    assert_eq!(profile_err.error_code, Some(ProfileErrorCode::LastProfile));
    assert_eq!(
        serde_json::to_string(&profile_err).expect("encode ProfileActionResultMessage"),
        profile_err_json
    );

    let attach_json = r#"{"attach_policy":"revive","cmd":"attach_session","id":"t1"}"#;
    let attach: AttachSessionMessage =
        serde_json::from_str(attach_json).expect("decode AttachSessionMessage");
    assert_eq!(attach.id, TerminalID::new("t1"));
    assert_eq!(attach.attach_policy, Some(AttachPolicy::Revive));
    assert_eq!(
        serde_json::to_string(&attach).expect("encode AttachSessionMessage"),
        attach_json
    );

    let reopen_msg_json = r#"{"action":"future_reopen","cmd":"session_reopen","session_id":"s1"}"#;
    let reopen_msg: SessionReopenMessage =
        serde_json::from_str(reopen_msg_json).expect("decode SessionReopenMessage");
    assert_eq!(reopen_msg.session_id, SessionID::new("s1"));
    assert_eq!(
        reopen_msg.action,
        Some(SessionReopenAction::Unrecognized("future_reopen".into()))
    );
    assert_eq!(
        serde_json::to_string(&reopen_msg).expect("encode SessionReopenMessage"),
        reopen_msg_json
    );
}

#[test]
fn wire_scalars_preserve_wire_json_and_borrow_as_str() {
    let party = PartyRef::new("member:keel");
    assert_eq!(party.as_str(), "member:keel");
    assert_eq!(party.to_string(), "member:keel");
    assert_eq!(format!("{party:<16}"), format!("{:<16}", "member:keel"));
    assert_eq!(format!("{party:>16}"), format!("{:>16}", "member:keel"));
    assert_eq!(party.as_ref(), "member:keel");
    assert!(!party.is_empty());
    assert!(PartyRef::default().is_empty());

    let mut by_party = BTreeMap::new();
    by_party.insert(party.clone(), 1);
    assert_eq!(by_party.get("member:keel"), Some(&1));
    assert_eq!(party.into_inner(), "member:keel");

    let party_json = r#"{"name":"Keel","ref":"member:keel"}"#;
    let party_view: PartyView = serde_json::from_str(party_json).expect("decode PartyView");
    assert_eq!(party_view.r#ref, PartyRef::new("member:keel"));
    assert_eq!(
        serde_json::to_string(&party_view).expect("encode PartyView"),
        party_json
    );

    let actor_json = r#"{"name":"the user","ref":"user"}"#;
    let actor_view: ActorView = serde_json::from_str(actor_json).expect("decode ActorView");
    assert_eq!(actor_view.r#ref, ActorRef::new("user"));
    assert_eq!(
        serde_json::to_string(&actor_view).expect("encode ActorView"),
        actor_json
    );

    let terminal = TerminalID::new("term-42");
    assert_eq!(terminal.as_str(), "term-42");
    assert_eq!(terminal.to_string(), "term-42");
    assert_eq!(terminal.as_ref(), "term-42");
    assert!(!terminal.is_empty());
    assert!(TerminalID::default().is_empty());
    let mut by_terminal = BTreeMap::new();
    by_terminal.insert(terminal.clone(), 1);
    assert_eq!(by_terminal.get("term-42"), Some(&1));
    assert_eq!(terminal.into_inner(), "term-42");

    let session = SessionID::new("sess-99");
    assert_eq!(session.as_str(), "sess-99");
    assert_eq!(session.to_string(), "sess-99");
    assert_eq!(session.as_ref(), "sess-99");
    assert!(!session.is_empty());
    assert!(SessionID::default().is_empty());
    let mut by_session = BTreeMap::new();
    by_session.insert(session.clone(), 1);
    assert_eq!(by_session.get("sess-99"), Some(&1));
    assert_eq!(session.into_inner(), "sess-99");
}

#[test]
fn agent_close_rule_itself_round_trips_wire_self() {
    let cases = [
        (AgentCloseRule::Itself, "self"),
        (AgentCloseRule::Dispatcher, "dispatcher"),
        (AgentCloseRule::ChiefOfStaff, "chief_of_staff"),
    ];
    for (variant, wire) in cases {
        let json = serde_json::to_string(&variant).expect("serialize AgentCloseRule");
        assert_eq!(json, format!("\"{wire}\""));
        assert_eq!(variant.as_str(), wire);
        assert_eq!(variant.to_string(), wire);
        assert_eq!(AgentCloseRule::parse_known(wire), Some(variant.clone()));
        assert_eq!(AgentCloseRule::from_wire(wire), variant);
        let decoded: AgentCloseRule =
            serde_json::from_str(&json).expect("deserialize AgentCloseRule");
        assert_eq!(decoded, variant);
    }
    let unknown: AgentCloseRule =
        serde_json::from_str(r#""future_rule""#).expect("deserialize unknown AgentCloseRule");
    assert_eq!(unknown, AgentCloseRule::Unrecognized("future_rule".into()));
    assert_eq!(
        serde_json::to_string(&unknown).expect("serialize unknown AgentCloseRule"),
        r#""future_rule""#
    );
}
