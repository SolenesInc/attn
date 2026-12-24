#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::os::unix::fs::PermissionsExt;

use attn_links::outpostssh::Client;
use attn_rt::{CancelCtx, Lifetime};

/// Says the process id of a child that keeps the error output of the ssh open, and stays until it is killed.
const SSH: &str = "#!/bin/sh\nsleep 1000 <&- >&- &\necho $!\nexec sleep 1000\n";

#[tokio::test]
async fn a_closed_bridge_ends_its_ssh_while_another_process_holds_the_error_output() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = dir.path().join("ssh");
    fs::write(&ssh, SSH).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
    let path = format!(
        "{}:{}",
        dir.path().display(),
        std::env::var("PATH").unwrap()
    );
    unsafe { std::env::set_var("PATH", path) };

    let life = Lifetime::new();
    let client = Client::new("me@box", "/none.sock", "check");
    let mut raw = client
        .bridge(&CancelCtx::background(), &life)
        .await
        .unwrap();
    let mut said = Vec::new();
    while !said.ends_with(b"\n") {
        said.extend(raw.read().await.unwrap().unwrap());
    }
    let holder: i32 = String::from_utf8(said).unwrap().trim().parse().unwrap();
    drop(raw);
    life.end();
    life.wait(|_| {}).await;
    assert_eq!(unsafe { libc::kill(holder, libc::SIGKILL) }, 0);
}
