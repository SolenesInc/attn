//! The outpost's end of the channel on which a home runs a module's program here. The home applies what the program writes:
//! this end only starts the process, passes lines on and ends it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use attn_documents::notebook::{Watcher, hash};
use attn_links::bridge::{Conn, NewChannel};
use attn_modules::modules::{Executables, Files, fill_run_folder};
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, files, golang};
use tokio::process::ChildStdout;
use tokio::sync::{Notify, mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::module_programs::{NoStart, ProgramLines};
use crate::prelude::*;
use crate::program_channel::{
    FromHome, Hears, PROGRAM_CHANNEL, ProgramStart, Tells, ToHome, ends_of,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{End, Features};
use attnd_state::modules::module_programs::{
    AT_HOME, HeldNow, HeldProgram, LocalProcess, Place, ProgramKey, ProgramsForHome,
};

// A sixteenth of what a bulk stream may have on its way (BULK_CREDIT, 1 MiB), so the program's lines pass between two
// pieces of a long stderr.
const ERRORS_PIECE: u64 = 64 << 10;

const TAKEN_OVER: &str = "a later start of the program took its place";

const NOT_HELD: &str = "no such program is held here";

const GIVEN_UP: &str = "the home stopped the program before it started";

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
    fn take(
        &self,
        key: &ProgramKey,
        opened: u64,
        token: &str,
    ) -> Option<(Arc<Place>, Option<Arc<Place>>)> {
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
            token: token.into(),
            program: OnceLock::new(),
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

    fn started_as(&self, token: &str) -> Option<Arc<Place>> {
        let places = self.places.lock();
        let mut places = places.values();
        places.find(|place| place.token == token).cloned()
    }
}

#[methods]
impl HeldProgram {
    /// Lets a channel of the home carry the program's lines in the place of the one before. Gives its number, and the home's
    /// last line that this machine has.
    fn attach(&self, got: u64, err: u64) -> (u64, u64) {
        let mut attached = (0, 0);
        self.now.send_modify(|now| {
            now.channel += 1;
            now.lines.take(got);
            now.told = Some(got);
            now.errors_told = err;
            now.errors_taken = err;
            attached = (now.channel, now.arrived);
        });
        attached
    }

    fn detach(&self, channel: u64) {
        self.now.send_if_modified(|now| {
            let is_its = now.channel == channel;
            if is_its {
                now.told = None;
            }
            is_its
        });
    }

    async fn until(&self, is_so: impl FnMut(&HeldNow) -> bool) {
        let _ = self.now.subscribe().wait_for(is_so).await;
    }

    /// Waits until the home has something. Once the program is to end, being told is enough, and so is having no channel.
    async fn until_home_has(
        &self,
        place: &Place,
        is_had: impl Fn(&HeldNow) -> bool,
        is_told: impl Fn(&HeldNow) -> bool,
    ) {
        let ending = async {
            place.ends.cancelled().await;
            self.until(|now| now.told.is_none() || is_told(now)).await;
        };
        tokio::select! {
            () = self.until(is_had) => {}
            () = ending => {}
        }
    }
}

/// What the home is told next on the channel of that number, with the number of the line or of the end.
fn next_for_home(now: &HeldNow, channel: u64) -> Option<(u64, ToHome)> {
    let told = now.told.filter(|_| now.channel == channel)?;
    if let Some((n, line)) = now.lines.after(told) {
        let line = line.to_string();
        return Some((n, ToHome::Out { n, line }));
    }
    let (n, exit) = now.end.clone().filter(|(n, _)| *n > told)?;
    let exit = exit.into();
    Some((n, ToHome::Ended { n, exit }))
}

#[methods]
impl Daemon {
    /// Answers a channel of the home, which starts a program, goes on with one, or stops one.
    async fn run_program_for_home(
        self: Arc<Self>,
        ctx: CancelCtx,
        conn: Conn,
        incoming: NewChannel,
        opened: u64,
    ) {
        let (channel, requests) = incoming.accept();
        let (mut home, to) = ends_of::<FromHome>(conn.bulk(&ctx, channel, requests));
        match home.next().await {
            Some(FromHome::Start(start)) => self.start_for_home(start, opened, home, to).await,
            Some(FromHome::Attach { token, got, err }) => {
                self.attach_home(&token, (got, err), home, to).await;
            }
            Some(FromHome::Stop { token }) => {
                if let Some(place) = self.modules.programs.for_home.started_as(&token) {
                    place.ends.cancel();
                }
            }
            _ => {}
        }
    }

    /// Goes on with a program whose channel closed.
    async fn attach_home(
        self: &Arc<Self>,
        token: &str,
        (got, err): (u64, u64),
        mut home: Hears<FromHome>,
        to: Tells,
    ) {
        let place = self.modules.programs.for_home.started_as(token);
        let place = place.filter(|place| !place.ends.is_cancelled());
        let held = place
            .as_ref()
            .and_then(|place| Some((place, place.program.get()?)));
        let Some((place, program)) = held else {
            let gone = NoStart::Failed(NOT_HELD.to_owned());
            to.tell(ToHome::from(gone)).await;
            return;
        };
        let (channel, got) = program.attach(got, err);
        let ended = program.now.borrow().is_reaped;
        to.tell(ToHome::Attached { got, ended }).await;
        self.carry_lines(program, place, channel, &mut home, &to)
            .await;
    }

    /// Runs one program from its start until nothing is left of it. It belongs to the daemon: a channel that closes leaves
    /// the process as it is, until the home attaches again or stops it.
    async fn start_for_home(
        self: &Arc<Self>,
        start: ProgramStart,
        opened: u64,
        mut home: Hears<FromHome>,
        to: Tells,
    ) {
        let key = ProgramKey::on(&start.profile, &start.module, &start.program, AT_HOME);
        let places = &self.modules.programs.for_home;
        let Some((place, before)) = places.take(&key, opened, &start.token) else {
            to.tell(ToHome::from(NoStart::Failed(TAKEN_OVER.to_owned())))
                .await;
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
                to.tell(ToHome::from(NoStart::Failed(reason))).await;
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
        home: &mut Hears<FromHome>,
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
                Some(FromHome::Stop { .. }) | None => return Err(GIVEN_UP.into()),
                Some(_) => continue,
            };
            let content = golang::decode_base64(&content)?;
            if hash(&content) != named {
                let of = start.files.iter().find(|file| file.hash == named);
                let path = of.map_or(named.as_str(), |file| &file.path);
                return Err(format!("{path} did not match its hash"));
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

    /// Runs the program's process in the place that its start holds. Nothing is left of it on disk when the home hears that
    /// it ended or was refused.
    async fn run_in_place(
        self: &Arc<Self>,
        key: &ProgramKey,
        start: &ProgramStart,
        files: (Files, Executables),
        place: &Place,
        home: &mut Hears<FromHome>,
        to: &Tells,
    ) {
        let runs = self.modules.store.outpost_folder();
        let folder = RunFolder(filepath::join(&[&runs, "run", &key.child()]));
        let started = self.start_in_run_folder(key, start, files, &folder).await;
        let (process, out) = match started {
            Ok(started) => started,
            Err(why) => {
                self.remove_run_folder(key, &folder).await;
                to.tell(ToHome::from(why)).await;
                return;
            }
        };
        let (stdin, queued) = mpsc::unbounded_channel();
        let program = place.program.get_or_init(|| {
            Arc::new(HeldProgram {
                stdin,
                errors: folder.errors(),
                now: watch::Sender::default(),
            })
        });
        let (channel, _) = program.attach(0, 0);
        let pid = process.pid;
        if !to.tell(ToHome::Started { pid }).await {
            place.ends.cancel();
        }
        tokio::join!(
            self.hold_program(key, process, (out, queued), &folder, place, program),
            self.carry_lines(program, place, channel, home, to),
        );
    }

    async fn remove_run_folder(&self, key: &ProgramKey, folder: &RunFolder) {
        if let Err(err) = folder.remove().await {
            self.log_of_program(key, &err);
        }
    }

    async fn start_in_run_folder(
        &self,
        key: &ProgramKey,
        start: &ProgramStart,
        (files, executables): (Files, Executables),
        folder: &RunFolder,
    ) -> Result<(LocalProcess, ChildStdout), NoStart> {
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

    /// Keeps the process and what it writes until it has ended and the home has all of it. It reads the next line only once
    /// the home was told the one before, so without a channel the program waits. A program that is to end waits for no home.
    async fn hold_program(
        &self,
        key: &ProgramKey,
        process: LocalProcess,
        (out, mut queued): (ChildStdout, mpsc::UnboundedReceiver<String>),
        folder: &RunFolder,
        place: &Place,
        program: &HeldProgram,
    ) {
        let feeds = async {
            while let Some(line) = queued.recv().await {
                let _ = process.write(line.as_bytes()).await;
            }
        };
        let ends = async {
            place.ends.cancelled().await;
            process.end(&self.transports, &self.clock);
        };
        let reaps = async {
            let exit = process.wait().await;
            program.now.send_modify(|now| now.is_reaped = true);
            if let Err(err) = process.remove_record().await {
                self.log_of_program(key, &format!("removing its process record: {err}"));
            }
            exit
        };
        let runs = async { tokio::join!(reaps, self.read_held_program(out, place, program)).0 };
        let exit = tokio::select! {
            exit = runs => exit,
            _ = async { tokio::join!(biased; feeds, ends, std::future::pending::<()>()) } => {
                unreachable!("it waits for the process to end")
            }
        };
        program.now.send_modify(|now| now.is_over = true);
        let errors = folder.errors();
        let written = files::run(move |fs| fs.metadata(&errors).map_or(0, |errors| errors.len()));
        let written = written.await;
        let has_errors = |now: &HeldNow| now.errors_taken >= written;
        let was_told_errors = |now: &HeldNow| now.errors_told >= written;
        program
            .until_home_has(place, has_errors, was_told_errors)
            .await;
        self.remove_run_folder(key, folder).await;
        let mut end = 0;
        program.now.send_modify(|now| {
            end = now.lines.last() + 1;
            now.end = Some((end, exit));
        });
        let has_end = |now: &HeldNow| now.lines.taken >= end;
        let was_told_end = |now: &HeldNow| now.told >= Some(end);
        program.until_home_has(place, has_end, was_told_end).await;
        program.now.send_modify(|now| now.is_let_go = true);
    }

    async fn read_held_program(&self, out: ChildStdout, place: &Place, program: &HeldProgram) {
        let mut said = ProgramLines::new(out);
        loop {
            let was_told = |now: &HeldNow| now.told == Some(now.lines.last());
            program.until_home_has(place, was_told, was_told).await;
            match said.next().await {
                Ok(Some(line)) => {
                    let is_ending = place.ends.is_cancelled();
                    program.now.send_modify(|now| {
                        if now.told.is_some() || !is_ending {
                            now.lines.keep(&line);
                        }
                    });
                }
                Ok(None) => return,
                Err(why) => {
                    let errors = program.errors.clone();
                    files::run(move |fs| {
                        if let Ok(mut errors) = open_errors(fs, &errors) {
                            let _ = writeln!(errors, "attn: {why}");
                        }
                    })
                    .await;
                    return place.ends.cancel();
                }
            }
        }
    }

    /// Carries what the program and the home write over one channel, until that closes, the home attaches another one, or
    /// nothing is left of the program.
    async fn carry_lines(
        self: &Arc<Self>,
        program: &HeldProgram,
        place: &Place,
        channel: u64,
        home: &mut Hears<FromHome>,
        to: &Tells,
    ) {
        let hears = async {
            while let Some(heard) = home.next().await {
                match heard {
                    FromHome::In { n, line } => {
                        program.now.send_if_modified(|now| {
                            let is_new = now.channel == channel && n > now.arrived;
                            if is_new {
                                now.arrived = n;
                                let _ = program.stdin.send(line + "\n");
                            }
                            is_new
                        });
                    }
                    FromHome::Got { n, err } => program.now.send_modify(|now| {
                        now.lines.take(n);
                        now.errors_taken = now.errors_taken.max(err);
                    }),
                    FromHome::Stop { .. } => place.ends.cancel(),
                    FromHome::Start(_) | FromHome::Attach { .. } | FromHome::File { .. } => {}
                }
            }
        };
        let says = async {
            let mut news = program.now.subscribe();
            loop {
                let next = next_for_home(&news.borrow_and_update(), channel);
                let Some((n, message)) = next else {
                    let _ = news.changed().await;
                    continue;
                };
                if !to.tell(message).await {
                    return;
                }
                program.now.send_if_modified(|now| {
                    let is_its = now.channel == channel;
                    if is_its {
                        now.told = Some(n);
                    }
                    is_its
                });
            }
        };
        let acknowledges = async {
            let mut news = program.now.subscribe();
            let mut told = news.borrow().arrived;
            loop {
                let arrived = match news.wait_for(|now| now.arrived > told).await {
                    Ok(now) => now.arrived,
                    Err(_) => return,
                };
                to.tell(ToHome::Got { n: arrived }).await;
                told = arrived;
            }
        };
        let carries = async {
            let errors = self.pass_errors(program, channel, to);
            tokio::join!(says, acknowledges, errors, std::future::pending::<()>());
        };
        tokio::select! {
            () = hears => {}
            () = carries => {}
            () = program.until(|now| now.channel != channel || now.is_let_go) => {}
        }
        program.detach(channel);
    }

    /// Sends what is new in the program's stderr, a piece once the home has the one before. When the process is over it sends
    /// the rest and waits for nobody.
    async fn pass_errors(&self, program: &HeldProgram, channel: u64, to: &Tells) {
        let written = Arc::new(Notify::new());
        let writes = written.clone();
        let path = &program.errors;
        let told = Watcher::new_for_file(&self.life, &self.clock, path, move |_| {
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
        let mut sent = program.now.borrow().errors_told;
        loop {
            program
                .until(|now| now.is_over || now.errors_taken >= sent)
                .await;
            let is_all_written = program.now.borrow().is_over;
            let at = path.clone();
            let piece = files::run(move |fs| read_errors(fs, &at, sent)).await;
            let piece = piece.unwrap_or_default();
            if piece.is_empty() {
                if is_all_written {
                    return;
                }
                tokio::select! {
                    () = program.until(|now| now.is_over) => {}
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
            program.now.send_if_modified(|now| {
                let is_its = now.channel == channel;
                if is_its {
                    now.errors_told = end;
                }
                is_its
            });
        }
    }

    /// The programs that this machine runs for its home, by the home's name for each start.
    pub fn programs_held_for_home(&self) -> Vec<String> {
        let places = self.modules.programs.for_home.places.lock();
        let held = places.values().filter(|place| !place.ends.is_cancelled());
        held.map(|place| place.token.clone()).collect()
    }

    /// Ends each program that this machine runs for its home, and returns once nothing is left of them.
    pub async fn end_programs_for_home(&self) {
        let places: Vec<Arc<Place>> = {
            let places = self.modules.programs.for_home.places.lock();
            places.values().cloned().collect()
        };
        for place in &places {
            place.ends.cancel();
        }
        for place in places {
            place.gone.cancelled().await;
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
