//! Definitions, uses and hovers in the reviews that tiles show, answered by the language servers of their repositories.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::Duration;

use attn_asks::review;
use attn_foundation::command::{
    Caller, HandlerError, NavCheckArgs, NavLinkArgs, NavRmArgs, NavSetArgs, NavStatusArgs,
    NavUnlinkArgs, Then, usage,
};
use attn_foundation::setting;
use attn_git::git::Operation;
use attn_machine::diag;
use attn_network::codenav::{
    self, AskError, Config, Definitions, Key, Manager, Question, State, Status, Worktree, builtins,
    locate, no_definition, parse_definition,
};
use attn_protocol::{
    CodeNavCheckResult, CodeNavDefineResult, CodeNavLanguage, CodeNavLinkResult, CodeNavLocation,
    CodeNavMessage, CodeNavResultMessage, CodeNavServer, CodeNavStatusResult, ReviewBundle,
    ReviewNavigation, SetSettingMessage,
};
use attn_rt::clock::FuncTimer;
use attn_rt::files::{Fs, outside};
use attn_rt::golang::text::{self, os_error};
use attn_rt::golang::{self, filepath, quote};
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules};
use attn_rt::{BoxFuture, CancelCtx, Clock, CtxError, Lifetime};
use parking_lot::Mutex;

use super::caller_paths::caller_file;
use super::fs::of_shown_profile;
use super::review::REVIEW;
use crate::daemon::{Daemon, Features, Step, check_bounded_int};

const CODE_NAV_IDLE_STOP_TIMER: &str = "code-nav-idle-stop";

// Go's own numbers. On attn a restart costs gopls 1.3 s to its first definition with a warm cache and 36 s with a cold one
// (ai-sandbox, 16 cores), 2 to 5 s on the Mac (F8), and it holds 1.0 to 1.5 GB while it runs.
const IDLE_STOP_DEFAULT: i64 = 300;
const IDLE_STOP_BOUNDS: (i64, i64) = (0, 86400);
// The slowest first answers measured: gopls on attn with a cold cache in 36 s (ai-sandbox) and once 40.9 s on a loaded Mac
// (F8).
const REQUEST_TRIPWIRE: Duration = Duration::from_mins(2);
// Under the shortest tool-call limit of the harnesses that call attn's tools, pi-mcp 1.3.0's 30 s, with 10 s for the call's
// own round trip.
const TOOL_BOUND: Duration = Duration::from_secs(20);

const NO_REPOSITORY: &str = "the review names no absolute repository in its frontmatter. Run `attn review start <document>` from the repository under review";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::code_nav,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.machine(true, Daemon::answer_code_nav);
    f.catalog("nav status", Daemon::run_nav_status);
    f.catalog("nav check", Daemon::run_nav_check);
    f.catalog("nav link", Daemon::run_nav_link);
    f.catalog("nav unlink", Daemon::run_nav_unlink);
    f.catalog("nav set", |d, ctx, caller, args: NavSetArgs| async move {
        let (repository, language) = (args.repository, args.language);
        d.run_nav_define(ctx, caller, &repository, &language, &args.definition)
            .await
    });
    f.catalog("nav rm", |d, ctx, caller, args: NavRmArgs| async move {
        d.run_nav_define(ctx, caller, &args.repository, &args.language, "")
            .await
    });
    f.setting_check(&setting::CODE_NAV_DEFINITION, |_, _, value| async move {
        match value.trim() {
            "" => Ok(()),
            _ => parse_definition(&value).map(drop),
        }
    });
    f.setting_check(&setting::CODE_NAV_IDLE_STOP, |_, _, value| async move {
        match value.trim() {
            "" => Ok(()),
            _ => check_bounded_int("code navigation idle stop", &value, IDLE_STOP_BOUNDS),
        }
    });
    f.setting_check(&setting::CODE_NAV_SETUP_OFFER, |_, _, value| async move {
        match value.trim() {
            "" | "off" => Ok(()),
            _ => Err(format!(
                "the setup offer is off, or empty to offer setup: {value}"
            )),
        }
    });
    f.setting_changed([&setting::CODE_NAV_DEFINITION], |d, _| async move {
        let telling = d.clone();
        d.life.go("code navigation definitions", async move {
            let changed = telling.desktops_files.tile_documents.bump_all().await;
            telling.report_tile_documents(changed).await;
        });
    });
    f.step(Step::ReapStrandedLanguageServers, |d, _| async move {
        for result in codenav::reap(&d.clock, &d.code_nav_dir(&["servers"])).await {
            d.logf(&format!(
                "code navigation: reaped {} (pid {}) a stopped daemon left: {}",
                result.id,
                result.pid,
                result.outcome.as_str()
            ));
        }
        Ok(())
    });
}

