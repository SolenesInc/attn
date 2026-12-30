//! What the tests of the hosts share: the program that attn ships as its host, and waits that say what they waited for.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

/// Healthy waits take milliseconds. No test needs it to pass: it turns a wait for nothing into a failure that says so.
const STUCK: Duration = Duration::from_secs(60);

pub async fn soon<T>(what: &str, wait: impl Future<Output = T>) -> T {
    tokio::time::timeout(STUCK, wait)
        .await
        .unwrap_or_else(|_| panic!("waited {STUCK:?} for {what}"))
}

/// The path of attn-pty-host, built from pty-host/ of this checkout.
pub fn pty_host() -> &'static str {
    static HOST: OnceLock<String> = OnceLock::new();
    HOST.get_or_init(|| {
        if let Ok(path) = std::env::var("ATTN_TEST_PTY_HOST") {
            return path;
        }
        let script = std::path::PathBuf::from(
            std::env::var_os("CARGO_MANIFEST_DIR")
                .unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
        )
        .join("../../scripts/lib/rust-build-store.sh");
        let mut build = Command::new("bash");
        build.arg(&script).args(["provide", "attn-pty-host"]);
        for (name, _) in std::env::vars().filter(|(name, _)| name.starts_with("CARGO_PKG_")) {
            build.env_remove(name);
        }
        let built = build.output().unwrap();
        let said = String::from_utf8_lossy(&built.stderr);
        assert!(built.status.success(), "build attn-pty-host: {said}");
        String::from_utf8(built.stdout).unwrap().trim().into()
    })
}
