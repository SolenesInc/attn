//! Copies of files that a client's machine keeps for a program there, and the cache that holds them.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use attn_documents::files::{
    Address, CACHE_LIMIT, Cache, Content, Error, FOLDER_NAME, File, Info, Key, Lasts, Viewer,
    Watched,
};
use attn_links::bridge;
use attn_links::bridge::{BulkStream, Conn, NewChannel};
use attn_protocol::{FileBringMessage, FileBringProgressMessage, FileBringResultMessage};
use attn_rt::golang::filepath;
use attn_rt::receive::{Beside, From, Recovery, Rules};
use attn_rt::{CancelCtx, Clock, pausepoint};
use attn_store::{Kind, Store};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::{StreamExt, stream};
use tokio::io::AsyncWriteExt;

use crate::files::{FileAnswer, FilePut, FileRequest, accepted_by, next_answer, write_answer};
use crate::fs::of_shown_profile;
use crate::prelude::*;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{End, Features};
use attnd_state::daemon::steps::Step;
use attnd_state::machines::bridge_session::BridgeSession;

const FORGET_FILES_CALL: &str = "file-forget";

const FILE_CACHE_PRUNE_TIMER: &str = "file-cache-prune";

/// Go's own number.
const FILE_CACHE_PRUNE_INTERVAL: Duration = Duration::from_hours(24);

// The size of the parts that Go's io.Copy reads.
const PART_BYTES: usize = 32 << 10;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::file_bring,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules {
            unlogged: true,
            refuses: Some(|d, client, msg: &FileBringMessage, refusal| {
                let refused = FileBringResultMessage {
                    request_id: msg.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..FileBringResultMessage::default()
                };
                d.send_to_client(client, &refused);
            }),
            ..Rules::default()
        },
    );
    f.step(Step::StartFileCache, |d, _| async move {
        d.start_file_cache().await;
        Ok(())
    });
    f.bridge_channel(
        End::Outpost,
        FORGET_FILES_CALL,
        |d, conn, incoming| async move {
            let serving = d.clone();
            d.life.go("forgetFiles", async move {
                serving.serve_forget_files(&conn, incoming).await;
            });
        },
    );
}

/// The copies that an open ask links stay.
struct OpenAsks(Store);

impl Lasts for OpenAsks {
    fn lasts<'a>(&'a self, ask: &'a str) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move {
            match self
                .0
                .across_profiles("file cache eviction checks whether any profile's ask is open")
                .get_open_ask(ask)
                .await
            {
                Ok(_) => Ok(true),
                Err(err) if err.is(Kind::AskNotOpen) => Ok(false),
                Err(err) => Err(err.to_string()),
            }
        })
    }
}

pub fn new_file_cache(data_root: &std::path::Path, clock: Clock, store: Store) -> Cache {
    let folder = data_root.join(FOLDER_NAME).to_string_lossy().into_owned();
    Cache::new(
        folder,
        CACHE_LIMIT,
        move || clock.wall(),
        Arc::new(OpenAsks(store)),
    )
}

/// What an outpost is sent, which it reads from the bridge as it arrives.
struct ArrivingFile {
    info: Info,
    stream: Arc<BulkStream>,
}

impl File for ArrivingFile {
    fn info(&self) -> &Info {
        &self.info
    }

    fn read<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _from: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<Content, Error>> {
        Box::pin(async move {
            let send = FileAnswer {
                send: true,
                ..FileAnswer::default()
            };
            write_answer(&self.stream, &send).await?;
            let from = (self.stream.clone(), length);
            let parts = stream::try_unfold(from, |(stream, left)| async move {
                if left == 0 {
                    return Ok(None);
                }
                let part = PART_BYTES.min(usize::try_from(left).unwrap_or(PART_BYTES));
                let mut part = vec![0; part];
                let read = stream.read(&mut part).await;
                let count = read.map_err(|err| Error::Other(err.to_string()))?;
                if count == 0 {
                    return Err(Error::CutShort);
                }
                part.truncate(count);
                Ok(Some((Bytes::from(part), (stream, left - count as u64))))
            });
            Ok(parts.boxed())
        })
    }
}

#[methods]
impl Daemon {
    pub fn file_cache(&self) -> &Cache {
        &self.desktops_files.cache
    }

    /// Forgets the cached files when they came from another home.
    pub async fn file_cache_belongs_to(&self, home: &str) {
        if let Err(err) = self.file_cache().belong_to(home).await {
            self.logf(&format!(
                "file cache: clearing the files of another home: {err}"
            ));
        }
    }

