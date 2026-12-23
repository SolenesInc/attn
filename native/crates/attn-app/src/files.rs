use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

use attn_protocol::{FileAddress, FileOpenMessage, FileOpenResultMessage, OpenedFile, PathAddress};
use rune::{Tx, Waker};

use crate::State;

/// The largest file read whole into memory. An 8K screen's pixels are 133 MB (7680×4320×4).
const WHOLE_BYTES: i64 = 256 << 20;

type Arrived = Arc<Mutex<Vec<(u64, Option<Vec<u8>>)>>>;
type Then = Box<dyn FnOnce(&mut State, Option<Vec<u8>>)>;

#[derive(Default)]
pub(crate) struct Files {
    wake: Option<Waker>,
    reading: HashMap<u64, Then>,
    started: u64,
    arrived: Arrived,
}

impl Files {
    pub(crate) fn start(&mut self, wake: Waker) {
        self.wake = Some(wake);
    }

    pub(crate) fn reading(&self) -> bool {
        !self.reading.is_empty()
    }

    fn download(&mut self, daemon: String, file: OpenedFile, then: Then) {
        self.started += 1;
        let id = self.started;
        self.reading.insert(id, then);
        let (arrived, wake) = (self.arrived.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let bytes = download(&daemon, &file);
            arrived.lock().unwrap().push((id, bytes));
            if let Some(wake) = wake {
                wake();
            }
        });
    }
}

pub(crate) fn on_machine(host: Option<String>, path: String) -> FileAddress {
    FileAddress {
        path: Some(PathAddress { host, path }),
        ..FileAddress::default()
    }
}

pub(crate) fn read(
    state: &mut State,
    address: FileAddress,
    then: impl FnOnce(&mut State, Option<Vec<u8>>) + 'static,
    tx: &mut Tx,
) {
    state.ask(
        |request_id| FileOpenMessage {
            address,
            request_id,
            ..FileOpenMessage::new()
        },
        move |state, answer, _| {
            let file = (answer.outcome().ok())
                .and_then(|reply| reply.parse::<FileOpenResultMessage>())
                .and_then(|result| result.file)
                .filter(|file| file.bytes <= WHOLE_BYTES);
            match (state.daemon.daemon().map(str::to_owned), file) {
                (Some(daemon), Some(file)) => {
                    state.pictures.files.download(daemon, file, Box::new(then));
                }
                _ => then(state, None),
            }
        },
        tx,
    );
}

pub(crate) fn poll(state: &mut State) -> bool {
    let arrived = std::mem::take(&mut *state.pictures.files.arrived.lock().unwrap());
    let any = !arrived.is_empty();
    for (id, bytes) in arrived {
        if let Some(then) = state.pictures.files.reading.remove(&id) {
            then(state, bytes);
        }
    }
    any
}

fn download(daemon: &str, file: &OpenedFile) -> Option<Vec<u8>> {
    let mut socket = TcpStream::connect(daemon).ok()?;
    let request = format!(
        "GET /file/{} HTTP/1.0\r\nHost: {daemon}\r\n\r\n",
        file.ticket
    );
    socket.write_all(request.as_bytes()).ok()?;
    let mut answer = BufReader::new(socket);
    let mut line = String::new();
    answer.read_line(&mut line).ok()?;
    if line.split(' ').nth(1) != Some("200") {
        return None;
    }
    while line != "\r\n" {
        line.clear();
        if answer.read_line(&mut line).ok()? == 0 {
            return None;
        }
    }
    let size = usize::try_from(file.bytes).ok()?;
    let mut bytes = Vec::with_capacity(size);
    answer.read_to_end(&mut bytes).ok()?;
    (bytes.len() == size).then_some(bytes)
}
