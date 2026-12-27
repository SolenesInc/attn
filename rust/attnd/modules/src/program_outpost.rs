//! The outpost's end of the channel on which a home runs a module's program here. The home applies what the program writes:
//! this end only starts the process, passes lines on and ends it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use attn_documents::notebook::{Watcher, hash};
use attn_links::bridge::{BulkStream, Conn, NewChannel};
use attn_machine::supervise::Exit;
use attn_modules::modules::{Executables, Files, fill_run_folder};
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, files, gojson, golang};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
use tokio::process::ChildStdout;
use tokio::sync::{Mutex, Notify, mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::module_programs::ProgramLines;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{End, Features};
use attnd_state::modules::module_programs::{
    AT_HOME, LocalProcess, Place, ProgramKey, ProgramsForHome,
};

/// Carries one JSON object on each line, in both directions.
const PROGRAM_CHANNEL: &str = "module-program";

// A sixteenth of what a bulk stream may have on its way (BULK_CREDIT, 1 MiB), so the program's lines pass between two
// pieces of a long stderr.
const ERRORS_PIECE: u64 = 64 << 10;

const TAKEN_OVER: &str = "a later start of the program took its place";

const GIVEN_UP: &str = "the home stopped the program before it started";

/// The home sends one start, then the files that this machine needs. Until it hears of the process it may only stop.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FromHome {
    Start(ProgramStart),
    File {
        hash: String,
        content: String,
    },
    In {
        n: u64,
        line: String,
    },
    Got {
        /// The place in the program's stderr up to which the home has it.
        #[serde(default)]
        err: u64,
    },
    Stop,
}

#[derive(Deserialize)]
struct ProgramStart {
    profile: String,
    module: String,
    program: String,
    run: Vec<String>,
    files: Vec<ProgramFile>,
}

#[derive(Deserialize)]
struct ProgramFile {
    path: String,
    hash: String,
    mode: u32,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToHome {
    Need {
        hashes: BTreeSet<String>,
    },
    Started {
        pid: i32,
    },
    Refused {
        reason: String,
    },
    Out {
        n: u64,
        line: String,
    },
    /// The program's stderr between two places in its file. The text can be longer or shorter than that, because it
    /// replaces what is no UTF-8.
    Err {
        from: u64,
        to: u64,
        text: String,
    },
    Got {
        n: u64,
    },
    /// Takes the number after the last line's.
    Ended {
        n: u64,
        exit: Ending,
    },
}

#[derive(Serialize)]
struct Ending {
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<i32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    signal: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
}

impl From<Exit> for Ending {
    fn from(exit: Exit) -> Ending {
        Ending {
            code: exit.exit_code,
            signal: exit.signal,
            error: exit.error,
        }
    }
}

struct Hears {
    from: BufReader<ReadHalf<BulkStream>>,
    line: Vec<u8>,
}

impl Hears {
    /// None once the channel has closed, and for what this build cannot read. Dropped while it waits, it loses nothing.
    async fn next(&mut self) -> Option<FromHome> {
        self.from.read_until(b'\n', &mut self.line).await.ok()?;
        let line = std::mem::take(&mut self.line);
        gojson::parse(&line).ok()
    }

    /// Returns once the home wants no process any more.
    async fn gives_up(&mut self) {
        while !matches!(self.next().await, None | Some(FromHome::Stop)) {}
    }
}

struct Tells(Mutex<WriteHalf<BulkStream>>);

impl Tells {
    /// False once the channel has closed. Await it to its end: dropped midway, it leaves a part of a line.
    async fn tell(&self, message: ToHome) -> bool {
        let Ok(mut line) = golang::json(&message) else {
            return false;
        };
        line.push('\n');
        self.0.lock().await.write_all(line.as_bytes()).await.is_ok()
    }
}

/// The folder of one process, which goes with it.
struct RunFolder(String);

impl RunFolder {
    /// Holds the module's files. The program runs in it.
    fn module(&self) -> String {
        filepath::join(&[&self.0, "module"])
    }

    /// The program finds it in ATTN_MODULE_FILES.
    fn kept(&self) -> String {
        filepath::join(&[&self.0, "files"])
    }

    fn errors(&self) -> String {
        filepath::join(&[&self.0, "stderr.log"])
    }

    async fn remove(&self) -> Result<(), String> {
        remove_folder(&self.0).await
    }
}

async fn remove_folder(dir: &str) -> Result<(), String> {
    let dir = dir.to_owned();
    files::run(move |fs| match fs.remove_dir_all(&dir) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("remove {dir}: {}", os_error(&err)))
        }
        _ => Ok(()),
    })
    .await
}

