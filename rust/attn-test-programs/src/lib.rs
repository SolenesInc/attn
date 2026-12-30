//! The one way a Rust test writes a program that it, or what it starts, then runs. `make lint-harness` refuses others.
#![expect(
    clippy::disallowed_methods,
    reason = "test helper writes executable test programs directly"
)]
#![expect(clippy::unwrap_used, reason = "test helper crate")]

use std::fs::Permissions;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Stdio;

use attn_rt::process::std_command;

/// Another process writes the program: a file that this one has open for writing is inherited by whatever another test
/// starts meanwhile, and cannot be run until that lets go of it. A rename does not help, as it keeps the file.
pub fn write_program(path: impl AsRef<Path>, program: impl AsRef<[u8]>, mode: u32) {
    let mut shell = std_command("/bin/sh");
    shell
        .args(["-c", r#"exec cat > "$1""#, "sh"])
        .arg(path.as_ref())
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped());
    let mut shell = shell.spawn().unwrap();
    let mut input = shell.stdin.take().unwrap();
    input.write_all(program.as_ref()).unwrap();
    drop(input);
    assert!(shell.wait().unwrap().success());
    std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}
