use std::path::Path;

use attn_protocol::go_values::{DOCUMENT_FILE_TYPES, IMAGE_FILE_TYPES, MARKDOWN_FILE_TYPES};
use attn_protocol::{OpenMarkdownMessage, SeedFileTargetMessage, SeedFileTargetResultMessage};
use percent_encoding::percent_decode_str;
use rune::{PointerPress, PopupItem, PopupMenu, Tx};

use crate::State;
use crate::file_openers::Openers;
use crate::requests::Answer;
use crate::terminal::Subject;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Fragment(String),
    External(String),
    Local(String),
    Artifact { id: String, state: Option<String> },
    Surface { id: String },
}

pub(crate) fn resolve(document: &str, href: &str) -> Option<Target> {
    resolve_with_root(document, None, href)
}

pub(crate) fn resolve_with_root(
    document: &str,
    notebook_root: Option<&str>,
    href: &str,
) -> Option<Target> {
    let href = href.trim();
    if href.is_empty() || href.starts_with("//") {
        return None;
    }
    if let Some(fragment) = href.strip_prefix('#') {
        return Some(Target::Fragment(fragment.to_owned()));
    }
    if let Some(scheme) = scheme(href) {
        return match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" | "mailto" => Some(Target::External(href.to_owned())),
            "file" => file_url_path(&href[scheme.len() + 1..]).map(Target::Local),
            "attn" => crate::artifact::link(href)
                .map(|(id, at)| Target::Artifact { id, state: at })
                .or_else(|| crate::surface::link(href).map(|id| Target::Surface { id })),
            _ => None,
        };
    }
    if document.is_empty() {
        return None;
    }
    let relative = decoded(path_part(href));
    let joined = if let Some(rest) = relative.strip_prefix('/') {
        match notebook_root {
            Some(root) => format!("{}/{rest}", root.trim_end_matches('/')),
            None => relative,
        }
    } else {
        let dir = document.rsplit_once('/').map_or("", |(dir, _)| dir);
        format!("{dir}/{relative}")
    };
    Some(Target::Local(normalized(&joined)))
}

pub(crate) fn is_safe_local(path: &str) -> bool {
    is_markdown(path) || is_image(path) || is_one_of(path, DOCUMENT_FILE_TYPES)
}

pub(crate) fn is_image(path: &str) -> bool {
    is_one_of(path, IMAGE_FILE_TYPES)
}

pub(crate) fn is_markdown(path: &str) -> bool {
    is_one_of(path, MARKDOWN_FILE_TYPES)
}

fn is_one_of(path: &str, types: &[&str]) -> bool {
    extension(path).is_some_and(|e| types.contains(&e.as_str()))
}

pub(crate) fn opens_here(path: &str, openers: &Openers) -> bool {
    is_safe_local(path) || openers.tile(path).is_some()
}

pub(crate) struct Verdict {
    pub(crate) help: Option<String>,
    pub(crate) follows: bool,
}

fn verdict(target: Option<&Target>, away: Option<&str>, openers: &Openers) -> Verdict {
    let follows = |help: Option<String>| Verdict {
        help,
        follows: true,
    };
    let shown = |help: Option<String>| Verdict {
        help,
        follows: false,
    };
    match (target, away) {
        (None, _) => shown(None),
        (
            Some(
                Target::Fragment(_)
                | Target::External(_)
                | Target::Artifact { .. }
                | Target::Surface { .. },
            ),
            _,
        ) => follows(None),
        (Some(Target::Local(path)), None) if opens_here(path, openers) => {
            follows(Some(path.clone()))
        }
        (Some(Target::Local(path)), None) => shown(Some(format!("Blocked local target: {path}"))),
        (Some(Target::Local(path)), Some(name)) if is_markdown(path) => {
            follows(Some(format!("{path} on {name}")))
        }
        (Some(Target::Local(path)), Some(name)) => shown(Some(format!(
            "{path} is on {name}; only markdown files open from there"
        ))),
    }
}