    async fn start_file_cache(self: &Arc<Self>) {
        if let Err(err) = self.file_cache().recover().await {
            self.logf(&format!(
                "file cache: clearing what the last run left: {err}"
            ));
        }
        let d = self.clone();
        self.life.go("pruneFileCache", async move {
            let prune = || async {
                if let Err(err) = d.file_cache().prune().await {
                    d.logf(&format!("file cache: removing old files: {err}"));
                }
            };
            d.every(FILE_CACHE_PRUNE_TIMER, FILE_CACHE_PRUNE_INTERVAL, prune)
                .await;
        });
    }

    async fn file_bring(self: Arc<Self>, from: From<Self>, msg: FileBringMessage) {
        let request_id = msg.request_id.clone();
        let brought = self.bring_file_for(&from, msg).await;
        let answer = FileBringResultMessage {
            request_id,
            success: brought.is_ok(),
            error: brought.as_ref().err().map(ToString::to_string),
            path: brought.ok(),
            ..FileBringResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn bring_file_for(
        self: &Arc<Self>,
        from: &From<Self>,
        msg: FileBringMessage,
    ) -> Result<String, Error> {
        if !from.client.is_trusted() {
            let refusal = "bringing a file requires the authenticated attn app client";
            return Err(Error::Other(refusal.into()));
        }
        let at = self.file_address(&from.profile, msg.address).await?;
        let host = msg.host.unwrap_or_else(|| self.relayed_from(&from.client));
        let (d, client, sent) = (self.clone(), from.client.clone(), AtomicI64::new(-1));
        let report = move |done: u64, total: u64| {
            let percent = (done * 100).checked_div(total).unwrap_or(100) as i64;
            if sent.swap(percent, Ordering::Relaxed) == percent {
                return;
            }
            let progress = FileBringProgressMessage {
                request_id: msg.request_id.clone(),
                bytes: done as i64,
                total: total as i64,
                ..FileBringProgressMessage::default()
            };
            d.send_to_client(&client, &progress);
        };
        self.bring_file(&from.ctx, &from.profile, at, &host, report)
            .await
    }

    pub async fn bring_file_to_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        at: Address,
        host: &str,
    ) -> Result<String, Error> {
        self.bring_file(ctx, profile, at, host, |_, _| {}).await
    }

    /// Puts the file on the machine, where a program can open it by its path, and gives that path.
    pub async fn bring_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        at: Address,
        host: &str,
        report: impl Fn(u64, u64) + Send + Sync + 'static,
    ) -> Result<String, Error> {
        let Some(home) = self.role.context() else {
            let refusal = "only the machine that runs the home brings files";
            return Err(Error::Other(refusal.into()));
        };
        let (ctx, _ends) = ctx.with_cancel();
        tokio::select! {
            biased;
            ended = home.done() => Err(Error::Ended(ended)),
            brought = self.bring(&ctx, profile, at, host, report) => brought,
        }
    }

    async fn bring(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        at: Address,
        host: &str,
        report: impl Fn(u64, u64) + Send + Sync + 'static,
    ) -> Result<String, Error> {
        let addressed = self.addressed_files().await;
        let by = Viewer {
            profile_id: profile.into(),
        };
        let file = addressed.open(ctx, &by, &at).await?;
        let info = file.info().clone();
        if !info.leads_to.is_empty() {
            return Err(Error::Other(format!(
                "{} is a symbolic link, and attn hands no symbolic link to another program",
                info.name
            )));
        }
        let target = self.machine_for(host).outpost().to_owned();
        let here = self.path_on(ctx, profile, &target, &at, &*file).await;
        if !matches!(at, Address::Attachment { .. }) && filepath::base(&here) == info.name {
            return Ok(here);
        }
        let (source, path) = addressed.place(&at, &*file);
        let key = Key {
            profile: profile.into(),
            machine: self.machine_for(&source).id().into(),
            path,
            version: info.version,
            ..Key::default()
        };
        let total = info.bytes;
        let file = Watched::new(file, move |done| report(done, total));
        if target.is_empty() {
            return self.file_cache().put(ctx, &key, &file).await;
        }
        self.put_on_outpost(ctx, &target, key, &file).await
    }