/// The files outside a review's repository that an answer named to its reader.
#[derive(Default)]
pub struct OutsideFiles(Mutex<HashMap<String, HashSet<String>>>);

impl OutsideFiles {
    fn allow(&self, document: &str, path: &str) {
        let mut documents = self.0.lock();
        let paths = documents.entry(document.into()).or_default();
        paths.insert(path.into());
    }

    pub fn allowed(&self, document: &str, path: &str) -> bool {
        let documents = self.0.lock();
        documents
            .get(document)
            .is_some_and(|paths| paths.contains(path))
    }

    fn forget(&self, document: &str) {
        self.0.lock().remove(document);
    }
}

pub struct CodeNavigation {
    folder: String,
    pub servers: Arc<Manager>,
    pub outside: OutsideFiles,
}

impl CodeNavigation {
    pub fn new(d: Weak<Daemon>, clock: Clock, run_dir: &str) -> CodeNavigation {
        let folder = filepath::join(&[run_dir, FOLDER]);
        let of = |within| filepath::join(&[&folder, within]);
        CodeNavigation {
            servers: Manager::new(Config {
                bin_dir: of("bin"),
                reap_dir: of("servers"),
                host: Arc::new(Host { d, clock }),
            }),
            outside: OutsideFiles::default(),
            folder,
        }
    }
}

const FOLDER: &str = "code-navigation";
const STOPPED: &str = "the daemon has stopped";

struct Host {
    d: Weak<Daemon>,
    clock: Clock,
}

impl codenav::Host for Host {
    fn definitions(&self, repository: &str) -> BoxFuture<Definitions> {
        let (d, repository) = (self.d.upgrade(), repository.to_owned());
        Box::pin(async move {
            match d {
                Some(d) => d.code_nav_definitions(&repository).await,
                None => Definitions::default(),
            }
        })
    }

    fn inputs(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        globs: &[String],
    ) -> BoxFuture<Result<Vec<String>, String>> {
        let (d, ctx) = (self.d.upgrade(), ctx.clone());
        let (folder, globs) = (folder.to_owned(), globs.to_vec());
        Box::pin(async move {
            let d = d.ok_or(STOPPED)?;
            let listing = d
                .repositories
                .git
                .run(&ctx, REVIEW, |ctx, client| async move {
                    let globs: Vec<&str> = globs.iter().map(String::as_str).collect();
                    client.list_files_matching(&ctx, &folder, &globs).await
                });
            let files = listing.await.map_err(|err| err.to_string())?;
            Ok(files.iter().map(ToString::to_string).collect())
        })
    }

    fn worktree(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        since: &str,
    ) -> BoxFuture<Result<Worktree, String>> {
        let (d, ctx) = (self.d.upgrade(), ctx.clone());
        let (folder, since) = (folder.to_owned(), since.to_owned());
        Box::pin(async move {
            let d = d.ok_or(STOPPED)?;
            let looking = d
                .repositories
                .git
                .run(&ctx, REVIEW, |ctx, client| async move {
                    client.worktree_changes_since(&ctx, &folder, &since).await
                });
            let changes = looking.await.map_err(|err| err.to_string())?;
            let named = |paths: Vec<std::path::PathBuf>| {
                let paths = paths.iter().map(|path| path.to_string_lossy().into_owned());
                paths.collect()
            };
            Ok(Worktree {
                head: changes.head,
                dirty: named(changes.dirty),
                moved: named(changes.moved),
            })
        })
    }