fn open_errors(fs: &Fs, path: &str) -> Result<std::fs::File, String> {
    let mut how = OpenOptions::new();
    how.create(true).append(true);
    let opened = fs.open(&how, path);
    opened.map_err(|err| format!("open {path}: {}", os_error(&err)))
}

/// What the file holds from there on, at most one piece, cut where a character ends.
fn read_errors(fs: &Fs, path: &str, from: u64) -> std::io::Result<Vec<u8>> {
    let mut errors = fs.open(OpenOptions::new().read(true), path)?;
    errors.seek(SeekFrom::Start(from))?;
    let mut piece = Vec::new();
    errors.take(ERRORS_PIECE).read_to_end(&mut piece)?;
    if let Err(cut) = std::str::from_utf8(&piece)
        && cut.error_len().is_none()
        && cut.valid_up_to() > 0
    {
        piece.truncate(cut.valid_up_to());
    }
    Ok(piece)
}

#[methods]
impl ProgramsForHome {
    /// Gives the place to the newest start and tells the one that held it to end. None when a newer start has it.
    fn take(&self, key: &ProgramKey, opened: u64) -> Option<(Arc<Place>, Option<Arc<Place>>)> {
        let mut places = self.places.lock();
        let before = places.get(key).cloned();
        if before.as_ref().is_some_and(|before| before.opened > opened) {
            return None;
        }
        if let Some(before) = &before {
            before.ends.cancel();
        }
        let place = Arc::new(Place {
            opened,
            ends: CancellationToken::new(),
            gone: CancellationToken::new(),
        });
        places.insert(key.clone(), place.clone());
        Some((place, before))
    }

    fn leave(&self, key: &ProgramKey, place: &Arc<Place>) {
        let mut places = self.places.lock();
        if places.get(key).is_some_and(|held| Arc::ptr_eq(held, place)) {
            places.remove(key);
        }
        place.gone.cancel();
    }
}

#[methods]
impl Daemon {
    /// Runs one program from its start to its end. It belongs to the daemon: when the channel closes, it ends the process
    /// and still sees to what the process leaves.
    async fn run_program_for_home(
        self: Arc<Self>,
        ctx: CancelCtx,
        conn: Conn,
        incoming: NewChannel,
        opened: u64,
    ) {
        let (channel, requests) = incoming.accept();
        let (from, to) = tokio::io::split(conn.bulk(&ctx, channel, requests));
        let mut home = Hears {
            from: BufReader::new(from),
            line: Vec::new(),
        };
        let to = Tells(Mutex::new(to));
        let Some(FromHome::Start(start)) = home.next().await else {
            return;
        };
        let key = ProgramKey::on(&start.profile, &start.module, &start.program, AT_HOME);
        let places = &self.modules.programs.for_home;
        let Some((place, before)) = places.take(&key, opened) else {
            let reason = TAKEN_OVER.into();
            to.tell(ToHome::Refused { reason }).await;
            return;
        };
        let received = self.receive_files(&start, &place, &mut home, &to).await;
        let ready = match (received, &before) {
            (Ok(files), Some(before)) => tokio::select! {
                biased;
                () = place.ends.cancelled() => Err(TAKEN_OVER.to_owned()),
                () = before.gone.cancelled() => Ok(files),
                () = home.gives_up() => Err(GIVEN_UP.to_owned()),
            },
            (received, _) => received,
        };
        match ready {
            Ok(files) => {
                self.run_in_place(&key, &start, files, &place, &mut home, &to)
                    .await;
            }
            Err(reason) => {
                to.tell(ToHome::Refused { reason }).await;
                if let Some(before) = before {
                    before.gone.cancelled().await;
                }
            }
        }
        places.leave(&key, &place);
    }

