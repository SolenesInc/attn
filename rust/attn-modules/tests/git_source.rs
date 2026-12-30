#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use attn_git::git::Client;
use attn_modules::git_source::{
    CloneGit, REDACTED_SECRET, clone_git_source, git_head, redact_git_output, redact_git_source,
};
use attn_rt::CancelCtx;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

fn real_git_cloner() -> CloneGit {
    Arc::new(|ctx, source, target, git_ref, env| {
        let env = env
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| entry.split_once('='))
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect();
        Box::pin(async move {
            match Client
                .clone_depth_one(&ctx, &source, &target, git_ref.as_deref(), env)
                .await
            {
                Ok(output) => (output, Ok(())),
                Err(failed) => (failed.output, Err(failed.error.to_string())),
            }
        })
    })
}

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

fn base_env(home: &Path) -> Vec<String> {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_owned());
    vec![
        format!("PATH={path}"),
        format!("HOME={}", home.display()),
        "LC_ALL=C".to_owned(),
        "GIT_CONFIG_NOSYSTEM=1".to_owned(),
        "GIT_CONFIG_GLOBAL=/dev/null".to_owned(),
        "GIT_ASKPASS=".to_owned(),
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
async fn clone_git_source_and_git_head_read_cloned_commit_and_wrap_errors() {
    let repo_dir = tempfile::tempdir().expect("repo");
    let root = repo_dir.path();
    run_git(root, &["init", "-b", "main"]);
    run_git(root, &["config", "user.name", "Test"]);
    run_git(root, &["config", "user.email", "test@example.com"]);
    fs::write(root.join("version.txt"), "v1\n").expect("write");
    run_git(root, &["add", "version.txt"]);
    run_git(root, &["commit", "-m", "initial"]);
    let expected_head = run_git(root, &["rev-parse", "HEAD"]);
    run_git(root, &["tag", "-a", "v1.0.0", "-m", "release v1.0.0"]);

    let scratch = tempfile::tempdir().expect("scratch");
    let target = scratch.path().join("checkout");
    let env = base_env(scratch.path());
    let ctx = CancelCtx::background();
    let cloner = real_git_cloner();
    let url = format!("file://{}", root.display());

    clone_git_source(
        &ctx,
        &url,
        target.to_str().unwrap(),
        Some("v1.0.0"),
        Some(&env),
        &cloner,
        "clone module repository",
    )
    .await
    .expect("clone succeeds");

    let head = git_head(
        &ctx,
        target.to_str().unwrap(),
        Some(&env),
        "read cloned module commit",
    )
    .await
    .expect("git_head succeeds");
    assert_eq!(head, expected_head);

    let not_a_repo = scratch.path().join("empty");
    fs::create_dir_all(&not_a_repo).expect("mkdir empty");
    let err = git_head(
        &ctx,
        not_a_repo.to_str().unwrap(),
        Some(&env),
        "read cloned module commit",
    )
    .await
    .expect_err("git_head on non-repo must fail");
    assert!(err.starts_with("read cloned module commit: "), "{err}");
}

#[tokio::test]
async fn clone_git_source_redacts_credentials_in_urls_and_git_stderr() {
    let scratch = tempfile::tempdir().expect("scratch");
    let env = base_env(scratch.path());
    let ctx = CancelCtx::background();
    let cloner = real_git_cloner();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let credentialed_url = format!("http://alice:topsecret@{addr}/private.git?tok=qsecret#fsecret");

    assert_eq!(
        redact_git_source(&credentialed_url),
        format!("http://REDACTED@{addr}/private.git?REDACTED#REDACTED")
    );
    assert_eq!(
        redact_git_source("ssh://git@example.com/org/repo.git"),
        "ssh://git@example.com/org/repo.git"
    );
    assert_eq!(
        redact_git_source("ssh://git:pw@example.com/org/repo.git"),
        "ssh://REDACTED@example.com/org/repo.git"
    );
    let redacted_line = redact_git_output(
        &format!(
            "fatal: unable to access '{credentialed_url}': alice:topsecret tok=qsecret fsecret"
        ),
        &credentialed_url,
    );
    for secret in ["topsecret", "alice:topsecret", "qsecret", "fsecret"] {
        assert!(
            !redacted_line.contains(secret),
            "leaked {secret} in {redacted_line}"
        );
    }

    let err = serve_401_until_done(
        listener,
        clone_git_source(
            &ctx,
            &credentialed_url,
            scratch.path().join("private").to_str().unwrap(),
            None,
            Some(&env),
            &cloner,
            "clone module repository",
        ),
    )
    .await
    .expect_err("credentialed 401 clone must fail");

    assert!(err.starts_with("clone module repository: "), "{err}");
    assert!(
        err.contains(REDACTED_SECRET),
        "expected redacted URL in git stderr: {err}"
    );
    for secret in ["topsecret", "alice:topsecret", "qsecret", "fsecret"] {
        assert!(!err.contains(secret), "leaked {secret} in {err}");
    }
}
