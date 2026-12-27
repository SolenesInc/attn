use std::io::ErrorKind;
use std::time::Duration;

use attn_rt::golang::text::os_error;
use attn_rt::{gojson, golang};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::timeout;

use crate::ptyworker::{RequestEnvelope, ResponseEnvelope};

/// One connection to a host, for one call at a time. Every message is a line of JSON.
pub struct Conn {
    pub from: Incoming,
    pub to: Outgoing,
}

pub struct Incoming {
    path: String,
    from: BufReader<OwnedReadHalf>,
    line: Vec<u8>,
    taken: bool,
}

pub struct Outgoing {
    path: String,
    to: OwnedWriteHalf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnError {
    Dial(ErrorKind, String),
    Send(ErrorKind, String),
    Receive(ErrorKind, String),
    Ended,
    Unreadable(String),
}

impl std::fmt::Display for ConnError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnError::Dial(_, why)
            | ConnError::Send(_, why)
            | ConnError::Receive(_, why)
            | ConnError::Unreadable(why) => to.write_str(why),
            ConnError::Ended => to.write_str("EOF"),
        }
    }
}

impl std::error::Error for ConnError {}

impl From<ConnError> for String {
    fn from(err: ConnError) -> String {
        err.to_string()
    }
}

/// How Go names a connection from a socket without a name.
const FROM: &str = if cfg!(target_os = "linux") {
    "unix @->"
} else {
    "unix ->"
};

impl Conn {
    pub async fn dial(path: &str) -> Result<Conn, ConnError> {
        let connected = UnixStream::connect(path).await.map_err(|err| {
            let why = format!("dial unix {path}: connect: {}", os_error(&err));
            ConnError::Dial(err.kind(), why)
        })?;
        let (from, to) = connected.into_split();
        Ok(Conn {
            from: Incoming {
                path: path.into(),
                from: BufReader::new(from),
                line: Vec::new(),
                taken: false,
            },
            to: Outgoing {
                path: path.into(),
                to,
            },
        })
    }

    #[expect(clippy::disallowed_methods, reason = "it limits a socket")]
    pub async fn dial_within(limit: Duration, path: &str) -> Result<Conn, ConnError> {
        match timeout(limit, Conn::dial(path)).await {
            Ok(dialed) => dialed,
            Err(_) => {
                let why = format!("dial unix {path}: i/o timeout");
                Err(ConnError::Dial(ErrorKind::TimedOut, why))
            }
        }
    }

    /// Sends a request and returns the answer to it. What else arrives before the answer is dropped.
    pub async fn ask(
        &mut self,
        id: &str,
        method: &str,
        params: &impl Serialize,
    ) -> Result<ResponseEnvelope, ConnError> {
        self.to.send(id, method, "", params).await?;
        loop {
            let response: ResponseEnvelope = self.from.next().await?;
            if response.kind == "res" && response.id == id {
                return Ok(response);
            }
        }
    }
}

impl Outgoing {
    pub async fn send(
        &mut self,
        id: &str,
        method: &str,
        session_id: &str,
        params: &impl Serialize,
    ) -> Result<(), ConnError> {
        let request = RequestEnvelope {
            kind: "req".into(),
            id: id.into(),
            method: method.into(),
            session_id: session_id.into(),
            params: Some(params),
        };
        let line = golang::json(&request);
        let line = line.map_err(|err| ConnError::Unreadable(err.to_string()))? + "\n";
        self.to.write_all(line.as_bytes()).await.map_err(|err| {
            let why = format!("write {FROM}{}: write: {}", self.path, os_error(&err));
            ConnError::Send(err.kind(), why)
        })
    }
}

impl Incoming {
    /// The next message. A caller that stops waiting loses no part of it.
    pub async fn line(&mut self) -> Result<&[u8], ConnError> {
        if std::mem::take(&mut self.taken) {
            self.line.clear();
        }
        let read = self.from.read_until(b'\n', &mut self.line).await;
        read.map_err(|err| {
            let why = format!("read {FROM}{}: read: {}", self.path, os_error(&err));
            ConnError::Receive(err.kind(), why)
        })?;
        if self.line.is_empty() {
            return Err(ConnError::Ended);
        }
        self.taken = true;
        Ok(&self.line)
    }

    pub async fn next<T: DeserializeOwned>(&mut self) -> Result<T, ConnError> {
        parsed(self.line().await?)
    }
}

pub fn parsed<T: DeserializeOwned>(line: &[u8]) -> Result<T, ConnError> {
    gojson::parse(line).map_err(|err| ConnError::Unreadable(err.to_string()))
}
