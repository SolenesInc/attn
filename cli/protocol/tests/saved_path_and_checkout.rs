use attn_protocol::{
    Ask, CheckoutInspectMessage, CheckoutInspection, CrewMember, PathPresence,
    ReopenWorktreeResult, SavedPath, SeedContinuation, Session, SessionLaunch,
    SetSessionResumeIDMessage, StopMessage,
};

#[test]
fn saved_path_wire_json_is_byte_identical_to_plain_string() {
    let path = SavedPath::new(" /work/shop ");
    assert!(!path.is_empty());
    assert_eq!(path.as_unverified_str(), " /work/shop ");
    assert_eq!(format!("{path}"), " /work/shop ");
    assert_eq!(path.trimmed(), SavedPath::new("/work/shop"));
    assert_eq!(path.trimmed().into_unverified_string(), "/work/shop");

    let encoded = serde_json::to_string(&SavedPath::new("/work/shop")).unwrap();
    assert_eq!(encoded, r#""/work/shop""#);
    let decoded: SavedPath = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, SavedPath::new("/work/shop"));

    let inspect_json = r#"{"cmd":"checkout_inspect","cwd":"/work/shop","host":"studio"}"#;
    let inspect: CheckoutInspectMessage = serde_json::from_str(inspect_json).unwrap();
    assert_eq!(inspect.cwd, SavedPath::new("/work/shop"));
    assert_eq!(serde_json::to_string(&inspect).unwrap(), inspect_json);

    let stop_json = r#"{"cmd":"stop","id":"t-1","transcript_path":"/work/shop/t.jsonl"}"#;
    let stop: StopMessage = serde_json::from_str(stop_json).unwrap();
    assert_eq!(stop.transcript_path, SavedPath::new("/work/shop/t.jsonl"));
    assert_eq!(serde_json::to_string(&stop).unwrap(), stop_json);

    let resume_with_path = r#"{"cmd":"set_session_resume_id","id":"t-1","resume_session_id":"r-1","transcript_path":"/work/t.jsonl"}"#;
    let parsed_resume: SetSessionResumeIDMessage = serde_json::from_str(resume_with_path).unwrap();
    assert_eq!(
        parsed_resume.transcript_path,
        Some(SavedPath::new("/work/t.jsonl"))
    );
    assert_eq!(
        serde_json::to_string(&parsed_resume).unwrap(),
        resume_with_path
    );

    let resume_without_path =
        r#"{"cmd":"set_session_resume_id","id":"t-1","resume_session_id":"r-1"}"#;
    let parsed_no_path: SetSessionResumeIDMessage =
        serde_json::from_str(resume_without_path).unwrap();
    assert_eq!(parsed_no_path.transcript_path, None);
    assert_eq!(
        serde_json::to_string(&parsed_no_path).unwrap(),
        resume_without_path
    );

    let launch_json = r#"{"cwd":"/work/shop","steps":[]}"#;
    let launch: SessionLaunch = serde_json::from_str(launch_json).unwrap();
    assert_eq!(launch.cwd, Some(SavedPath::new("/work/shop")));
    assert_eq!(serde_json::to_string(&launch).unwrap(), launch_json);

    let continuation_json = r#"{"agent":"claude","cwd":"/work/shop/sub","directory_state":"present","execution_id":"e-1","handover_placement":"reuse_cwd","repository_root":"/work/shop","resume_available":true,"session_live":false,"source":"execution"}"#;
    let continuation: SeedContinuation = serde_json::from_str(continuation_json).unwrap();
    assert_eq!(continuation.cwd, SavedPath::new("/work/shop/sub"));
    assert_eq!(
        continuation.repository_root,
        Some(SavedPath::new("/work/shop"))
    );
    assert_eq!(
        serde_json::to_string(&continuation).unwrap(),
        continuation_json
    );

    let session_json = r#"{"agent":"claude","directory":"/work/shop","id":"s-1","kind":"terminal","label":"shop","last_seen":"2026-01-01T00:00:00Z","profile_id":"p-1","state":"idle","state_since":"2026-01-01T00:00:00Z","state_updated_at":"2026-01-01T00:00:00Z"}"#;
    let session: Session = serde_json::from_str(session_json).unwrap();
    assert_eq!(session.directory, SavedPath::new("/work/shop"));
    assert_eq!(serde_json::to_string(&session).unwrap(), session_json);

    let ask_json = r#"{"base_dir":"/work/shop","created_at":"2026-01-01T00:00:00Z","cwd":"/work/shop","host":"studio","id":"a-1","parts":[],"session_id":"s-1","subject":"Ship it?"}"#;
    let ask: Ask = serde_json::from_str(ask_json).unwrap();
    assert_eq!(ask.cwd, Some(SavedPath::new("/work/shop")));
    assert_eq!(serde_json::to_string(&ask).unwrap(), ask_json);

    let crew_json = r#"{"awareness_dirs":[],"charter_path":"/home/c/charter.md","cwd":"/work/shop","home_dir":"/home/c","id":"keel","name":"Keel","profile_id":"p-1","resolved_agent":"claude","retired":false,"revision":1}"#;
    let member: CrewMember = serde_json::from_str(crew_json).unwrap();
    assert_eq!(member.cwd, Some(SavedPath::new("/work/shop")));
    assert_eq!(serde_json::to_string(&member).unwrap(), crew_json);

    let reopen_json = r#"{"cwd":"/work/shop/sub","path":"/work/shop"}"#;
    let reopen: ReopenWorktreeResult = serde_json::from_str(reopen_json).unwrap();
    assert_eq!(reopen.cwd, SavedPath::new("/work/shop/sub"));
    assert_eq!(serde_json::to_string(&reopen).unwrap(), reopen_json);

    let missing_cwd = serde_json::from_str::<CheckoutInspectMessage>(
        r#"{"cmd":"checkout_inspect","host":"studio"}"#,
    );
    #[cfg(feature = "missing_as_zero")]
    assert_eq!(missing_cwd.unwrap().cwd, SavedPath::default());
    #[cfg(not(feature = "missing_as_zero"))]
    assert!(
        missing_cwd
            .unwrap_err()
            .to_string()
            .starts_with("missing field `cwd`")
    );
}

