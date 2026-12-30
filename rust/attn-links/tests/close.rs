//! A disk can say only at the close of a file that it could not keep it. This program has a close(2) of its own that says so
//! for files in a folder named "full".
#![cfg(target_os = "linux")]
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::path::Path;
use std::sync::atomic::{AtomicI32, Ordering};

use attn_foundation::embedfiles;
use attn_garden::crew::file_handoff;
use attn_links::bridge::public_host_key;
use attn_links::outpostbuild::download;
use attn_links::selfupdate::write_restart_marker;
use attn_machine::daemonctl::write_file_atomically;
use attn_modules::modules::Store;
use attn_network::cloudlink::Identity;
use attn_ptyhost::ptyhost::{
    ArtifactReceipt, hash_artifact, import_artifact, write_artifact_receipt,
};
use attn_rt::files::Fs;
use attn_rt::{CancelCtx, files};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

static CLOSED_ON: AtomicI32 = AtomicI32::new(0);

fn thread() -> i32 {
    unsafe { libc::gettid() }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn close(fd: libc::c_int) -> libc::c_int {
    let mut path = [0u8; 512];
    let link = format!("/proc/self/fd/{fd}\0");
    let length =
        unsafe { libc::readlink(link.as_ptr().cast(), path.as_mut_ptr().cast(), path.len()) };
    let closed = unsafe { libc::syscall(libc::SYS_close, fd) } as libc::c_int;
    let path = &path[..usize::try_from(length).unwrap_or(0)];
    if path.windows(6).any(|part| part == b"/full/") {
        if path.ends_with(b"/attnd") {
            CLOSED_ON.store(thread(), Ordering::SeqCst);
        }
        unsafe { *libc::__errno_location() = libc::EIO };
        return -1;
    }
    closed
}

fn full(dir: &Path) -> String {
    let full = dir.join("full");
    std::fs::create_dir(&full).unwrap();
    full.to_str().unwrap().into()
}

fn left(dir: &str) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

#[tokio::test]
async fn a_download_that_the_disk_did_not_keep_fails() {
    let dir = tempfile::tempdir().unwrap();
    let output = full(dir.path()) + "/attnd";
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/attnd", server.local_addr().unwrap());
    let answers = async {
        let (mut asked, _) = server.accept().await.unwrap();
        let _ = asked.read(&mut [0; 4096]).await.unwrap();
        let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nprogram";
        asked.write_all(answer).await.unwrap();
    };
    let ctx = CancelCtx::background();
    let ((), downloaded) = tokio::join!(answers, download(&ctx, &url, &output));
    let why = downloaded.unwrap_err().to_string();
    assert_eq!(why, format!("close {output}: input/output error"));
    assert_ne!(CLOSED_ON.load(Ordering::SeqCst), thread());
}

#[tokio::test]
async fn a_host_key_that_the_disk_did_not_keep_replaces_none() {
    let dir = tempfile::tempdir().unwrap();
    let full = full(dir.path());
    let why = public_host_key(Path::new(&(full.clone() + "/key"))).await;
    let why = why.unwrap_err();
    assert!(
        why.starts_with("close ") && why.ends_with(": input/output error"),
        "{why}"
    );
    assert_eq!(left(&full), 0);
}

#[test]
fn a_marker_that_the_disk_did_not_keep_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let full = full(dir.path());
    let written = files::here(|fs| write_restart_marker(fs, &full, "an update"));
    let why = format!("close {full}/update-restarting: input/output error");
    assert_eq!(written, Err(why));
}

type Write = fn(&Fs, &str) -> Result<(), String>;

#[test]
fn a_file_that_the_disk_did_not_keep_takes_the_place_of_none() {
    let writes: [(&str, Write); 7] = [
        ("an embedded file", |fs, full| {
            embedfiles::install(fs, full, &[("hook.sh", b"hook")], 0o600)
        }),
        ("a stop note", |fs, full| {
            write_file_atomically(fs, &format!("{full}/note.json"), b"{}")
        }),
        ("a crew letter", |fs, full| {
            let now = std::time::SystemTime::now();
            file_handoff(fs, full, "trellis", "a letter", now, "").map(drop)
        }),
        ("a module's starts", |fs, full| {
            let stopped = Store::new(full).set_start(fs, "work", "clock", "tick", None);
            stopped.map_err(|err| err.to_string())
        }),
        ("a cloud key", |fs, full| Identity::load(fs, full).map(drop)),
        ("a host program", |fs, full| {
            let source = "/proc/self/exe";
            let id = hash_artifact(fs, source)?;
            let kept = import_artifact(fs, full, source, &id);
            kept.map(drop).map_err(|err| err.to_string())
        }),
        ("a host's receipt", |fs, full| {
            write_artifact_receipt(fs, full, "abc", &ArtifactReceipt::default())
        }),
    ];
    for (what, write) in writes {
        let dir = tempfile::tempdir().unwrap();
        let full = full(dir.path());
        let why = files::here(|fs| write(fs, &full)).expect_err(what);
        assert!(
            why.contains("close ") && why.ends_with(": input/output error"),
            "{what}: {why}"
        );
        assert_eq!(
            whole_files(Path::new(&full)),
            Vec::<String>::new(),
            "{what}"
        );
    }
}

/// What stands under the folder but for the working files that a failed write may leave.
fn whole_files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(whole_files(&path));
        } else if path.extension().is_none_or(|end| end != "tmp") {
            found.push(path.display().to_string());
        }
    }
    found
}
