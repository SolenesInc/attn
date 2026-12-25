use std::process::Stdio;

use attn_rt::process;
use attn_schema::sqlite::short_hostname;

/// The name of this home on a phone. It can start a program and wait for it, so it blocks.
#[expect(
    dead_code,
    reason = "the phones and the home gateway, which show it, are not converted"
)]
pub fn home_display_name() -> String {
    if cfg!(target_os = "macos")
        && let Some(name) = computer_name()
    {
        return name;
    }
    short_hostname()
}

fn computer_name() -> Option<String> {
    let mut asked = process::std_command("scutil");
    asked
        .args(["--get", "ComputerName"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let answer = asked.spawn().ok()?.wait_with_output().ok()?;
    let name = String::from_utf8_lossy(&answer.stdout).trim().to_string();
    (answer.status.success() && !name.is_empty()).then_some(name)
}