    async fn put_on_outpost(
        &self,
        ctx: &CancelCtx,
        host: &str,
        key: Key,
        file: &dyn File,
    ) -> Result<String, Error> {
        let info = file.info().clone();
        let (name, bytes) = (info.name.clone(), info.bytes);
        let request = FileRequest {
            put: Some(FilePut { key, info }),
            read: None,
        };
        let (exchange, answer) = self.exchange_file(ctx, host, &request).await?;
        if !answer.send {
            return Ok(answer.path);
        }
        let mut content = file.read(ctx, 0, bytes).await?;
        let machine = exchange.outpost;
        let (from, mut to) = tokio::io::split(exchange.stream);
        let mut from = tokio::io::BufReader::new(from);
        let sends = async {
            while let Some(part) = content.next().await {
                let written = to.write_all(&part?).await;
                written.map_err(|err| Error::Other(err.to_string()))?;
            }
            to.flush()
                .await
                .map_err(|err| Error::Other(err.to_string()))
        };
        let fails = async {
            match sends.await {
                Ok(()) => std::future::pending().await,
                Err(err) => err,
            }
        };
        let failed = tokio::select! {
            biased;
            answer = next_answer(&mut from) => match answer {
                Ok(answer) => return Ok(accepted_by(machine, answer)?.path),
                Err(_) => None,
            },
            err = fails => Some(err),
        };
        match (ctx.err(), failed) {
            (Some(ended), _) => Err(Error::Ended(ended)),
            (None, Some(err @ (Error::Changed | Error::CutShort))) => Err(err),
            _ => Err(Error::Other(format!(
                "{machine} stopped answering while attn brought {name} to it"
            ))),
        }
    }

    pub(super) async fn take_file(
        &self,
        ctx: &CancelCtx,
        stream: &Arc<BulkStream>,
        put: FilePut,
    ) -> Result<(), Error> {
        let arriving = ArrivingFile {
            info: put.info,
            stream: stream.clone(),
        };
        let answer = match self.file_cache().put(ctx, &put.key, &arriving).await {
            Ok(path) => FileAnswer {
                path,
                ..FileAnswer::default()
            },
            Err(err) => FileAnswer {
                error: err.to_string(),
                ..FileAnswer::default()
            },
        };
        write_answer(stream, &answer).await
    }

    pub async fn forget_files_of_deleted_profiles(self: &Arc<Self>) {
        let forgotten = match self.deleted_profiles().await {
            Ok(deleted) => {
                self.harnesses_forget_profiles(&deleted);
                self.file_cache().forget(deleted).await
            }
            Err(err) => Err(err),
        };
        if let Err(err) = forgotten {
            self.logf(&format!("file cache: forgetting deleted profiles: {err}"));
        }
        for (id, dial) in self.machines.outposts.dials() {
            if let Some(session) = dial.view().session {
                self.start_forgetting_files_on(&id, &session);
            }
        }
    }

    /// Tells an outpost that has just connected, or that is connected as a profile goes.
    pub fn start_forgetting_files_on(self: &Arc<Self>, host: &str, session: &Arc<BridgeSession>) {
        let (d, conn, id) = (self.clone(), session.conn().clone(), host.to_owned());
        session.start(&format!("forgetFiles:{host}"), |ctx| async move {
            d.forget_files_on(&ctx, &id, &conn).await;
        });
    }

    async fn forget_files_on(&self, ctx: &CancelCtx, host: &str, conn: &Conn) {
        let forgotten = match self.deleted_profiles().await {
            Ok(deleted) if deleted.is_empty() => return,
            Ok(deleted) => {
                let route = bridge::Route::new();
                let call = conn.call(ctx, FORGET_FILES_CALL, &deleted, &route).await;
                call.map(drop).map_err(|err| err.to_string())
            }
            Err(err) => Err(err),
        };
        if let Err(err) = forgotten
            && ctx.err().is_none()
        {
            self.logf(&format!(
                "outpost {host}: forgetting the files of deleted profiles: {err}"
            ));
        }
    }

    async fn deleted_profiles(&self) -> Result<Vec<String>, String> {
        let all = self.store.list_profiles(true).await;
        let all = all.map_err(|err| err.to_string())?.into_iter();
        let deleted = all.filter(|profile| !profile.deleted_at.is_empty());
        Ok(deleted.map(|profile| profile.id.into_inner()).collect())
    }

    async fn serve_forget_files(&self, conn: &Conn, incoming: NewChannel) {
        bridge::answer(conn.ctx(), incoming, |_, request| async move {
            let profiles: Vec<String> =
                serde_json::from_slice(&request).map_err(|err| err.to_string())?;
            self.harnesses_forget_profiles(&profiles);
            let forgotten = self.file_cache().forget(profiles).await;
            let failed = forgotten.as_ref().err().map(String::as_str);
            pausepoint::done(pausepoints::FILES_FORGOTTEN, failed).await;
            forgotten
        })
        .await;
    }
}