    fn idle_stop(&self, work: Box<dyn FnOnce() -> BoxFuture<()> + Send>) -> FuncTimer {
        let (life, after) = match self.d.upgrade() {
            Some(d) => (d.life.clone(), d.code_nav_idle_stop()),
            None => (Lifetime::new(), Duration::ZERO),
        };
        life.after_func(&self.clock, CODE_NAV_IDLE_STOP_TIMER, after, work)
    }

    fn changed(&self, _: &Key, documents: Vec<String>) {
        let Some(d) = self.d.upgrade() else { return };
        d.clone().life.go("codeNavChanged", async move {
            let changed = d.desktops_files.tile_documents.bump(&documents).await;
            d.report_tile_documents(changed).await;
        });
    }

    fn logf(&self, line: &str) {
        if let Some(d) = self.d.upgrade() {
            d.logf(line);
        }
    }
}

fn setting_key(origin: &str, language: &str) -> String {
    format!("code_navigation_{origin}_{language}")
}

fn review_file_paths(bundle: &ReviewBundle) -> impl Iterator<Item = &str> {
    let stops = bundle.stops.iter().map(|stop| stop.path.as_str());
    stops.chain(bundle.files.iter().map(|file| file.path.as_str()))
}

fn code_nav_files(bundle: &ReviewBundle) -> Vec<String> {
    let paths = review_file_paths(bundle);
    let paths = paths.map(|path| filepath::join(&[&bundle.repository, path]));
    paths.collect()
}

fn started_at(status: &Status) -> Option<String> {
    status.started_at.map(golang::rfc3339_nano)
}

/// The states in the order in which a review shows them.
fn rank(state: State) -> u8 {
    match state {
        State::Failed => 0,
        State::Missing => 1,
        State::Starting => 2,
        State::Ready => 3,
    }
}

fn filled(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}

#[derive(Debug, PartialEq)]
struct Identifier {
    name: String,
    /// Counted in UTF-16 units, as language servers do.
    character: i64,
}

fn identifiers(line: &str) -> Vec<Identifier> {
    let mut found: Vec<Identifier> = Vec::new();
    let (mut character, mut within) = (0, false);
    for c in line.chars() {
        let starts = text::is_letter(c) || c == '_';
        if within && (starts || text::is_digit(c)) {
            found
                .iter_mut()
                .last()
                .into_iter()
                .for_each(|last| last.name.push(c));
        } else if starts {
            found.push(Identifier {
                name: c.into(),
                character,
            });
            within = true;
        } else {
            within = false;
        }
        character += c.len_utf16() as i64;
    }
    found
}

fn code_nav_locations(
    fs: &Fs,
    repository: &str,
    locations: Vec<codenav::Location>,
) -> Vec<CodeNavLocation> {
    let mut files: HashMap<String, Vec<String>> = HashMap::new();
    let locations = locations.into_iter().map(|at| {
        let lines = files.entry(at.path.clone()).or_insert_with(|| {
            let content = fs.read(&at.path).unwrap_or_default();
            if content.len() as u64 > review::MAX_STOP_FILE_BYTES {
                return Vec::new();
            }
            let content = golang::tolerant_text(&content);
            content.split('\n').map(str::to_owned).collect()
        });
        let line = usize::try_from(at.line - 1).ok();
        let text = line.and_then(|line| lines.get(line));
        let within = filepath::rel(repository, &at.path).ok();
        let within = within.filter(|path| filepath::is_local(path));
        CodeNavLocation {
            line: at.line,
            character: at.character,
            end_line: at.end_line,
            end_character: at.end_char,
            outside: within.is_none(),
            path: within.unwrap_or(at.path),
            text: text.map_or("", |text| text.trim_end_matches('\r')).into(),
        }
    });
    locations.collect()
}

fn definition_elsewhere(
    locations: Vec<CodeNavLocation>,
    path: &str,
    line: i64,
    character: i64,
) -> Option<CodeNavLocation> {
    let mut locations = locations.into_iter();
    locations.find(|at| {
        let own = at.path == path
            && (at.line, at.end_line) == (line, line)
            && (at.character..=at.end_character).contains(&character);
        !own
    })
}

