use std::rc::Rc;

use attn_protocol::FileAddress;
use attn_protocol::go_values::{IMAGE_FILE_TYPES, MARKDOWN_FILE_TYPES};
use attn_term::links::{looks_like_path, split_line_col};
use percent_encoding::percent_decode_str;
use rune::{Mods, PointerPress, PopupItem, PopupMenu, Tx};

use crate::State;
use crate::files::{
    self,
    place::{self, From, Thing},
};
use crate::references::{self, Hit, Subject, Text};

use super::ids::{self, Mention};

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
    Some(Target::Local(normalized(without_line(&joined))))
}

pub(crate) fn line_of(href: &str) -> Option<u32> {
    match href.trim().split_once('#') {
        Some((_, fragment)) => {
            let line = fragment.strip_prefix('L')?;
            let digits = line.find(|c: char| !c.is_ascii_digit());
            line[..digits.unwrap_or(line.len())].parse().ok()
        }
        None => split_line_col(href.trim()).map(|(_, line, _)| line),
    }
}

/// The second a link to a recording starts at, as `#t=450` writes it.
pub(crate) fn start_of(href: &str) -> Option<f64> {
    let (_, fragment) = href.trim().split_once('#')?;
    let start: f64 = fragment.strip_prefix("t=")?.parse().ok()?;
    (start.is_finite() && start >= 0.0).then_some(start)
}

pub(crate) fn without_line(path: &str) -> &str {
    split_line_col(path).map_or(path, |(path, ..)| path)
}

pub(crate) fn is_image(path: &str) -> bool {
    is_one_of(path, IMAGE_FILE_TYPES)
}

pub(crate) fn is_markdown(path: &str) -> bool {
    is_one_of(path, MARKDOWN_FILE_TYPES)
}

pub(crate) fn is_one_of(path: &str, types: &[&str]) -> bool {
    extension(path).is_some_and(|e| types.contains(&e.as_str()))
}

pub(crate) struct Verdict {
    pub(crate) help: Option<String>,
    pub(crate) follows: bool,
}

fn verdict(target: Option<&Target>, away: Option<&str>) -> Verdict {
    let help = match target {
        Some(Target::Local(path)) => {
            let file = files::brought_name(path).unwrap_or(path);
            Some(away.map_or_else(|| file.to_owned(), |machine| format!("{file} on {machine}")))
        }
        _ => None,
    };
    Verdict {
        help,
        follows: target.is_some(),
    }
}

#[derive(Clone, Hash)]
pub(crate) struct Document {
    pub(crate) path: String,
    pub(crate) session: Option<String>,
    pub(crate) host: Option<String>,
    pub(crate) away: Option<String>,
    pub(crate) view: String,
    pub(crate) opens_seed: Option<fn(&mut State, &str, &From, &mut Tx)>,
    pub(crate) seed: Option<String>,
    pub(crate) part: Option<usize>,
    pub(crate) ids: ids::Ids,
    pub(crate) ask: Option<String>,
    pub(crate) placed: Vec<Placed>,
    pub(crate) notebook_root: Option<String>,
    pub(crate) from: From,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Placed {
    pub(crate) href: String,
    pub(crate) path: String,
    pub(crate) host: Option<String>,
    pub(crate) away: Option<String>,
}

impl Document {
    pub(crate) fn verdict(&self, href: &str) -> Verdict {
        if let Some(mention) = ids::mention(href) {
            return Verdict {
                help: None,
                follows: self.ids.mark(&mention).is_some(),
            };
        }
        if let Some(seed) = self.seed(href) {
            return Verdict {
                help: Some(format!("Open {seed}")),
                follows: true,
            };
        }
        if let Some(file) = self.seed_file(href) {
            return Verdict {
                help: Some(decoded(&file)),
                follows: true,
            };
        }
        if let Some(placed) = self.placed(href) {
            return verdict(
                Some(&Target::Local(without_line(&placed.path).to_owned())),
                placed.away.as_deref(),
            );
        }
        verdict(
            resolve_with_root(&self.path, self.notebook_root.as_deref(), href).as_ref(),
            self.away.as_deref(),
        )
    }

