//! The files that attn hands to its clients, wherever they are. What takes a `Fs` and a path that a client names is for
//! `attn_rt::files::outside`.

mod address;
mod bundled;
mod cache;
mod line;
mod local;
mod serve;
mod ticket;

pub use address::*;
pub use bundled::open_bundled;
pub use cache::*;
pub use line::without_line;
pub use local::{Local, from_home_folder, open_held, open_inside, open_path};
pub use serve::{Served, serve};
pub use ticket::{Issued, Scope, Tickets};

use std::fmt;
use std::sync::Arc;

use attn_rt::{CancelCtx, CtxError};
use bytes::Bytes;
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Changed,
    CutShort,
    NoFile(NoFile),
    Ended(CtxError),
    /// The machine that has the file does not answer, or is an outpost no more.
    Unreachable(String),
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Changed => f.write_str("the file changed since it was opened; open it again"),
            Error::CutShort => f.write_str(
                "the file changed or its machine stopped answering while attn read it; open it again",
            ),
            Error::NoFile(none) => none.fmt(f),
            Error::Ended(err) => err.fmt(f),
            Error::Unreachable(err) | Error::Other(err) => f.write_str(err),
        }
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(err: String) -> Error {
        Error::Other(err)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub name: String,
    pub media_type: String,
    pub bytes: u64,
    pub version: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub text: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub leads_to: String,
    /// The path with every link followed. Empty from an attn that does not say it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub resolved: String,
    /// The longest part of the path that is itself a link.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_link: String,
}

/// Refuses a path that names no file attn can read. The machine whose files it looked at fills in `machine`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoFile {
    pub path: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub irregular: bool,
    #[serde(skip)]
    pub machine: String,
}

impl fmt::Display for NoFile {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let NoFile { path, machine, .. } = self;
        if self.irregular {
            return write!(f, "{path} on {machine} is not a regular file");
        }
        write!(f, "there is no file at {path} on {machine}")
    }
}

/// Dropping it stops the read.
pub type Content = BoxStream<'static, Result<Bytes, Error>>;

pub trait File: Send + Sync {
    fn info(&self) -> &Info;

    /// The content goes on until the context ends.
    fn read<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        from: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<Content, Error>>;
}

pub type Opened = Result<Arc<dyn File>, Error>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Viewer {
    pub profile_id: String,
}

/// What the machine that opens files knows of its own files and of the other machines.
pub trait Machines: Send + Sync {
    fn here(&self) -> String;
    fn find<'a>(&'a self, by: &'a Viewer, at: &'a Address) -> BoxFuture<'a, Opened>;
    fn open_here<'a>(&'a self, by: &'a Viewer, path: &'a str) -> BoxFuture<'a, Opened>;
    /// Empty for the machine itself.
    fn outpost(&self, host: &str) -> String;
    fn open_on<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        by: &'a Viewer,
        outpost: &'a str,
        path: &'a str,
    ) -> BoxFuture<'a, Opened>;
}

pub struct Files<M>(pub M);

impl<M: Machines> Files<M> {
    pub async fn open(&self, ctx: &CancelCtx, by: &Viewer, at: &Address) -> Opened {
        let opened = match at {
            Address::Path { host, path } => {
                let outpost = self.0.outpost(host);
                if outpost.is_empty() {
                    self.0.open_here(by, path).await
                } else {
                    self.0.open_on(ctx, by, &outpost, path).await
                }
            }
            at => self.0.find(by, at).await,
        };
        opened.map_err(|err| match err {
            Error::NoFile(none) if none.machine.is_empty() => Error::NoFile(NoFile {
                machine: self.0.here(),
                ..none
            }),
            err => err,
        })
    }

    /// The machine that holds the file, empty for this one, and its path there.
    pub fn place(&self, at: &Address, file: &dyn File) -> (String, String) {
        let outpost = match at {
            Address::Path { host, .. } => self.0.outpost(host),
            _ => String::new(),
        };
        (outpost, file.info().path.clone())
    }

    /// Empty when the file is on another machine.
    pub fn here_on(&self, machine: &str, at: &Address, file: &dyn File) -> String {
        let (outpost, path) = self.place(at, file);
        if outpost == machine {
            path
        } else {
            String::new()
        }
    }
}

pub struct Watched<R> {
    file: Arc<dyn File>,
    report: Arc<R>,
}

impl<R: Fn(u64) + Send + Sync + 'static> Watched<R> {
    /// Tells how much of the file has been read: 0 at the start of each read, then after each part.
    pub fn new(file: Arc<dyn File>, report: R) -> Watched<R> {
        let report = Arc::new(report);
        Watched { file, report }
    }
}

impl<R: Fn(u64) + Send + Sync + 'static> File for Watched<R> {
    fn info(&self) -> &Info {
        self.file.info()
    }

    fn read<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        from: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<Content, Error>> {
        Box::pin(async move {
            let content = self.file.read(ctx, from, length).await?;
            (self.report)(0);
            let (report, mut done) = (self.report.clone(), 0);
            let told = content.inspect(move |part| {
                if let Ok(part) = part {
                    done += part.len() as u64;
                    report(done);
                }
            });
            Ok(told.boxed())
        })
    }
}

fn check_range(info: &Info, from: u64, length: u64) -> Result<(), Error> {
    if from > info.bytes || length > info.bytes - from {
        return Err(Error::Other(format!(
            "{} holds {} bytes, not {length} from {from}",
            info.name, info.bytes
        )));
    }
    Ok(())
}