fn is_program_name(name: &str) -> bool {
    filepath::is_local(name) && !name.contains('/')
}

impl Daemon {
    fn code_nav_dir(&self, within: &[&str]) -> String {
        let folder = &self.desktops_files.code_nav.folder;
        filepath::join(&[&[&folder[..]], within].concat())
    }

    fn code_nav_idle_stop(&self) -> Duration {
        let set = self.setting(&setting::CODE_NAV_IDLE_STOP);
        let (least, most) = IDLE_STOP_BOUNDS;
        let seconds = set.trim().parse().ok();
        let seconds = seconds.filter(|seconds| (least..=most).contains(seconds));
        Duration::from_secs(seconds.unwrap_or(IDLE_STOP_DEFAULT) as u64)
    }

    async fn code_nav_definitions(&self, repository: &str) -> Definitions {
        let mut definitions = builtins();
        let git = &self.repositories.git;
        let origin = git.repository_origin(REVIEW, repository).await;
        for (language, set) in self.code_nav_set_definitions(&origin) {
            if let Ok(definition) = parse_definition(&set) {
                definitions.0.insert(language, definition);
            }
        }
        definitions
    }

    fn code_nav_set_definitions(&self, origin: &str) -> BTreeMap<String, String> {
        if origin.is_empty() {
            return BTreeMap::new();
        }
        let prefix = setting_key(origin, "");
        let stored = self.stored_setting_values().into_iter();
        let set = stored.filter_map(|(key, value)| {
            let language = key.strip_prefix(&prefix)?;
            let names = !language.is_empty() && !language.contains('_');
            (names && !value.trim().is_empty()).then(|| (language.to_owned(), value))
        });
        set.collect()
    }

    /// Starts the servers that the shown review needs, and says in it how they are.
    pub(super) async fn need_code_navigation(
        &self,
        ctx: &CancelCtx,
        document: &str,
        bundle: &mut ReviewBundle,
    ) {
        if bundle.repository.is_empty() {
            return;
        }
        let servers = &self.desktops_files.code_nav.servers;
        let files = code_nav_files(bundle);
        let needed = servers
            .need(ctx, document, &bundle.repository, &files)
            .await;
        self.release_unless_shown(document).await;
        let mut languages: BTreeMap<String, (Reverse<u8>, ReviewNavigation)> = BTreeMap::new();
        for need in needed {
            let status = servers.state(&need.key);
            let ranked = Reverse(rank(status.state));
            let shown = languages.get(&need.key.language);
            if shown.is_some_and(|(shown, _)| *shown >= ranked) {
                continue;
            }
            let file = filepath::rel(&bundle.repository, &need.file);
            let navigation = ReviewNavigation {
                language: need.key.language.clone(),
                state: status.state.as_str().into(),
                detail: filled(&status.detail),
                started_at: started_at(&status),
                file: file.unwrap_or_default(),
                ..ReviewNavigation::default()
            };
            languages.insert(need.key.language, (ranked, navigation));
        }
        let definitions = self.code_nav_definitions(&bundle.repository).await;
        for stop in &mut bundle.stops {
            let served = definitions.language_of(&stop.path);
            let language = served.map(|(language, _)| language);
            let language = language.or_else(|| definitions.undefined_language_of(&stop.path));
            if let Some(language) = language {
                stop.language = Some(language.into());
            }
        }
        for file in review_file_paths(bundle) {
            let Some(language) = definitions.undefined_language_of(file) else {
                continue;
            };
            languages.entry(language.into()).or_insert_with(|| {
                let navigation = ReviewNavigation {
                    language: language.into(),
                    state: State::Missing.as_str().into(),
                    detail: Some(no_definition(language)),
                    file: file.into(),
                    ..ReviewNavigation::default()
                };
                (Reverse(rank(State::Missing)), navigation)
            });
        }
        let navigation = languages.into_values().map(|(_, navigation)| navigation);
        bundle.navigation = navigation.collect();
    }

