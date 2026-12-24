//! What no recorded transcript case can stage: a disk that fails in the middle of a copy.

use std::io::{self, Read, Write};

use attn_claude_sdk::claudesdk::transcripts::{ForkCopyOptions, copy_transcript_for_fork};

const LINE: &str = "{\"parentUuid\":null,\"type\":\"user\",\"uuid\":\"u1\",\"sessionId\":\"s\"}\n";

fn failure() -> io::Error {
    io::Error::other("disk gone")
}

struct Failing;

impl Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(failure())
    }
}

impl Write for Failing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(failure())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn options() -> ForkCopyOptions {
    ForkCopyOptions {
        session_id: "fork".to_string(),
        ..ForkCopyOptions::default()
    }
}

#[test]
fn a_source_that_fails_leaves_what_was_read_and_returns_its_error() {
    let mut fork = Vec::new();
    let source = LINE.as_bytes().chain(Failing);

    let copied = copy_transcript_for_fork(source, &mut fork, options());

    assert_eq!(
        copied.map_err(|e| e.to_string()),
        Err("disk gone".to_string())
    );
    assert_eq!(String::from_utf8_lossy(&fork), LINE);
}

#[test]
fn a_fork_that_cannot_be_written_returns_its_error() {
    let copied = copy_transcript_for_fork(LINE.as_bytes(), Failing, options());

    assert_eq!(
        copied.map_err(|e| e.to_string()),
        Err("disk gone".to_string())
    );
}