    /// The files of the version that the home runs, by the hashes that it named: the ones that it sent before, and the
    /// others from the home now.
    async fn receive_files(
        &self,
        start: &ProgramStart,
        place: &Place,
        home: &mut Hears,
        to: &Tells,
    ) -> Result<(Files, Executables), String> {
        let sent = filepath::join(&[&self.modules.store.outpost_folder(), "sent"]);
        let named: BTreeSet<String> = start.files.iter().map(|file| file.hash.clone()).collect();
        let held_in = sent.clone();
        let look = files::run(move |fs| {
            let mut held = BTreeMap::new();
            let mut hashes = BTreeSet::new();
            for named in named {
                match fs.read(filepath::join(&[&held_in, &named])) {
                    Ok(content) if hash(&content) == named => {
                        held.insert(named, content);
                    }
                    _ => {
                        hashes.insert(named);
                    }
                }
            }
            (held, hashes)
        });
        let (mut held, hashes) = look.await;
        let mut missing = hashes.clone();
        if !missing.is_empty() {
            to.tell(ToHome::Need { hashes }).await;
        }
        while !missing.is_empty() {
            let heard = tokio::select! {
                biased;
                () = place.ends.cancelled() => return Err(TAKEN_OVER.into()),
                heard = home.next() => heard,
            };
            let (named, content) = match heard {
                Some(FromHome::File { hash, content }) => (hash, content),
                Some(FromHome::Stop) | None => return Err(GIVEN_UP.into()),
                Some(_) => continue,
            };
            let content = golang::decode_base64(&content)?;
            if hash(&content) != named {
                let of = start.files.iter().find(|file| file.hash == named);
                let path = of.map_or(named.as_str(), |file| &file.path);
                return Err(format!(
                    "{path} arrived with other content than its hash names"
                ));
            }
            missing.remove(&named);
            let (dir, kept) = (sent.clone(), named.clone());
            let keep = files::run(move |fs| {
                filepath::mkdir_all(fs, &dir, 0o700).map_err(|err| err.to_string())?;
                let written = fs.write(filepath::join(&[&dir, &kept]), &content, 0o600);
                written.map_err(|err| format!("write {kept}: {}", os_error(&err)))?;
                Ok::<_, String>(content)
            });
            held.insert(named, keep.await?);
        }
        let (mut contents, mut executables) = (Files::new(), Executables::new());
        for file in &start.files {
            contents.insert(file.path.clone(), held[&file.hash].clone());
            if file.mode & 0o111 != 0 {
                executables.insert(file.path.clone());
            }
        }
        Ok((contents, executables))
    }

    /// Runs the program's process in the place that its start holds. Nothing is left of it when the home hears that it ended
    /// or was refused.
    async fn run_in_place(
        self: &Arc<Self>,
        key: &ProgramKey,
        start: &ProgramStart,
        files: (Files, Executables),
        place: &Place,
        home: &mut Hears,
        to: &Tells,
    ) {
        let runs = self.modules.store.outpost_folder();
        let folder = RunFolder(filepath::join(&[&runs, "run", &key.child()]));
        let started = self.start_in_run_folder(key, start, files, &folder).await;
        let last = match started {
            Ok((process, out)) => {
                let pid = process.pid;
                to.tell(ToHome::Started { pid }).await;
                let passed = self.pass_lines(&process, out, &folder, place, home, to);
                let (exit, lines) = passed.await;
                if let Err(err) = process.remove_record().await {
                    self.log_of_program(key, &format!("removing its process record: {err}"));
                }
                ToHome::Ended {
                    n: lines + 1,
                    exit: exit.into(),
                }
            }
            Err(reason) => ToHome::Refused { reason },
        };
        if let Err(err) = folder.remove().await {
            self.log_of_program(key, &err);
        }
        to.tell(last).await;
    }

    async fn start_in_run_folder(
        &self,
        key: &ProgramKey,
        start: &ProgramStart,
        (files, executables): (Files, Executables),
        folder: &RunFolder,
    ) -> Result<(LocalProcess, ChildStdout), String> {
        let (module, kept, errors) = (folder.module(), folder.kept(), folder.errors());
        folder.remove().await?;
        let (dir, empty) = (module.clone(), kept.clone());
        let prepared = files::run(move |fs| {
            fill_run_folder(fs, &dir, files, executables).map_err(|err| err.to_string())?;
            filepath::mkdir_all(fs, &empty, 0o700).map_err(|err| err.to_string())?;
            open_errors(fs, &errors)
        });
        let errors = Stdio::from(prepared.await?);
        self.start_program_process(key, &start.run, &module, &kept, errors)
            .await
    }