    async fn release_unless_shown(&self, document: &str) {
        if self.desktops_files.tile_documents.version(document).await == 0 {
            self.desktops_files.code_nav.servers.release(document);
        }
    }

    pub(super) fn release_code_navigation(&self, document: &str) {
        let code_nav = &self.desktops_files.code_nav;
        code_nav.servers.release(document);
        code_nav.outside.forget(document);
    }

    /// Starts the servers of a review that the user is about to open.
    pub(super) fn warm_code_navigation(self: &Arc<Self>, by: String, document: String) {
        let d = self.clone();
        self.life.go("warmCodeNavigation", async move {
            let Ok(profile) = d.session_notebook_profile(&by).await else {
                return;
            };
            let Ok(content) = d.read_markdown_for(&profile, &document).await else {
                return;
            };
            let content = golang::tolerant_text(&content);
            let resolved = d.resolve_review(d.life.ctx(), &document, &content).await;
            if let Ok(bundle) = resolved
                && !bundle.repository.is_empty()
            {
                let files = code_nav_files(&bundle);
                let servers = &d.desktops_files.code_nav.servers;
                servers
                    .need(d.life.ctx(), "", &bundle.repository, &files)
                    .await;
            }
        });
    }

    async fn answer_code_nav(
        self: Arc<Self>,
        ctx: CancelCtx,
        msg: CodeNavMessage,
    ) -> Result<CodeNavResultMessage, PartError> {
        let reading = self.review_document_here(&msg.profile_id, &msg.document);
        let content = reading.await?;
        let document = filepath::clean(&msg.document);
        let repository = review::repository(&content).ok_or(NO_REPOSITORY)?;
        let path = self.code_nav_path(&document, &repository, &msg.path)?;
        let question = Question::parse(&msg.kind);
        let (ctx, _done) = ctx.with_timeout(REQUEST_TRIPWIRE);
        let shown = self.desktops_files.tile_documents.version(&document).await > 0;
        let needer = if shown { &document[..] } else { "" };
        let code_nav = &self.desktops_files.code_nav;
        let (line, character) = (msg.line, msg.character);
        let asking =
            code_nav
                .servers
                .ask(&ctx, needer, &repository, &path, line, character, question?);
        let (answer, asked) = asking.await;
        if shown {
            self.release_unless_shown(needer).await;
        }
        asked.map_err(|err| match err {
            AskError::Ended(CtxError::DeadlineExceeded) => format!(
                "{} did not answer within {} (codeNavRequestTripwire); `attn nav status` shows what it is doing",
                answer.program,
                golang::duration_string(REQUEST_TRIPWIRE)
            ),
            err => err.to_string(),
        })?;
        let mut result = CodeNavResultMessage {
            success: true,
            language: Some(answer.language),
            text: filled(&answer.text),
            ..CodeNavResultMessage::default()
        };
        if msg.kind != "hover" {
            let found = answer.locations;
            let locations = outside(move |fs| code_nav_locations(fs, &repository, found)).await;
            for location in locations.iter().filter(|location| location.outside) {
                code_nav.outside.allow(&document, &location.path);
            }
            result.locations = Some(locations);
        }
        Ok(result)
    }

    fn code_nav_path(
        &self,
        document: &str,
        repository: &str,
        path: &str,
    ) -> Result<String, String> {
        if filepath::is_abs(path) {
            let clean = filepath::clean(path);
            let outside = &self.desktops_files.code_nav.outside;
            return match outside.allowed(document, &clean) {
                true => Ok(clean),
                false => Err(format!(
                    "{path} is outside the review's repository {repository}; the reader opens an outside file only after a definition or use named it"
                )),
            };
        }
        match filepath::is_local(path) {
            true => Ok(filepath::join(&[repository, path])),
            false => Err(format!(
                "{path} is not a path inside the review's repository {repository}"
            )),
        }
    }