#[derive(Clone)]
pub(crate) struct Document {
    pub(crate) path: String,
    pub(crate) session: Option<String>,
    pub(crate) away: Option<Away>,
    pub(crate) view: String,
    pub(crate) opens_seed: Option<fn(&mut State, &str, &mut Tx)>,
    pub(crate) seed: Option<String>,
    pub(crate) part: Option<usize>,
    pub(crate) ids: crate::terminal::Known,
    pub(crate) openers: Openers,
    pub(crate) placed: Vec<Placed>,
    pub(crate) notebook_root: Option<String>,
    pub(crate) tile: Option<attn_client::TileKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Placed {
    pub(crate) href: String,
    pub(crate) path: String,
    pub(crate) host: Option<String>,
    pub(crate) away: Option<Away>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Away {
    pub(crate) host: Option<String>,
    pub(crate) name: String,
}

impl Away {
    pub(crate) fn of(machines: &crate::machine::Machines, host: Option<&str>) -> Option<Away> {
        let name = machines.away(host)?;
        Some(Away {
            host: host.filter(|h| !h.is_empty()).map(str::to_owned),
            name,
        })
    }
}

impl Document {
    pub(crate) fn verdict(&self, href: &str) -> Verdict {
        if super::ids::subject(href).is_some() {
            return Verdict {
                help: None,
                follows: true,
            };
        }
        if let Some(seed) = self.seed(href) {
            return Verdict {
                help: Some(format!("Open {seed}")),
                follows: true,
            };
        }
        if let Some(file) = self.seed_file(href) {
            let name = decoded(&file);
            return if opens_here(&name, &self.openers) {
                Verdict {
                    help: Some(name),
                    follows: true,
                }
            } else {
                Verdict {
                    help: Some(format!("Blocked seed file target: {file}")),
                    follows: false,
                }
            };
        }
        if let Some(placed) = self.placed(href) {
            return verdict(
                Some(&Target::Local(placed.path.clone())),
                placed.away.as_ref().map(|o| o.name.as_str()),
                &self.openers,
            );
        }
        verdict(
            resolve_with_root(&self.path, self.notebook_root.as_deref(), href).as_ref(),
            self.away.as_ref().map(|o| o.name.as_str()),
            &self.openers,
        )
    }

    fn copied(&self, href: &str) -> String {
        if let Some(subject) = super::ids::subject(href) {
            return match subject {
                Subject::Seed(id) | Subject::Session(id) => id,
            };
        }
        if let Some(seed) = self.seed(href) {
            return seed;
        }
        if let Some(placed) = self.placed(href) {
            return placed.path.clone();
        }
        match resolve_with_root(&self.path, self.notebook_root.as_deref(), href) {
            Some(Target::External(url)) => url,
            Some(Target::Local(path)) => path,
            _ => href.trim().to_owned(),
        }
    }

    fn placed(&self, href: &str) -> Option<&Placed> {
        self.placed.iter().find(|p| p.href == href)
    }

    pub(crate) fn picture(&self, src: &str) -> Option<String> {
        let path = match resolve_with_root(&self.path, self.notebook_root.as_deref(), src) {
            Some(Target::Local(file)) if !self.path.is_empty() => Some(file),
            Some(_) => None,
            None => self.seed_file(src),
        }?;
        is_image(&path).then_some(path)
    }

    fn seed_file(&self, target: &str) -> Option<String> {
        self.seed.as_ref()?;
        resolve(&self.path, target)
            .is_none()
            .then(|| seed_file(target))?
    }

    fn seed(&self, href: &str) -> Option<String> {
        self.opens_seed?;
        let id = decoded(href.trim());
        is_seed_id(&id).then_some(id)
    }
}

pub(crate) fn seed_file(target: &str) -> Option<String> {
    let target = target.trim();
    if target.is_empty() || scheme(target).is_some() || target.contains(['/', '\\', '?', '#']) {
        return None;
    }
    let name = percent_decode_str(target).decode_utf8().ok()?;
    (!name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\']))
        .then(|| target.to_owned())
}

pub(crate) fn is_web(url: &str) -> bool {
    crate::browser::is_web_url(url)
}

fn is_seed_id(text: &str) -> bool {
    text.strip_prefix("s-").is_some_and(|body| {
        body.len() == 6
            && body
                .bytes()
                .all(|b| b.is_ascii_digit() || (b.is_ascii_lowercase() && !b"ilou".contains(&b)))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Browser {
    Usual,
    Default,
    Tile,
}

pub(crate) fn wants_browser_tile(tx: &Tx) -> bool {
    let mods = tx.mods();
    mods.cmd && mods.shift
}

pub(crate) fn open_external(state: &mut State, url: &str, in_tile: bool, tx: &mut Tx) {
    if let Err(why) = hand_over(state, url, in_tile, tx) {
        state.window.notify(why, tx);
    }
}

/// Hands `url` to attn's browser tile on the current desktop when `in_tile` and attn shows web
/// pages, and to the default browser otherwise.
pub(crate) fn hand_over(
    state: &mut State,
    url: &str,
    in_tile: bool,
    tx: &mut Tx,
) -> Result<(), String> {
    if in_tile && is_web(url) && crate::browser::open_on_current_desktop(state, url.to_owned(), tx)
    {
        return Ok(());
    }
    tx.open_url(url)
        .map_err(|why| format!("Could not open {url}: {why}"))
}

pub(crate) fn follow(state: &mut State, document: &Document, href: &str, tx: &mut Tx) {
    follow_as(state, document, href, Browser::Usual, tx);
}

pub(crate) fn follow_pressed(state: &mut State, document: &Document, href: &str, tx: &mut Tx) {
    let browser = match (wants_browser_tile(tx), tx.mods().cmd) {
        (true, _) => Browser::Tile,
        (false, true) => Browser::Default,
        (false, false) => Browser::Usual,
    };
    follow_as(state, document, href, browser, tx);
}

fn follow_as(state: &mut State, document: &Document, href: &str, browser: Browser, tx: &mut Tx) {
    if let Some(target) = super::ids::subject(href) {
        match (target, document.opens_seed) {
            (Subject::Seed(seed), Some(open)) => open(state, &seed, tx),
            (target, _) => super::ids::open(state, target, tx),
        }
        return;
    }
    if let Some(seed) = document.seed(href)
        && let Some(open) = document.opens_seed
    {
        open(state, &seed, tx);
        return;
    }
    if !document.verdict(href).follows {
        return;
    }
    if let (Some(seed_id), Some(relative_target)) = (&document.seed, document.seed_file(href)) {
        let how = SeedFileOpens::of(&decoded(&relative_target), &state.readings.openers);
        let host = how.host(state);
        let beside = document.tile.clone();
        let request = SeedFile {
            seed_id: seed_id.clone(),
            relative_target,
            purpose: "link",
            verb: "open",
            host: host.clone(),
        };
        return request.ask(
            state,
            move |state, path, tx| {
                open_seed_path(state, how, path, host.as_deref(), beside.as_ref(), tx)
            },
            tx,
        );
    }
    if let Some(placed) = document.placed(href) {
        let placed = placed.clone();
        if placed.away.is_none() && open_in_tile(state, &placed.path, document.tile.as_ref(), tx) {
            return;
        }
        if is_markdown(&placed.path) {
            open_markdown(
                state,
                placed.path,
                placed.host,
                document.session.clone(),
                tx,
            );
        } else {
            open_file(
                state,
                placed.path,
                placed.away.as_ref(),
                document.session.clone(),
                tx,
            );
        }
        return;
    }
    let target = resolve_with_root(&document.path, document.notebook_root.as_deref(), href);
    if let (Some(Target::Local(path)), None) = (&target, &document.away)
        && open_in_tile(state, path, document.tile.as_ref(), tx)
    {
        return;
    }
    match (target, document.away.as_ref()) {
        (Some(Target::Fragment(fragment)), _) => {
            let id = decoded(&fragment);
            tx.scroll_key_to(format!("{}/{id}", document.view), 0.0);
        }
        (Some(Target::Artifact { id, state: at }), _) => match &document.tile {
            Some(tile) if browser == Browser::Usual => crate::artifact::tile::open_beside(
                state,
                tile.desktop.clone(),
                Some(tile.tile.clone()),
                id,
                at,
                tx,
            ),
            _ => crate::artifact::open(state, id, at, browser != Browser::Usual, tx),
        },
        (Some(Target::Surface { id }), _) => {
            if crate::asks::is_open(state) {
                crate::asks::panel::open(state, crate::asks::panel::Reference::Surface { id }, tx);
            } else {
                crate::surface::open_beside(state, document.tile.as_ref(), id, tx);
            }
        }
        (Some(Target::External(url)), _)
            if is_web(&url)
                && browser == Browser::Usual
                && crate::asks::panel::shows_web(state) =>
        {
            crate::asks::panel::open(state, crate::asks::panel::Reference::Web(url), tx)
        }
        (Some(Target::External(url)), _) => {
            open_external(state, &url, browser == Browser::Tile, tx)
        }
        (Some(Target::Local(path)), away) if is_markdown(&path) => {
            let host = match away {
                Some(away) => away.host.clone(),
                None if document.notebook_root.is_some() => None,
                None => crate::machine::Machines::of(&state.facts).app_host(),
            };
            open_markdown(state, path, host, document.session.clone(), tx)
        }
        (Some(Target::Local(path)), away) => {
            open_file(state, path, away, document.session.clone(), tx)
        }
        (None, _) => {}
    }
}

pub(crate) type Follow = fn(&mut State, &Document, &str, &mut Tx);

pub(crate) fn menu(document: &Document, href: &str, at: PointerPress, follow: Follow, tx: &mut Tx) {
    let web = match resolve(&document.path, href) {
        Some(Target::External(url)) if is_web(&url) => Some(Target::External(url)),
        Some(target @ Target::Artifact { .. }) => Some(target),
        _ => None,
    };
    let mut popup = PopupMenu::new()
        .item(PopupItem::new("open", "Open link").enabled(document.verdict(href).follows));
    if web.is_some() {
        popup = popup.item(PopupItem::new("open-default", "Open in default browser"));
    }
    if matches!(web, Some(Target::External(_))) && crate::browser::hosts_pages() {
        popup = popup.item(PopupItem::new("open-tile", "Open in browser tile"));
    }
    let popup = popup.item(PopupItem::new("copy", "Copy link"));
    let (document, href) = (document.clone(), href.to_owned());
    tx.popup_menu(
        popup,
        (at.x, at.y),
        move |state: &mut State, picked, tx| match (picked, &web) {
            (Some("open"), _) => follow(state, &document, &href, tx),
            (Some("open-default"), Some(Target::Artifact { id, state: at })) => {
                crate::artifact::open_in_browser(state, id, at.as_deref(), tx)
            }
            (Some("open-default"), Some(Target::External(url))) => {
                open_external(state, url, false, tx)
            }
            (Some("open-tile"), Some(Target::External(url))) => open_external(state, url, true, tx),
            (Some("copy"), _) => copy(state, &document, &href, tx),
            _ => {}
        },
    );
}

fn copy(state: &mut State, document: &Document, href: &str, tx: &mut Tx) {
    let (Some(seed_id), Some(relative_target)) = (&document.seed, document.seed_file(href)) else {
        return tx.copy(document.copied(href));
    };
    let request = SeedFile {
        seed_id: seed_id.clone(),
        relative_target,
        purpose: "file",
        verb: "copy",
        host: crate::machine::Machines::of(&state.facts).app_host(),
    };
    request.ask(
        state,
        |_, path, tx| {
            tx.copy(path);
            Ok(())
        },
        tx,
    );
}

struct SeedFile {
    seed_id: String,
    relative_target: String,
    purpose: &'static str,
    verb: &'static str,
    host: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeedFileOpens {
    ChosenTile,
    Reader,
    Gallery,
    DefaultApp,
}

impl SeedFileOpens {
    pub(crate) fn of(name: &str, openers: &Openers) -> SeedFileOpens {
        if openers.tile(name).is_some() {
            SeedFileOpens::ChosenTile
        } else if is_markdown(name) {
            SeedFileOpens::Reader
        } else if is_image(name) && !openers.chose_system(name) {
            SeedFileOpens::Gallery
        } else {
            SeedFileOpens::DefaultApp
        }
    }

    pub(crate) fn host(self, state: &State) -> Option<String> {
        match self {
            SeedFileOpens::Reader | SeedFileOpens::Gallery => None,
            SeedFileOpens::ChosenTile | SeedFileOpens::DefaultApp => {
                crate::machine::Machines::of(&state.facts).app_host()
            }
        }
    }
}

pub(crate) fn open_seed_path(
    state: &mut State,
    how: SeedFileOpens,
    path: String,
    host: Option<&str>,
    beside: Option<&attn_client::TileKey>,
    tx: &mut Tx,
) -> Result<(), String> {
    match how {
        SeedFileOpens::Reader => {
            open_markdown(state, path, None, None, tx);
            return Ok(());
        }
        SeedFileOpens::Gallery => {
            super::gallery::open_file(state, path, tx);
            return Ok(());
        }
        SeedFileOpens::ChosenTile | SeedFileOpens::DefaultApp => {}
    }
    if host.is_none() && open_in_tile(state, &path, beside, tx) {
        return Ok(());
    }
    if let Some(refusal) = crate::machine::Machines::of(&state.facts).refuse_open(&path, host) {
        return Err(refusal);
    }
    tx.open_uri(&attn_term::links::file_url(&path))
        .map_err(|why| format!("{path}: {why}"))
}

impl SeedFile {
    fn ask(
        self,
        state: &mut State,
        then: impl FnOnce(&mut State, String, &mut Tx) -> Result<(), String> + 'static,
        tx: &mut Tx,
    ) {
        let SeedFile {
            seed_id,
            relative_target,
            purpose,
            verb,
            host,
        } = self;
        state.ask(
            |request_id| SeedFileTargetMessage {
                seed_id,
                relative_target,
                purpose: purpose.into(),
                host,
                request_id,
                ..SeedFileTargetMessage::new()
            },
            move |state, answer: Answer, tx| {
                let done = answer
                    .outcome()
                    .and_then(|reply| {
                        reply
                            .parse::<SeedFileTargetResultMessage>()
                            .filter(|r| r.success)
                            .and_then(|r| r.result?.path)
                            .ok_or_else(|| "the daemon named no file".to_owned())
                    })
                    .and_then(|path| then(state, path, tx));
                if let Err(why) = done {
                    state
                        .window
                        .notify(format!("Could not {verb} the seed's file: {why}"), tx);
                }
            },
            tx,
        );
    }
}

pub(crate) fn open_markdown(
    state: &mut State,
    path: String,
    host: Option<String>,
    session: Option<String>,
    tx: &mut Tx,
) {
    if crate::asks::is_open(state) {
        let reference = crate::asks::panel::Reference::Markdown { host, path };
        crate::asks::panel::open(state, reference, tx);
    } else {
        crate::opener::open_markdown(state, path, host, session, tx);
    }
}

pub(crate) fn open_file(
    state: &mut State,
    path: String,
    away: Option<&Away>,
    session: Option<String>,
    tx: &mut Tx,
) {
    let Some(Away { host, name }) = away.cloned() else {
        let opened = safe_file(&path).and_then(|file| {
            tx.open_uri(&attn_term::links::file_url(&file.to_string_lossy()))
                .map_err(|why| why.to_string())
        });
        if let Err(why) = opened {
            state
                .window
                .notify(format!("Could not open {path}: {why}"), tx);
        }
        return;
    };
    let asked = path.clone();
    state.ask(
        |id| OpenMarkdownMessage {
            path: asked,
            host,
            session_id: session,
            request_id: Some(id),
            ..OpenMarkdownMessage::new()
        },
        move |state, answer: Answer, tx| {
            if let Err(why) = answer.outcome() {
                state
                    .window
                    .notify(format!("Could not open {path} from {name}: {why}"), tx);
            }
        },
        tx,
    );
}

pub(crate) fn open_in_tile(
    state: &mut State,
    path: &str,
    beside: Option<&attn_client::TileKey>,
    tx: &mut Tx,
) -> bool {
    let Some(opener) = state.readings.openers.tile(path).map(str::to_owned) else {
        return false;
    };
    match safe_file(path) {
        Ok(_) => crate::file_openers::show(state, &opener, path, beside, tx),
        Err(why) => state
            .window
            .notify(format!("Could not open {path}: {why}"), tx),
    }
    true
}

pub(crate) fn open_path(
    state: &mut State,
    path: &str,
    beside: Option<&attn_client::TileKey>,
    tx: &mut Tx,
) -> Result<(), String> {
    let path = normalized(path);
    let away = Away::of(&crate::machine::Machines::of(&state.facts), None);
    if away.is_none() && !opens_here(&path, &state.readings.openers) {
        return Err(match extension(&path) {
            Some(file_type) => format!("Nothing in attn opens .{file_type} files."),
            None => "Nothing in attn opens files without a type.".to_owned(),
        });
    }
    let verdict = verdict(
        Some(&Target::Local(path.clone())),
        away.as_ref().map(|a| a.name.as_str()),
        &state.readings.openers,
    );
    if !verdict.follows {
        return Err(verdict.help.unwrap_or_default());
    }
    if away.is_none() {
        safe_file(&path).map_err(|why| format!("Could not open {path}: {why}"))?;
        if open_in_tile(state, &path, beside, tx) {
            return Ok(());
        }
    }
    if is_markdown(&path) {
        crate::opener::open_markdown(state, path, None, None, tx);
    } else {
        open_file(state, path, away.as_ref(), None, tx);
    }
    Ok(())
}

fn safe_file(path: &str) -> Result<std::path::PathBuf, String> {
    let path = Path::new(path);
    let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if metadata.file_type().is_symlink() {
        return Err("attn opens no symbolic links here".into());
    }
    if !metadata.is_file() {
        return Err("it is not a regular file".into());
    }
    std::fs::canonicalize(path).map_err(|e| e.to_string())
}

fn scheme(href: &str) -> Option<&str> {
    let (scheme, _) = href.split_once(':')?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
    .then_some(scheme)
}

pub(crate) fn file_url(url: &str) -> Option<String> {
    let scheme = scheme(url).filter(|s| s.eq_ignore_ascii_case("file"))?;
    file_url_path(&url[scheme.len() + 1..])
}

fn file_url_path(rest: &str) -> Option<String> {
    let path = match rest.strip_prefix("//") {
        Some(authority_and_path) => {
            let (host, path) = authority_and_path
                .find('/')
                .map_or((authority_and_path, ""), |at| {
                    authority_and_path.split_at(at)
                });
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                return None;
            }
            path
        }
        None => rest,
    };
    let path = decoded(path_part(path));
    Some(normalized(&if path.starts_with('/') {
        path
    } else {
        format!("/{path}")
    }))
}

fn path_part(href: &str) -> &str {
    href.find(['?', '#']).map_or(href, |at| &href[..at])
}

fn decoded(text: &str) -> String {
    percent_decode_str(text).decode_utf8_lossy().into_owned()
}

fn normalized(path: &str) -> String {
    let mut steps: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').skip(1).collect();
    let last = segments.len().saturating_sub(1);
    for (i, segment) in segments.into_iter().enumerate() {
        match segment {
            "." => {}
            ".." => {
                steps.pop();
            }
            _ => steps.push(segment),
        }
        if i == last && matches!(segment, "." | "..") {
            steps.push("");
        }
    }
    format!("/{}", steps.join("/"))
}

fn extension(path: &str) -> Option<String> {
    let name = path.trim_end_matches('/').rsplit('/').next()?;
    let (_, extension) = name.rsplit_once('.')?;
    Some(extension.to_ascii_lowercase())
}
