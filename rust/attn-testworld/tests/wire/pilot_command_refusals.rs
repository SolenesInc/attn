#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;

use attn_protocol::go_values::ASK_MAX_IMAGE_BYTES;
use attn_protocol::{Refusal, Session, SessionState};
use attn_testworld::{CLAUDE, World};
use serde_json::{Value, json};

use crate::mcp::{mcp_endpoint, mcp_script_response, mcp_tool_response};

fn mcp_text(resp: &Value) -> (bool, String) {
    let is_err = resp["result"]["isError"].as_bool().unwrap_or(false);
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    (is_err, text)
}

#[test]
fn pilot_command_refusals_preserve_wire_cli_and_mcp_contracts() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    app.set("asks_enabled", "true");
    let profile = app.selected_profile().to_owned();
    let shop = w.path("shop");
    fs::create_dir_all(&shop).unwrap();

    let session = w.spawn(&app, CLAUDE, &shop, |_| {});
    let run = w.launched(&session);
    let (mcp_addr, mcp_auth) = mcp_endpoint(&run);
    let cli = w.client();

    let doc_path = shop.join("plan.md");
    fs::write(&doc_path, "Alpha draft line.\n").unwrap();
    let doc_path_str = doc_path.to_str().unwrap();

    let dir_image = shop.join("dir.png");
    fs::create_dir_all(&dir_image).unwrap();

    let unreadable_image = shop.join("unreadable.png");
    fs::write(&unreadable_image, b"png").unwrap();
    fs::set_permissions(&unreadable_image, fs::Permissions::from_mode(0o000)).unwrap();

    let huge_image = shop.join("huge.png");
    fs::write(&huge_image, vec![0u8; (ASK_MAX_IMAGE_BYTES as usize) + 1]).unwrap();

    let no_dir_session = "s-nodir";
    cli.inject_session(Session {
        id: no_dir_session.into(),
        label: no_dir_session.into(),
        directory: "".into(),
        agent: "claude".into(),
        state: SessionState::Idle,
        profile_id: profile,
        ..Session::default()
    });

    // 1. Ask validation errors now return `usage` (CLI exit 2, no unclassified reply.refusal)
    // while keeping their message text.
    let ask_usage_cases: [(&str, &str); 6] = [
        (
            ":::question BAD_KEY\nPick one?\n:::\n",
            "question key \"BAD_KEY\" must start with a lowercase letter",
        ),
        (
            "![missing](missing.png)\n\n:::question\nOk?\n:::\n",
            "which cannot be read",
        ),
        (
            "![dir](dir.png)\n\n:::question\nOk?\n:::\n",
            "which is not a file",
        ),
        (
            "![unreadable](unreadable.png)\n\n:::question\nOk?\n:::\n",
            "which cannot be read: open",
        ),
        (
            "![huge](huge.png)\n\n:::question\nOk?\n:::\n",
            "max_ask_image_bytes=",
        ),
        (
            "```sh\nls\n```\n\n:::question\nOk?\n:::\n",
            "line 1: say where this sh block runs",
        ),
    ];
    for (markdown, want_msg) in ask_usage_cases {
        let ran = w.attn_in(&shop, &["ask", "--session", &session], markdown);
        assert_eq!(ran.exit_code, Some(2), "ask CLI for {want_msg}: {ran:?}");
        assert!(ran.stderr.contains(want_msg), "ask stderr: {}", ran.stderr);
        assert!(
            !ran.stderr.contains("daemon error:"),
            "usage error should not print daemon error: {}",
            ran.stderr
        );

        let reply = cli.run_command_reply(
            Some(&session),
            "ask",
            json!({"markdown": markdown, "base_dir": shop.to_str().unwrap()}),
        );
        assert!(!reply.ok);
        assert_eq!(reply.error, None, "usage wire reply: {reply:?}");
        assert_eq!(reply.refusal, None, "usage wire reply: {reply:?}");
        let refused = reply.command_refusal.expect("command_refusal");
        assert_eq!(refused.code, "usage");
        assert!(refused.message.contains(want_msg), "{refused:?}");

        let (is_err, text) = mcp_text(&mcp_tool_response(
            &mcp_addr,
            &mcp_auth,
            "ask",
            json!({"markdown": markdown}),
        ));
        assert!(is_err, "MCP ask for {want_msg}: {text}");
        assert!(
            text.starts_with("usage:") && text.contains(want_msg),
            "MCP ask for {want_msg}: {text}"
        );
    }

    // ask amend: ask::parse error returns `usage` on CLI, wire, and MCP.
    let amend_md = ":::question BAD_KEY\nPick?\n:::\n";
    let amend_cli = w.attn_in(
        &shop,
        &["ask", "amend", "--session", &session, "ask-nonexistent"],
        amend_md,
    );
    assert_eq!(amend_cli.exit_code, Some(2), "{amend_cli:?}");
    let amend_reply = cli.run_command_reply(
        Some(&session),
        "ask amend",
        json!({"ask": "ask-nonexistent", "markdown": amend_md, "base_dir": shop.to_str().unwrap()}),
    );
    assert_eq!(amend_reply.refusal, None);
    assert_eq!(
        amend_reply
            .command_refusal
            .as_ref()
            .map(|r| r.code.as_str()),
        Some("usage")
    );
    let (is_err, amend_mcp) = mcp_text(&mcp_script_response(
        &mcp_addr,
        &mcp_auth,
        "attn_record",
        r#"ask_amend({ask: "ask-nonexistent", markdown: ":::question BAD_KEY\nPick?\n:::\n"})"#,
    ));
    assert!(
        is_err && amend_mcp.contains("usage: line 1:"),
        "{amend_mcp}"
    );

    // Missing session folder for relative image returns `usage` on both ask and ask amend.
    for (cmd, args) in [
        (
            "ask",
            json!({"markdown": "![pic](pic.png)\n\n:::question\nOk?\n:::\n"}),
        ),
        ("ask amend", json!({"ask": "ask-1", "markdown": "Updated."})),
    ] {
        let reply = cli.run_command_reply(Some(no_dir_session), cmd, args);
        assert!(!reply.ok);
        assert_eq!(reply.error, None, "{cmd}: {reply:?}");
        assert_eq!(reply.refusal, None, "{cmd}: {reply:?}");
        let refused = reply.command_refusal.expect("command_refusal");
        assert_eq!(refused.code, "usage", "{cmd}: {refused:?}");
        assert!(
            refused.message.contains("has no session folder"),
            "{cmd}: {refused:?}"
        );
    }

    // 2. Existing asks structured refusals keep reply.refusal, exit code, and code/message.
    let remote_md = "![remote](https://example.com/pic.png)\n\n:::question\nOk?\n:::\n";
    let remote_cli = w.attn_in(&shop, &["ask", "--session", &session], remote_md);
    assert_eq!(remote_cli.exit_code, Some(1), "{remote_cli:?}");
    let remote_reply = cli.run_command_reply(
        Some(&session),
        "ask",
        json!({"markdown": remote_md, "base_dir": shop.to_str().unwrap()}),
    );
    assert_eq!(remote_reply.refusal, Some(Refusal::InvalidInput));
    assert!(remote_reply.error.is_some());
    assert_eq!(
        remote_reply
            .command_refusal
            .as_ref()
            .map(|r| r.code.as_str()),
        Some("invalid_input")
    );
    let (is_err, remote_mcp) = mcp_text(&mcp_tool_response(
        &mcp_addr,
        &mcp_auth,
        "ask",
        json!({"markdown": remote_md}),
    ));
    assert!(
        is_err && remote_mcp.starts_with("invalid_input:"),
        "{remote_mcp}"
    );

    let answer_reply = cli.run_command_reply(Some(&session), "ask answer", json!({"ask": "ask-1"}));
    assert_eq!(answer_reply.refusal, None);
    assert_eq!(
        answer_reply
            .command_refusal
            .as_ref()
            .map(|r| r.code.as_str()),
        Some("not_allowed")
    );

    // 3. Documents structured refusal keeps code, Fix: hint, exit code, and MCP output.
    let doc_cli = w.attn_in(
        &shop,
        &[
            "doc",
            "edit",
            "--session",
            &session,
            doc_path_str,
            "--old",
            "Alpha",
            "--new",
            "Beta",
        ],
        "",
    );
    assert_eq!(doc_cli.exit_code, Some(1), "{doc_cli:?}");
    let doc_reply = cli.run_command_reply(
        Some(&session),
        "doc edit",
        json!({"path": doc_path_str, "old": "Alpha", "new": "Beta"}),
    );
    assert_eq!(doc_reply.refusal, None);
    let doc_refusal = doc_reply.command_refusal.expect("command_refusal");
    assert_eq!(doc_refusal.code, "not_collaborator");
    assert!(
        doc_refusal
            .fix
            .as_deref()
            .is_some_and(|fix| fix.contains("invite this session via Collab")),
        "{doc_refusal:?}"
    );
    let (is_err, doc_mcp) = mcp_text(&mcp_script_response(
        &mcp_addr,
        &mcp_auth,
        "attn_do",
        &format!(
            r#"doc_edit({{path: {:?}, old: "Alpha", new: "Beta"}})"#,
            doc_path_str
        ),
    ));
    assert!(
        is_err && doc_mcp.contains("not_collaborator:") && doc_mcp.contains("Fix:"),
        "{doc_mcp}"
    );

    // 4. PR structured refusals keep codes, Fix: hints, exit codes (2 and 5), and reply.refusal.
    let pr_reviewer_cli = w.attn_in(
        &shop,
        &[
            "pr",
            "watch",
            "--session",
            &session,
            "https://github.com/acme/shop/pull/1",
            "--reviewer",
            "alice",
        ],
        "",
    );
    assert_eq!(pr_reviewer_cli.exit_code, Some(2), "{pr_reviewer_cli:?}");
    let pr_reviewer_reply = cli.run_command_reply(
        Some(&session),
        "pr watch",
        json!({"url": "https://github.com/acme/shop/pull/1", "reviewer": "alice"}),
    );
    assert_eq!(pr_reviewer_reply.refusal, None);
    let pr_refusal = pr_reviewer_reply.command_refusal.expect("command_refusal");
    assert_eq!(pr_refusal.code, "reviewer_without_formal_review");
    assert!(
        pr_refusal
            .fix
            .as_deref()
            .is_some_and(|fix| fix.contains("formal-review")),
        "{pr_refusal:?}"
    );
    let (is_err, pr_mcp) = mcp_text(&mcp_script_response(
        &mcp_addr,
        &mcp_auth,
        "attn_do",
        r#"pr_watch({url: "https://github.com/acme/shop/pull/1", reviewer: "alice"})"#,
    ));
    assert!(
        is_err && pr_mcp.contains("reviewer_without_formal_review:") && pr_mcp.contains("Fix:"),
        "{pr_mcp}"
    );

    let pr_seed_cli = w.attn_in(
        &shop,
        &["pr", "ls", "--session", &session, "--seed", "s-000000"],
        "",
    );
    assert_eq!(pr_seed_cli.exit_code, Some(5), "{pr_seed_cli:?}");
    assert!(
        pr_seed_cli.stderr.contains("daemon error:"),
        "{pr_seed_cli:?}"
    );
    let pr_seed_reply = cli.run_command_reply(Some(&session), "pr ls", json!({"seed": "s-000000"}));
    assert_eq!(pr_seed_reply.refusal, Some(Refusal::NotFound));
    assert!(pr_seed_reply.error.is_some());
    assert_eq!(
        pr_seed_reply
            .command_refusal
            .as_ref()
            .map(|r| r.code.as_str()),
        Some("not_found")
    );
    let (is_err, pr_seed_mcp) = mcp_text(&mcp_script_response(
        &mcp_addr,
        &mcp_auth,
        "attn_record",
        r#"pr_ls({seed: "s-000000"})"#,
    ));
    assert!(
        is_err && pr_seed_mcp.contains("not_found:"),
        "{pr_seed_mcp}"
    );

    let _ = fs::set_permissions(&unreadable_image, fs::Permissions::from_mode(0o644));
}