    async fn code_nav(self: Arc<Self>, from: From<Self>, msg: CodeNavMessage) {
        let (request_id, asked) = (msg.request_id.clone(), msg.profile_id.clone());
        let host = msg.host.clone().unwrap_or_default();
        let answered = self.call_for_shown_profile(&from.profile, &asked, msg);
        let mut result: CodeNavResultMessage = match answered.await {
            Ok(result) => result,
            Err(err) => CodeNavResultMessage {
                error: Some(self.tile_document_error(&host, &err).await),
                ..CodeNavResultMessage::default()
            },
        };
        result.request_id = request_id;
        self.send_to_client(&from.client, &result);
    }

    async fn repository_root(&self, ctx: &CancelCtx, dir: &str) -> Result<String, String> {
        self.in_review(ctx, |ctx, client| async move {
            let root = client.repo_root(&ctx, dir).await;
            root.map_err(|err| err.to_string())
        })
        .await
    }

    pub(super) async fn caller_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        given: &str,
    ) -> Result<String, HandlerError> {
        if given.is_empty() {
            return Ok(self.caller_folder(caller).await.0);
        }
        let asked = caller_file("repository", given);
        Ok(self.caller_path(ctx, caller, asked).await?.0)
    }

    async fn run_nav_check(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: NavCheckArgs,
    ) -> Result<Then, HandlerError> {
        let Some((file, line)) = args.at.rsplit_once(':') else {
            return Err(usage("expected <path>:<line>").into());
        };
        let Ok(line) = line.parse() else {
            return Err(usage(format!("{line} is not a line number")).into());
        };
        let bound = if args.wait {
            REQUEST_TRIPWIRE
        } else {
            TOOL_BOUND
        };
        let repository = self
            .caller_repository(&ctx, &caller, &args.repository)
            .await?;
        let checked = self.check_code_nav(&ctx, &repository, file, line, bound);
        let checked = checked.await;
        Then::answer(&checked.map_err(|err| format!("nav check: {err}"))?)
    }

    async fn check_code_nav(
        &self,
        ctx: &CancelCtx,
        repository: &str,
        file: &str,
        line: i64,
        bound: Duration,
    ) -> Result<CodeNavCheckResult, String> {
        let repository = self.repository_root(ctx, repository).await?;
        let path = filepath::join(&[&repository, file]);
        let named = path.clone();
        let content = outside(move |fs| fs.read(&named)).await;
        let content = content.map_err(|err| format!("open {path}: {}", os_error(&err)))?;
        let content = golang::tolerant_text(&content);
        let lines: Vec<&str> = content.split('\n').collect();
        let asked = usize::try_from(line - 1).ok();
        let Some(text) = asked.and_then(|line| lines.get(line)) else {
            let count = lines.len();
            return Err(format!(
                "{file} has {count} lines; ask about a line from 1 to {count}"
            ));
        };
        let mut result = CodeNavCheckResult::default();
        let (ctx, _done) = ctx.with_timeout(bound);
        let started = std::time::Instant::now();
        let elapsed = || started.elapsed().as_millis() as i64;
        let servers = &self.desktops_files.code_nav.servers;
        for Identifier { name, character } in identifiers(text) {
            result.tried.push(name.clone());
            let question = Question::Definition;
            let asking = servers.ask(&ctx, "", &repository, &path, line, character, question);
            let (answer, asked) = asking.await;
            (result.language, result.program) = (answer.language, answer.program);
            let program = &result.program;
            match asked {
                Ok(()) => {}
                Err(AskError::Ended(CtxError::DeadlineExceeded)) if bound < REQUEST_TRIPWIRE => {
                    result.starting = Some(true);
                    result.elapsed_ms = elapsed();
                    return Ok(result);
                }
                Err(AskError::Ended(CtxError::DeadlineExceeded)) => {
                    let limit = golang::duration_string(REQUEST_TRIPWIRE);
                    return Err(format!(
                        "{program} did not answer within {limit} (codeNavRequestTripwire)"
                    ));
                }
                Err(err @ AskError::NoLanguage(_)) => {
                    return Err(err.to_string());
                }
                Err(err) => return Err(format!("{program}: {err}")),
            }
            let (root, found) = (repository.clone(), answer.locations);
            let locations = outside(move |fs| code_nav_locations(fs, &root, found)).await;
            if let Some(location) = definition_elsewhere(locations, file, line, character) {
                (result.name, result.location) = (Some(name), Some(location));
                break;
            }
        }
        result.elapsed_ms = elapsed();
        if result.location.is_none() {
            return Err(format!(
                "no name on {file}:{line} has a definition the server could find (asked about {})",
                result.tried.join(", ")
            ));
        }
        Ok(result)
    }

    async fn run_nav_status(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: NavStatusArgs,
    ) -> Result<Then, HandlerError> {
        let given = self.caller_repository(&ctx, &caller, &args.repository);
        let given = given.await?;
        let bin_dir = self.code_nav_dir(&["bin"]);
        let mut result = CodeNavStatusResult {
            bin_dir: bin_dir.clone(),
            ..CodeNavStatusResult::default()
        };
        let repository = self.repository_root(&ctx, &given).await;
        if let (Ok(repository), false) = (repository, given.is_empty()) {
            let git = &self.repositories.git;
            let origin = git.repository_origin(REVIEW, &repository).await;
            result.origin = filled(&origin);
            let mut set = self.code_nav_set_definitions(&origin);
            let definitions = self.code_nav_definitions(&repository).await;
            for (language, definition) in definitions.0 {
                let (source, setting_key, shown) = match set.remove(&language) {
                    Some(value) => ("setting", Some(setting_key(&origin, &language)), value),
                    None => ("built-in", None, golang::json(&definition)?),
                };
                let (bin_dir, program) = (bin_dir.clone(), definition.command[0].clone());
                let (program, missing) =
                    match outside(move |fs| locate(fs, &bin_dir, &program)).await {
                        Ok(program) => (Some(program), None),
                        Err(missing) => (None, Some(missing.to_string())),
                    };
                result.languages.push(CodeNavLanguage {
                    language,
                    source: source.into(),
                    setting_key,
                    definition: shown,
                    program,
                    missing,
                });
            }
        }
        for running in self.desktops_files.code_nav.servers.running() {
            let pid = running.pid;
            let process = match pid {
                1.. => attn_rt::files::run(move |fs| diag::read_process(fs, pid)).await,
                _ => None,
            };
            result.servers.push(CodeNavServer {
                language: running.key.language,
                folder: running.key.folder,
                program: running.program,
                pid: pid.into(),
                state: running.status.state.as_str().into(),
                detail: filled(&running.status.detail),
                started_at: started_at(&running.status),
                needed_by: running.needers,
                rss_bytes: process.map(|process| process.resident_bytes as i64),
            });
        }
        Then::answer(&result)
    }

    async fn run_nav_link(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: NavLinkArgs,
    ) -> Result<Then, HandlerError> {
        let asked = caller_file("program", &args.program);
        let (program, _) = self.caller_path(&ctx, &caller, asked).await?;
        let target = filepath::clean(&program);
        let bin_dir = self.code_nav_dir(&["bin"]);
        let linked = outside(move |fs| link_program(fs, &bin_dir, &target, &args)).await;
        Then::answer(&linked.map_err(|err| format!("nav link: {err}"))?)
    }

    async fn run_nav_unlink(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: NavUnlinkArgs,
    ) -> Result<Then, HandlerError> {
        let name = args.name;
        if !is_program_name(&name) {
            let named = quote(&name);
            return Err(format!("nav unlink: {named} is not a program name").into());
        }
        let path = self.code_nav_dir(&["bin", &name]);
        let link = path.clone();
        let removed = outside(move |fs| fs.remove_file(&link)).await;
        removed.map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => format!(
                "nav unlink: nothing is linked as {name} in {}; `attn nav status` lists what is",
                self.code_nav_dir(&["bin"])
            ),
            _ => format!("nav unlink: remove {path}: {}", os_error(&err)),
        })?;
        Then::answer(&CodeNavLinkResult {
            name,
            path,
            ..CodeNavLinkResult::default()
        })
    }

    async fn run_nav_define(
        self: &Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        repository: &str,
        language: &str,
        definition: &str,
    ) -> Result<Then, HandlerError> {
        let repository = self.caller_repository(&ctx, &caller, repository).await?;
        let defined = self.define_code_nav(&ctx, &repository, language, definition);
        let defined = defined.await;
        Then::answer(&defined.map_err(|err| format!("nav set: {err}"))?)
    }

    async fn define_code_nav(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        repository: &str,
        given: &str,
        definition: &str,
    ) -> Result<CodeNavDefineResult, String> {
        let language = given.trim();
        let named = |c: char| text::is_lower(c) || text::is_digit(c) || c == '-';
        if language.is_empty() || !language.chars().all(named) {
            let given = quote(given);
            return Err(format!(
                "language {given} must be lowercase letters, digits and dashes, such as java"
            ));
        }
        let repository = self.repository_root(ctx, repository).await?;
        let git = &self.repositories.git;
        let origin = git.repository_origin(REVIEW, &repository).await;
        if origin.is_empty() {
            return Err(self.origin_without_identity(ctx, &repository).await);
        }
        let key = setting_key(&origin, language);
        let value = match definition.trim() {
            "" if !self
                .code_nav_set_definitions(&origin)
                .contains_key(language) =>
            {
                return Err(format!(
                    "no definition of {language} is set for {origin}; `attn nav status` lists them"
                ));
            }
            "" => String::new(),
            definition => {
                golang::json(&parse_definition(definition)?).map_err(|err| err.to_string())?
            }
        };
        let change = SetSettingMessage {
            key: key.clone(),
            value: value.clone(),
            ..SetSettingMessage::default()
        };
        let set = self.set_setting(ctx, change).await;
        set.map_err(|err| err.to_string())?;
        Ok(CodeNavDefineResult {
            key,
            origin,
            definition: filled(&value),
        })
    }

    async fn origin_without_identity(&self, ctx: &CancelCtx, repository: &str) -> String {
        let origin = self.in_review(ctx, |ctx, client| async move {
            let args = ["remote", "get-url", "origin"];
            let asking = client.output(&ctx, Operation::Metadata, repository, &args);
            asking
                .await
                .map(drop)
                .map_err(|failed| failed.error.to_string())
        });
        match origin.await {
            Err(_) => format!(
                "{repository} has no origin remote; a server definition is keyed by the origin, so outposts with a clone find it"
            ),
            Ok(()) => format!(
                "the origin of {repository} is not host/owner/name, such as github.com/acme/shop; a server definition is keyed by the repository's identity, so outposts with a clone find it"
            ),
        }
    }
}