    /// Passes lines on until the process is reaped and the home has been sent all that it wrote. Gives the number of its last
    /// line too.
    async fn pass_lines(
        self: &Arc<Self>,
        process: &LocalProcess,
        out: ChildStdout,
        folder: &RunFolder,
        place: &Place,
        home: &mut Hears,
        to: &Tells,
    ) -> (Exit, u64) {
        let over = CancellationToken::new();
        let (lines, mut queued) = mpsc::unbounded_channel::<String>();
        let (arrived, mut newest) = watch::channel(0);
        let (acknowledged, taken) = watch::channel(0);
        let hears = async {
            loop {
                match home.next().await {
                    Some(FromHome::In { n, line }) => {
                        let _ = lines.send(line + "\n");
                        arrived.send_replace(n);
                    }
                    Some(FromHome::Got { err }) => {
                        acknowledged.send_if_modified(|place| {
                            let is_further = err > *place;
                            *place = err.max(*place);
                            is_further
                        });
                    }
                    Some(FromHome::Stop) => place.ends.cancel(),
                    None => return place.ends.cancel(),
                    Some(FromHome::Start(_) | FromHome::File { .. }) => {}
                }
            }
        };
        let feeds = async {
            while let Some(line) = queued.recv().await {
                let _ = process.write(line.as_bytes()).await;
            }
        };
        let ends = async {
            place.ends.cancelled().await;
            process.end(&self.transports, &self.clock);
        };
        let acknowledges = async {
            loop {
                tokio::select! {
                    biased;
                    () = over.cancelled() => return,
                    changed = newest.changed() => if changed.is_err() { return },
                }
                let n = *newest.borrow_and_update();
                to.tell(ToHome::Got { n }).await;
            }
        };
        let says = async {
            let (mut said, mut n) = (ProgramLines::new(out), 0);
            loop {
                match said.next().await {
                    Ok(Some(line)) => {
                        n += 1;
                        to.tell(ToHome::Out { n, line }).await;
                    }
                    Ok(None) => return n,
                    Err(why) => {
                        let errors = folder.errors();
                        files::run(move |fs| {
                            if let Ok(mut errors) = open_errors(fs, &errors) {
                                let _ = writeln!(errors, "attn: {why}");
                            }
                        })
                        .await;
                        place.ends.cancel();
                        return n;
                    }
                }
            }
        };
        let runs = async {
            let ended = tokio::join!(process.wait(), says);
            over.cancel();
            ended
        };
        let passes = async {
            let errors = self.pass_errors(folder.errors(), taken, &over, to);
            tokio::join!(runs, acknowledges, errors).0
        };
        let listens = async {
            tokio::join!(biased; hears, feeds, ends);
            std::future::pending::<()>().await;
        };
        tokio::select! {
            ended = passes => ended,
            () = listens => unreachable!("it waits for the process to end"),
        }
    }

    /// Sends what is new in the program's stderr, a piece once the home has the one before. When the process is over it sends
    /// the rest and waits for nobody.
    async fn pass_errors(
        &self,
        path: String,
        mut taken: watch::Receiver<u64>,
        over: &CancellationToken,
        to: &Tells,
    ) {
        let written = Arc::new(Notify::new());
        let writes = written.clone();
        let told = Watcher::new_for_file(&self.life, &self.clock, &path, move |_| {
            writes.notify_one();
            Box::pin(async {})
        });
        let _watcher = match told.await {
            Ok(watcher) => Some(watcher),
            Err(err) => {
                self.logf(&format!("stderr of a module program: {err}"));
                None
            }
        };
        let mut sent = 0;
        loop {
            tokio::select! {
                biased;
                () = over.cancelled() => {}
                _ = taken.wait_for(|taken| *taken >= sent) => {}
            }
            let is_all_written = over.is_cancelled();
            let at = path.clone();
            let piece = files::run(move |fs| read_errors(fs, &at, sent)).await;
            let piece = piece.unwrap_or_default();
            if piece.is_empty() {
                if is_all_written {
                    return;
                }
                tokio::select! {
                    () = over.cancelled() => {}
                    () = written.notified() => {}
                }
                continue;
            }
            let end = sent + piece.len() as u64;
            let passed = to.tell(ToHome::Err {
                from: sent,
                to: end,
                text: golang::tolerant_text(&piece).into_owned(),
            });
            if !passed.await {
                return;
            }
            sent = end;
        }
    }

    fn log_of_program(&self, key: &ProgramKey, message: &str) {
        let (module, program) = (&key.module, &key.program);
        self.logf(&format!("module {module} program {program}: {message}"));
    }

    /// Removes what a daemon that stopped left of the programs it ran for its home. Their processes have been reaped.
    async fn remove_leftovers_of_home_programs(&self) {
        if let Err(err) = remove_folder(&self.modules.store.outpost_folder()).await {
            self.logf(&format!("programs of the home: {err}"));
        }
    }
}

pub fn register(f: &mut Features) {
    f.bridge_channel(
        End::Outpost,
        PROGRAM_CHANNEL,
        |d, conn, incoming| async move {
            let opened = &d.modules.programs.for_home.opened;
            let opened = opened.fetch_add(1, Ordering::Relaxed);
            let (serving, home) = (d.clone(), conn.clone());
            d.serve_outpost_channel(&conn, incoming, "programForHome", move |ctx, incoming| {
                serving.run_program_for_home(ctx, home, incoming, opened)
            });
        },
    );
}
