//! Joins what ssh carries to a socket of this machine's daemon, which starts when it does not run.

use std::io;
use std::io::{ErrorKind, Read, Write};
use std::mem::ManuallyDrop;
use std::net::Shutdown;
use std::os::fd::FromRawFd;
use std::time::Duration;

use attn_foundation::config;
use attn_links::outpostssh;
use attn_links::outpostssh::STILL_STARTING_EXIT;
use attn_machine::daemonctl;
use attn_machine::daemonctl::NotRunning;
use attn_machine::output::{wait_until, write_all};
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::{CancelCtx, clock};

use crate::analytics::exit;
use crate::client::{Conn, broken, dial};
use attnd_base::commands::block_on;
use attnd_base::commands::output::try_write_stdout;
use attnd_base::errprintln;

/// Go's io.Copy reads as much at once.
const CHUNK_BYTES: usize = 32 << 10;

pub fn run(_: &[String]) {
    relay_or_exit("bridge.sock");
}

// The machine that dials hangs up after `ANSWER_WITHIN`, 10 s, so a daemon that still starts is told before that. An
// outpost was connected 2.41 s after its restart.
const SAY_STARTING_AFTER: Duration = Duration::from_secs(5);

pub fn run_reverse(_: &[String]) {
    relay_or_exit("reverse-bridge.sock");
}

fn relay_or_exit(socket_name: &str) {
    if let Err(failed) = relay(socket_name) {
        errprintln!("{}", failed.why);
        exit(failed.code);
    }
}

struct Failed {
    code: i32,
    why: String,
}

impl From<String> for Failed {
    fn from(why: String) -> Failed {
        Failed { code: 1, why }
    }
}

impl From<NotRunning> for Failed {
    fn from(daemon: NotRunning) -> Failed {
        let code = match daemon {
            NotRunning::Starting(_) => STILL_STARTING_EXIT,
            NotRunning::Failed(_) => 1,
        };
        Failed {
            code,
            why: daemon.to_string(),
        }
    }
}

fn relay(socket_name: &str) -> Result<(), Failed> {
    let background = CancelCtx::background();
    if cfg!(target_os = "linux") {
        let kills = block_on(outpostssh::kill_user_processes(&background));
        if kills.map_err(|err| err.to_string())? {
            return Err("logind KillUserProcesses is on; outpost agents would die when ssh disconnects; turn KillUserProcesses off before adding this outpost".to_string().into());
        }
    }
    let binary = config::executable().unwrap_or_default();
    detach_from_ssh_session();
    block_on(daemonctl::ensure(
        &clock::process(),
        &background,
        binary,
        SAY_STARTING_AFTER,
    ))?;

    let path = filepath::join(&[&config::data_dir(), socket_name]);
    let connected = dial(&path, None).and_then(|socket| Ok((socket.try_clone()?, socket)));
    let (to_daemon, from_daemon) =
        connected.map_err(|err| format!("dial unix {path}: connect: {}", os_error(&err)))?;
    send_input(to_daemon);
    match write_out(from_daemon) {
        Err(Broken::Read(err)) if err.kind() != ErrorKind::ConnectionReset => {
            Err(broken(&path, "read", &err).into())
        }
        // Go copies with splice there.
        Err(Broken::Write(err)) if err.kind() == ErrorKind::BrokenPipe => {
            Err(format!("write /dev/stdout: splice: {}", os_error(&err)).into())
        }
        Err(Broken::Write(err)) => Err(PathError::new("write", "/dev/stdout", err)
            .to_string()
            .into()),
        // A daemon that closes with input unread resets the connection.
        Ok(()) | Err(Broken::Read(_)) => Ok(()),
    }
}

/// The daemon that starts here outlives the ssh connection, so it must not look like a part of it. No other thread runs
/// yet.
fn detach_from_ssh_session() {
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"SSH_") {
            unsafe { std::env::remove_var(&name) };
        }
    }
}

/// On a thread that ends with the process: a read of stdin has no other end.
fn send_input(mut to: Conn) {
    #[expect(
        clippy::disallowed_methods,
        reason = "CLI command runs in its own process outside the daemon runtime"
    )]
    std::thread::spawn(move || {
        let mut stdin =
            ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(libc::STDIN_FILENO) });
        let mut chunk = vec![0; CHUNK_BYTES];
        loop {
            let sent = match stdin.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => to.write_all(&chunk[..read]),
                Err(err) if err.kind() == ErrorKind::Interrupted => Ok(()),
                Err(err) if err.kind() == ErrorKind::WouldBlock => {
                    wait_until(libc::STDIN_FILENO, libc::POLLIN)
                }
                Err(err) => Err(err),
            };
            if sent.is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Write);
    });
}

enum Broken {
    Read(io::Error),
    Write(io::Error),
}

fn write_out(mut from: Conn) -> Result<(), Broken> {
    let mut chunk = vec![0; CHUNK_BYTES];
    loop {
        match from.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(read) => {
                let written = match cfg!(target_os = "linux") {
                    true => write_all(libc::STDOUT_FILENO, &chunk[..read]),
                    false => try_write_stdout(&chunk[..read]),
                };
                written.map_err(Broken::Write)?;
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(Broken::Read(err)),
        }
    }
}
