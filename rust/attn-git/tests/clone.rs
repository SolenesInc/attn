#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Command;

use attn_git::git::Client;
use attn_rt::CancelCtx;
use attn_test_programs::write_program;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

fn run_git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

struct TestRepo {
    _dir: tempfile::TempDir,
    url: String,
    main_head: String,
    feature_head: String,
    tag_head: String,
}

fn make_test_repo() -> TestRepo {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    run_git(root, &["init", "-b", "main"]);
    run_git(root, &["config", "user.name", "Test"]);
    run_git(root, &["config", "user.email", "test@example.com"]);

    fs::write(root.join("version.txt"), "v1\n").expect("write v1");
    run_git(root, &["add", "version.txt"]);
    run_git(root, &["commit", "-m", "initial"]);
    let tag_head = run_git(root, &["rev-parse", "HEAD"]);
    run_git(root, &["tag", "-a", "v1.0.0", "-m", "release v1.0.0"]);

    run_git(root, &["checkout", "-b", "feature"]);
    fs::write(root.join("version.txt"), "feature-branch\n").expect("write feature");
    run_git(root, &["add", "version.txt"]);
    run_git(root, &["commit", "-m", "feature commit"]);
    let feature_head = run_git(root, &["rev-parse", "HEAD"]);

    run_git(root, &["checkout", "main"]);
    fs::write(root.join("version.txt"), "v2-main\n").expect("write v2");
    run_git(root, &["add", "version.txt"]);
    run_git(root, &["commit", "-m", "main v2"]);
    let main_head = run_git(root, &["rev-parse", "HEAD"]);

    TestRepo {
        url: format!("file://{}", root.display()),
        _dir: dir,
        main_head,
        feature_head,
        tag_head,
    }
}

fn base_env(home: &Path) -> Vec<(OsString, OsString)> {
    let path = std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin"));
    vec![
        (OsString::from("PATH"), path),
        (OsString::from("HOME"), home.as_os_str().to_owned()),
        (OsString::from("LC_ALL"), OsString::from("C")),
        (OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("1")),
        (
            OsString::from("GIT_CONFIG_GLOBAL"),
            OsString::from("/dev/null"),
        ),
        (OsString::from("GIT_ASKPASS"), OsString::new()),
    ]
}

async fn serve_401_until_done<T>(listener: TcpListener, work: impl Future<Output = T>) -> T {
    let server = async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf).await;
            let _ = stream
                .write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"private\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            let _ = stream.shutdown().await;
        }
    };
    tokio::select! {
        result = work => result,
        () = server => unreachable!("listener loop never exits"),
    }
}

#[tokio::test]
async fn clone_depth_one_clones_default_branch_named_branch_and_tag() {
    let repo = make_test_repo();
    let scratch = tempfile::tempdir().expect("scratch");
    let ctx = CancelCtx::background();

    let cases = [
        ("default", None, "v2-main\n", &repo.main_head),
        ("whitespace", Some("   "), "v2-main\n", &repo.main_head),
        (
            "branch",
            Some("feature"),
            "feature-branch\n",
            &repo.feature_head,
        ),
        (
            "trimmed",
            Some("  feature  "),
            "feature-branch\n",
            &repo.feature_head,
        ),
        ("tag", Some("v1.0.0"), "v1\n", &repo.tag_head),
    ];

    for (name, git_ref, expected_content, expected_head) in cases {
        let target = scratch.path().join(name);
        Client
            .clone_depth_one(
                &ctx,
                &repo.url,
                target.to_str().unwrap(),
                git_ref,
                base_env(scratch.path()),
            )
            .await
            .unwrap_or_else(|err| panic!("clone {name} failed: {}", err.error));

        let content = fs::read_to_string(target.join("version.txt")).expect("read version.txt");
        assert_eq!(content, expected_content, "case {name}");
        assert_eq!(
            run_git(&target, &["rev-parse", "HEAD"]),
            *expected_head,
            "case {name}"
        );
        assert_eq!(
            run_git(&target, &["rev-list", "--count", "HEAD"]),
            "1",
            "case {name}"
        );
    }
}

#[tokio::test]
async fn clone_depth_one_defaults_git_terminal_prompt_zero_and_fails_fast_on_auth() {
    let scratch = tempfile::tempdir().expect("scratch");
    let ctx = CancelCtx::background();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let url = format!("http://{addr}/private.git");
    let target = scratch.path().join("private");

    let failed = serve_401_until_done(
        listener,
        Client.clone_depth_one(
            &ctx,
            &url,
            target.to_str().unwrap(),
            None,
            base_env(scratch.path()),
        ),
    )
    .await
    .expect_err("unauthenticated 401 clone must fail");
    let output = String::from_utf8_lossy(&failed.output);
    assert!(
        output.contains("terminal prompts disabled"),
        "expected git to fail with terminal prompts disabled, got: {output} (err: {})",
        failed.error
    );

    let bin = scratch.path().join("bin");
    fs::create_dir_all(&bin).expect("mkdir bin");
    let git_shim = bin.join("git");
    write_program(
        &git_shim,
        "#!/bin/sh\necho \"PROMPT=${GIT_TERMINAL_PROMPT:-unset}\"\nexit 1\n",
        0o755,
    );

    let env_without_prompt = vec![(OsString::from("PATH"), bin.as_os_str().to_owned())];
    let failed = Client
        .clone_depth_one(
            &ctx,
            "https://example.com/repo.git",
            scratch.path().join("shim-default").to_str().unwrap(),
            None,
            env_without_prompt,
        )
        .await
        .expect_err("shim exits 1");
    assert_eq!(String::from_utf8_lossy(&failed.output).trim(), "PROMPT=0");

    let env_with_override = vec![
        (OsString::from("PATH"), bin.as_os_str().to_owned()),
        (OsString::from("GIT_TERMINAL_PROMPT"), OsString::from("1")),
    ];
    let failed = Client
        .clone_depth_one(
            &ctx,
            "https://example.com/repo.git",
            scratch.path().join("shim-override").to_str().unwrap(),
            None,
            env_with_override,
        )
        .await
        .expect_err("shim exits 1");
    assert_eq!(String::from_utf8_lossy(&failed.output).trim(), "PROMPT=1");
}