    fn copied(&self, href: &str) -> String {
        if let Some(mention) = ids::mention(href) {
            return mention.id().to_owned();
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

    fn file(&self, href: &str) -> Option<FileAddress> {
        if let (Some(seed), Some(file)) = (&self.seed, self.seed_file(href)) {
            return Some(files::of_seed(seed.clone(), decoded(&file)));
        }
        if let Some(placed) = self.placed(href) {
            let path = without_line(&placed.path).to_owned();
            return Some(files::on_machine(placed.host.clone(), path));
        }
        match resolve_with_root(&self.path, self.notebook_root.as_deref(), href)? {
            Target::Local(path) => Some(files::on_machine(self.host.clone(), path)),
            _ => None,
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
    let target = target.split_once('#').map_or(target, |(file, _)| file);
    if target.is_empty() || scheme(target).is_some() || target.contains(['/', '\\', '?']) {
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

pub(crate) fn wants_browser_tile(held: Mods) -> bool {
    held.cmd && held.shift
}

/// Opens `url`, pressed or typed with `held`, in attn's browser tile with ⌘⇧ and in the default
/// browser otherwise.
pub(crate) fn open_held(state: &mut State, url: &str, held: Mods, tx: &mut Tx) {
    open_external(state, url, wants_browser_tile(held), tx);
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
    let browser = match (wants_browser_tile(tx.mods()), tx.mods().cmd) {
        (true, _) => Browser::Tile,
        (false, true) => Browser::Default,
        (false, false) => Browser::Usual,
    };
    follow_as(state, document, href, browser, tx);
}

fn follow_as(state: &mut State, document: &Document, href: &str, browser: Browser, tx: &mut Tx) {
    if let Some(mention) = ids::mention(href) {
        match (mention, document.opens_seed) {
            (Mention::Subject(Subject::Seed(seed)), Some(open)) => {
                open(state, &seed, &document.from, tx)
            }
            (mention, _) => ids::open(state, href, mention, document.from.clone(), tx),
        }
        return;
    }
    if let Some(seed) = document.seed(href)
        && let Some(open) = document.opens_seed
    {
        open(state, &seed, &document.from, tx);
        return;
    }
    if let Some(address) = document.file(href) {
        let link = files::Link {
            line: line_of(href),
            start: start_of(href),
            ask: document.ask.clone(),
            session: document.session.clone(),
            from: document.from.clone(),
            ..files::Link::to(address)
        };
        return files::open(state, link, tx);
    }
    match resolve_with_root(&document.path, document.notebook_root.as_deref(), href) {
        Some(Target::Fragment(fragment)) => {
            let id = decoded(&fragment);
            tx.scroll_key_to(format!("{}/{id}", document.view), 0.0);
        }
        Some(Target::Artifact { id, state: at }) if browser == Browser::Usual => {
            place::show(state, Thing::Artifact { id, at }, document.from.clone(), tx)
        }
        Some(Target::Artifact { id, state: at }) => {
            crate::artifact::open_in_browser(state, &id, at.as_deref(), tx)
        }
        Some(Target::Surface { id }) => {
            place::show(state, Thing::Surface(id), document.from.clone(), tx)
        }
        Some(Target::External(url)) if is_web(&url) && browser == Browser::Usual => {
            place::show(state, Thing::Web(url), document.from.clone(), tx)
        }
        Some(Target::External(url)) => open_external(state, &url, browser == Browser::Tile, tx),
        Some(Target::Local(_)) | None => {
            let said = format!("attn cannot open {}", href.trim());
            state.window.notify(said, tx)
        }
    }
}

pub(crate) type Follow = fn(&mut State, &Document, &str, &mut Tx);

impl Document {
    /// The seeds and agents its text names, which copy or open by the part of them pressed.
    pub(crate) fn references(&self) -> Text {
        let (opens_seed, from) = (self.opens_seed, self.from.clone());
        Text {
            ids: self.ids.clone(),
            from: self.from.clone(),
            opens: Rc::new(
                move |state: &mut State, href: &str, hit: &Hit, tx: &mut Tx| match (
                    &hit.target,
                    opens_seed,
                ) {
                    (Subject::Seed(seed), Some(open)) => open(state, seed, &from, tx),
                    (target, _) => {
                        ids::open_at(state, href, target.clone(), hit.words, from.clone(), tx)
                    }
                },
            ),
        }
    }

    fn reference(&self, href: &str) -> Option<Subject> {
        let bare = || self.seed(href).map(Subject::Seed);
        references::subject(href).or_else(bare)
    }
}

/// Acts on the link `href` of a text that takes part in copying ids, in the handler of a press on
/// it. Any other link is followed.
pub(crate) fn press(
    state: &mut State,
    document: &Document,
    text: Text,
    href: &str,
    follow: impl FnOnce(&mut State, &Document, &str, &mut Tx),
    tx: &mut Tx,
) {
    match document.reference(href) {
        Some(target) => text.press(href, target, tx),
        None => follow(state, document, href, tx),
    }
}

/// The menu of the link `href` of a text that takes part in copying ids.
pub(crate) fn press_menu(
    document: &Document,
    text: Text,
    href: &str,
    at: PointerPress,
    follow: Follow,
    tx: &mut Tx,
) {
    let named = document.reference(href);
    match named.filter(|_| document.verdict(href).follows) {
        Some(target) => text.menu(href, target, at, tx),
        None => menu(document, href, at, follow, tx),
    }
}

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
    match (&document.seed, document.seed_file(href)) {
        (Some(seed), Some(file)) => {
            files::copy_path(state, files::of_seed(seed.clone(), decoded(&file)), tx)
        }
        _ => tx.copy(document.copied(href)),
    }
}

pub(crate) fn open_path(
    state: &mut State,
    host: Option<String>,
    path: &str,
    from: From,
    tx: &mut Tx,
) {
    let link = files::Link::to(files::on_machine(host, normalized(path)));
    files::open(state, link.from(from), tx);
}

pub(crate) fn scheme(href: &str) -> Option<&str> {
    if split_line_col(href).is_some_and(|(path, ..)| looks_like_path(path)) {
        return None;
    }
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
    let path = without_line(&path);
    Some(normalized(&if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    }))
}

fn path_part(href: &str) -> &str {
    href.find(['?', '#']).map_or(href, |at| &href[..at])
}

pub(super) fn decoded(text: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_to_a_file_keeps_its_path_and_gives_the_line_it_names() {
        for (href, path, line) in [
            ("main.go", "/shop/src/main.go", None),
            ("main.go:12", "/shop/src/main.go", Some(12)),
            ("main.go:12:3", "/shop/src/main.go", Some(12)),
            ("main.go#L12", "/shop/src/main.go", Some(12)),
            ("../main.go#L12-L20", "/shop/main.go", Some(12)),
            ("/etc/Makefile:7", "/etc/Makefile", Some(7)),
            ("file:///etc/a%20b.conf:7", "/etc/a b.conf", Some(7)),
            ("plan.md#Later", "/shop/src/plan.md", None),
            ("plan.md#1-first", "/shop/src/plan.md", None),
        ] {
            let to = Some(Target::Local(path.to_owned()));
            assert_eq!(resolve("/shop/src/notes.md", href), to, "{href}");
            assert_eq!(line_of(href), line, "{href}");
        }
        for (href, to) in [
            (
                "http://localhost:3000",
                Some(Target::External("http://localhost:3000".into())),
            ),
            ("localhost:3000", None),
            ("tel:5551234", None),
        ] {
            assert_eq!(resolve("/shop/src/notes.md", href), to, "{href}");
        }
    }
}