fn link_program(
    fs: &Fs,
    bin_dir: &str,
    target: &str,
    args: &NavLinkArgs,
) -> Result<CodeNavLinkResult, String> {
    use std::os::unix::fs::PermissionsExt;
    let found = fs.metadata(target);
    if !filepath::is_abs(target) {
        return Err(format!("{} is not an absolute path", args.program));
    }
    let info = found.map_err(|err| format!("stat {target}: {}", os_error(&err)))?;
    if info.is_dir() || info.permissions().mode() & 0o111 == 0 {
        return Err(format!("{target} is not an executable file"));
    }
    let name = match &args.as_[..] {
        "" => filepath::base(target),
        name => name,
    };
    if !is_program_name(name) {
        return Err(format!("{} is not a program name", quote(name)));
    }
    let link = filepath::join(&[bin_dir, name]);
    filepath::mkdir_all(fs, bin_dir, 0o755).map_err(|err| err.to_string())?;
    let _ = fs.remove_file(&link);
    fs.symlink(target, &link)
        .map_err(|err| format!("symlink {target} {link}: {}", os_error(&err)))?;
    Ok(CodeNavLinkResult {
        name: name.into(),
        path: link,
        target: Some(target.into()),
    })
}

#[cfg(test)]
mod tests {
    use super::identifiers;

    #[test]
    fn a_line_names_its_identifiers_where_a_language_server_counts_them() {
        let found = identifiers("let 𝒳y = größe_2 + 3x;");
        let found: Vec<_> = found
            .iter()
            .map(|at| (&at.name[..], at.character))
            .collect();
        assert_eq!(found, [("let", 0), ("𝒳y", 4), ("größe_2", 10), ("x", 21)]);
    }
}
