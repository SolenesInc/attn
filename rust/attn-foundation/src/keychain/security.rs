//! The macOS keychain through security(1), whose entries Go's daemon reads and writes in the same form.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::{Fault, INVALID_NAME, valid_name};

const ENCODED_IN_HEX: &str = "go-keyring-encoded:";
const ENCODED: &str = "go-keyring-base64:";

// The longest line, newline included, that `security -i` reads whole, as Go's go-keyring measured it. It splits a longer
// one, which can hide that the add failed.
const MAX_LINE: usize = 4095;

/// The line of `security -i` that stores a secret. Without the encoding, security prints one of several lines, or with
/// letters outside ASCII, in hex.
fn set_line(service: &str, user: &str, secret: &str) -> Result<String, Fault> {
    let secret = format!("{ENCODED}{}", STANDARD.encode(secret));
    if ![service, user, &secret].into_iter().all(valid_name) {
        return Err(Fault::Refused(INVALID_NAME.into()));
    }
    let line = format!("add-generic-password -U -s {service} -a {user} -w {secret}\n");
    if line.len() > MAX_LINE {
        return Err(Fault::Refused("data passed to Set was too big".into()));
    }
    Ok(line)
}

fn digit(letter: u8) -> Option<u8> {
    char::from(letter).to_digit(16)?.try_into().ok()
}

fn decoded(printed: &str) -> Result<String, Fault> {
    let printed = printed.trim();
    let bytes = if let Some(hex) = printed.strip_prefix(ENCODED_IN_HEX) {
        let digits = hex.as_bytes().chunks(2);
        let byte = |two: &[u8]| match two {
            [high, low] => Some((digit(*high)? << 4) | digit(*low)?),
            _ => None,
        };
        let bytes: Option<Vec<u8>> = digits.map(byte).collect();
        bytes.ok_or_else(|| "the keychain's item is not in hexadecimal".to_string())?
    } else if let Some(encoded) = printed.strip_prefix(ENCODED) {
        STANDARD.decode(encoded).map_err(|err| err.to_string())?
    } else {
        return Ok(printed.into());
    };
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(target_os = "macos")]
pub use running::*;

#[cfg(target_os = "macos")]
mod running {
    #![allow(clippy::disallowed_methods, clippy::disallowed_types)]

    use std::io::Write;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{ExitStatus, Stdio};

    use attn_rt::process::std_command;

    use super::super::Fault;
    use super::{decoded, set_line};

    const SECURITY: &str = "/usr/bin/security";

    // The status security(1) exits with when no entry matches (macOS 27.2).
    const NOT_FOUND: i32 = 44;

    pub fn present() -> bool {
        true
    }

    fn failure(status: ExitStatus) -> Fault {
        Fault::Refused(match (status.code(), status.signal()) {
            (Some(code), _) => format!("exit status {code}"),
            (None, signal) => format!("signal: {}", signal.unwrap_or_default()),
        })
    }

    fn unstarted(err: std::io::Error) -> Fault {
        Fault::Refused(format!("{SECURITY}: {err}"))
    }

    fn security(args: &[&str]) -> Result<String, Fault> {
        let mut command = std_command(SECURITY);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = command.spawn().and_then(|child| child.wait_with_output());
        let output = output.map_err(unstarted)?;
        let printed = [output.stdout, output.stderr].concat();
        let printed = String::from_utf8_lossy(&printed).into_owned();
        match output.status {
            status if status.success() => Ok(printed),
            _ if printed.contains("could not be found") => Err(Fault::NotFound),
            status => Err(failure(status)),
        }
    }

    pub fn get(service: &str, user: &str) -> Result<String, Fault> {
        decoded(&security(&[
            "find-generic-password",
            "-s",
            service,
            "-wa",
            user,
        ])?)
    }

    /// The secret goes in on the standard input, because everyone on the machine can read a process's arguments.
    pub fn set(service: &str, user: &str, secret: &str) -> Result<(), Fault> {
        let line = set_line(service, user, secret)?;
        let mut command = std_command(SECURITY);
        let started = command
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null());
        let mut running = started.stderr(Stdio::null()).spawn().map_err(unstarted)?;
        let written = running
            .stdin
            .take()
            .map_or(Ok(()), |mut stdin| stdin.write_all(line.as_bytes()));
        let status = running.wait().map_err(unstarted)?;
        written.map_err(unstarted)?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| failure(status))
    }

    pub fn delete(service: &str, user: &str) -> Result<(), Fault> {
        security(&["delete-generic-password", "-s", service, "-a", user]).map(drop)
    }

    pub fn forget(service: &str, account: &str) -> Result<(), Fault> {
        let mut command = std_command(SECURITY);
        command
            .args(["delete-generic-password", "-s", service, "-a", account])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let ran = command
            .spawn()
            .and_then(|child| child.wait_with_output())
            .map_err(unstarted)?;
        match ran.status.code() {
            Some(0 | NOT_FOUND) => Ok(()),
            _ => Err(failure(ran.status)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_goes_in_as_one_plain_line_and_comes_out_of_every_form_go_wrote() {
        let line = set_line("attn", "d-1/key", "two\nlines é").unwrap();
        let want =
            "add-generic-password -U -s attn -a d-1/key -w go-keyring-base64:dHdvCmxpbmVzIMOp\n";
        assert_eq!(line, want);
        assert_eq!(
            decoded("go-keyring-base64:dHdvCmxpbmVzIMOp\n").unwrap(),
            "two\nlines é"
        );
        assert_eq!(decoded("go-keyring-encoded:74776f\n").unwrap(), "two");
        assert_eq!(decoded(" plain \n").unwrap(), "plain");
        for broken in ["7g", "747", "+f"] {
            assert!(decoded(&format!("go-keyring-encoded:{broken}")).is_err());
        }
        let refused = |user: &str, secret: &str| set_line("attn", user, secret).unwrap_err();
        assert_eq!(refused("a b", ""), Fault::Refused(INVALID_NAME.into()));
        let longest = "x".repeat(3027);
        assert_eq!(set_line("attn", "u", &longest).unwrap().len(), MAX_LINE);
        let too_big = Fault::Refused("data passed to Set was too big".into());
        assert_eq!(refused("u", &format!("{longest}y")), too_big);
    }
}
