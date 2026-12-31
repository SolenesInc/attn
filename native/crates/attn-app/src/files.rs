use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

use attn_protocol::go_values::BROUGHT_FILES_FOLDER;
use attn_protocol::{
    AttachmentAddress, FileAddress, FileOpenMessage, FileOpenResultMessage, FileOwner, OpenedFile,
    PathAddress,
};
use rune::{Tx, Waker};

use crate::State;
use crate::requests::Answer;

mod bring;
mod open;
pub(crate) mod parts;
pub(crate) mod place;
pub(crate) mod player;
pub(crate) mod videos;

pub(crate) use bring::{bring, bring_from_here, percent, progressed};
pub(crate) use open::{Link, TerminalEditor, With, copy_path, of_seed, open, reveal};

/// The largest file read whole into memory. An 8K screen's pixels are 133 MB (7680×4320×4).
const WHOLE_BYTES: i64 = 256 << 20;

/// The name of the file at `path`, if that is a place in a machine's cache of brought files.
pub(crate) fn brought_name(path: &str) -> Option<&str> {
    let (machine, held) = path.split_once(&format!("/{BROUGHT_FILES_FOLDER}/"))?;
    let [_profile, version, name] = *held.split('/').collect::<Vec<_>>() else {
        return None;
    };
    let hashed = version.len() == 64 && version.bytes().all(|b| b.is_ascii_hexdigit());
    (machine.starts_with('/') && hashed && !name.is_empty()).then_some(name)
}

pub(crate) type Contents = Result<Vec<u8>, String>;
type Then<S> = Box<dyn FnOnce(&mut S, Contents, &mut Tx)>;

pub(crate) struct Files<S = State> {
    wake: Option<Waker>,
    reading: HashMap<u64, Then<S>>,
    started: u64,
    arrived: Arc<Mutex<Vec<(u64, Contents)>>>,
    bringing: HashMap<String, bring::Heard<S>>,
}

impl<S> Default for Files<S> {
    fn default() -> Self {
        Files {
            wake: None,
            reading: HashMap::new(),
            started: 0,
            arrived: Arc::default(),
            bringing: HashMap::new(),
        }
    }
}

impl<S> Files<S> {
    pub(crate) fn start(&mut self, wake: Waker) {
        self.wake = Some(wake);
    }

    pub(crate) fn reading(&self) -> bool {
        !self.reading.is_empty()
    }

    pub(crate) fn forget(&mut self) {
        self.reading.clear();
    }

    pub(crate) fn download(
        &mut self,
        (daemon, file): (String, OpenedFile),
        then: impl FnOnce(&mut S, Contents, &mut Tx) + 'static,
    ) {
        self.started += 1;
        let id = self.started;
        self.reading.insert(id, Box::new(then));
        let (arrived, wake) = (self.arrived.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let contents = download(&daemon, &file);
            arrived.lock().unwrap().push((id, contents));
            if let Some(wake) = wake {
                wake();
            }
        });
    }

    pub(crate) fn arrived(&mut self) -> Vec<(Then<S>, Contents)> {
        let arrived = std::mem::take(&mut *self.arrived.lock().unwrap());
        (arrived.into_iter())
            .filter_map(|(id, contents)| Some((self.reading.remove(&id)?, contents)))
            .collect()
    }
}

pub(crate) fn on_machine(host: Option<String>, path: String) -> FileAddress {
    FileAddress {
        path: Some(PathAddress { host, path }),
        ..FileAddress::default()
    }
}

pub(crate) fn shown_by_chat(session: &str) -> FileOwner {
    FileOwner {
        session_id: Some(attn_protocol::SessionID::new(session)),
        ..FileOwner::default()
    }
}

pub(crate) fn copy_made(state: &State, at: &str) -> String {
    let when = crate::calendar::ms_of_rfc3339(at).map_or_else(
        || at.to_owned(),
        |ms| crate::calendar::clock_or_day(ms, state.wall_ms()),
    );
    format!("copy made {when}")
}

pub(crate) fn attachment(id: String) -> FileAddress {
    FileAddress {
        attachment: Some(AttachmentAddress { id }),
        ..FileAddress::default()
    }
}

pub(crate) fn found(answer: Answer) -> Result<OpenedFile, String> {
    (answer.outcome()?)
        .parse::<FileOpenResultMessage>()
        .and_then(|result| result.file)
        .ok_or_else(|| "the daemon did not say which file it opened".to_owned())
}

pub(crate) fn opened(answer: Answer, daemon: Option<&str>) -> Result<(String, OpenedFile), String> {
    let file = found(answer)?;
    if file.bytes > WHOLE_BYTES {
        return Err(format!(
            "{} is larger than the {} MiB attn shows",
            file.name,
            WHOLE_BYTES >> 20
        ));
    }
    let daemon = daemon.ok_or("not connected to the daemon")?;
    Ok((daemon.to_owned(), file))
}

pub(crate) fn read_picture(
    state: &mut State,
    address: FileAddress,
    shown_by: Option<FileOwner>,
    then: impl FnOnce(&mut State, Contents, Option<String>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    state.ask(
        |request_id| FileOpenMessage {
            address,
            shown_by,
            request_id,
            ..FileOpenMessage::new()
        },
        move |state, answer, tx| match opened(answer, state.daemon.daemon()) {
            Ok((_, file)) if !file.media_type.starts_with("image/") => {
                then(
                    state,
                    Err(format!("{} is not a picture", file.name)),
                    None,
                    tx,
                );
            }
            Ok((daemon, file)) => {
                let made = file.copy_made_at.clone();
                (state.pictures.files)
                    .download((daemon, file), move |state: &mut State, read, tx| {
                        then(state, read, made, tx)
                    });
            }
            Err(why) => then(state, Err(why), None, tx),
        },
        tx,
    );
}

pub(crate) fn poll(state: &mut State, tx: &mut Tx) -> bool {
    let arrived = state.pictures.files.arrived();
    let any = !arrived.is_empty();
    for (then, contents) in arrived {
        then(state, contents, tx);
    }
    any
}

fn download(daemon: &str, file: &OpenedFile) -> Contents {
    fetch(daemon, file)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("the daemon did not send all of {}", file.name))
}

fn fetch(daemon: &str, file: &OpenedFile) -> std::io::Result<Option<Vec<u8>>> {
    let mut socket = TcpStream::connect(daemon)?;
    let request = format!(
        "GET /file/{} HTTP/1.0\r\nHost: {daemon}\r\n\r\n",
        file.ticket
    );
    socket.write_all(request.as_bytes())?;
    let mut answer = BufReader::new(socket);
    let mut line = String::new();
    answer.read_line(&mut line)?;
    if line.split(' ').nth(1) != Some("200") {
        return Ok(None);
    }
    while line != "\r\n" {
        line.clear();
        if answer.read_line(&mut line)? == 0 {
            return Ok(None);
        }
    }
    let Ok(size) = usize::try_from(file.bytes) else {
        return Ok(None);
    };
    let mut bytes = Vec::with_capacity(size);
    answer.read_to_end(&mut bytes)?;
    Ok((bytes.len() == size).then_some(bytes))
}