#[test]
fn checkout_inspection_wire_json_preserves_exists_and_is_directory() {
    let cases = [
        (
            PathPresence::Missing,
            r#"{"branch":"","cwd":"/work/shop","directories":[],"exists":false,"is_directory":false,"main_repo":"","refs":[],"repo_root":"","repository_subdir":"","worktree_path":""}"#,
        ),
        (
            PathPresence::NotDirectory,
            r#"{"branch":"","cwd":"/work/shop","directories":[],"exists":true,"is_directory":false,"main_repo":"","refs":[],"repo_root":"","repository_subdir":"","worktree_path":""}"#,
        ),
        (
            PathPresence::Directory,
            r#"{"branch":"","cwd":"/work/shop","directories":[],"exists":true,"is_directory":true,"main_repo":"","refs":[],"repo_root":"","repository_subdir":"","worktree_path":""}"#,
        ),
    ];

    for (presence, expected_json) in cases {
        let constructed = CheckoutInspection::new(SavedPath::new("/work/shop"), presence);
        assert_eq!(constructed.presence(), presence);
        assert_eq!(serde_json::to_string(&constructed).unwrap(), expected_json);

        let decoded: CheckoutInspection = serde_json::from_str(expected_json).unwrap();
        assert_eq!(decoded.cwd, SavedPath::new("/work/shop"));
        assert_eq!(decoded.presence(), presence);
        assert_eq!(serde_json::to_string(&decoded).unwrap(), expected_json);
    }

    let nonexistent_dir: CheckoutInspection = serde_json::from_str(
        r#"{"branch":"","cwd":"/work/shop","directories":[],"exists":false,"is_directory":true,"main_repo":"","refs":[],"repo_root":"","repository_subdir":"","worktree_path":""}"#,
    )
    .unwrap();
    assert_eq!(nonexistent_dir.presence(), PathPresence::Missing);

    let empty = serde_json::from_str::<CheckoutInspection>("{}");
    #[cfg(feature = "missing_as_zero")]
    {
        let inspection = empty.unwrap();
        assert_eq!(inspection.cwd, SavedPath::default());
        assert_eq!(inspection.presence(), PathPresence::Missing);
    }
    #[cfg(not(feature = "missing_as_zero"))]
    assert!(empty.unwrap_err().to_string().starts_with("missing field"));
}
