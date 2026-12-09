//! Artifacts an ask links as `attn://artifact/<id>`: where a press opens one, and the versions
//! its agent publishes while a panel tab shows it, heard from the app's own daemon on one
//! `/events` stream per artifact.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::Tx;

use crate::State;

pub(crate) const SETTING: &str = "artifacts_enabled";
const OFF: &str =
    "Artifacts are off: turn them on in Settings › Agents and models › Session defaults";
/// The scheme the panel's page loads an artifact by, from a handler that asks the app's daemon.
pub(crate) const SCHEME: &str = "attn-artifact";

/// Whether `text` is an artifact's id, such as `art-m0qake`.
pub(crate) fn is_id(text: &str) -> bool {
    text.strip_prefix("art-").is_some_and(|body| {
        !body.is_empty()
            && body
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
    })
}

/// The artifact an `attn://artifact/<id>[#state]` link names, and the state it opens in.
pub(crate) fn link(href: &str) -> Option<(String, Option<String>)> {
    let rest = href.trim().strip_prefix("attn://artifact/")?;
    let (id, at) = split_state(rest);
    is_id(id).then(|| (id.to_owned(), at))
}

fn split_state(text: &str) -> (&str, Option<String>) {
    match text.split_once('#') {
        Some((before, at)) => (before, (!at.is_empty()).then(|| at.to_owned())),
        None => (text, None),
    }
}

fn fragment(at: Option<&str>) -> String {
    at.map(|at| format!("#{at}")).unwrap_or_default()
}

/// The address the panel's page loads artifact `id` at: its version `pinned`, or its latest
/// before one is pinned, in state `at`.
pub(crate) fn page_url(id: &str, pinned: Option<u32>, at: Option<&str>) -> String {
    let path = pinned.map(|n| format!("v/{n}")).unwrap_or_default();
    format!("{SCHEME}://{id}/{path}{}", fragment(at))
}

/// An artifact's address as the panel's page loads it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Page {
    pub(crate) id: String,
    pub(crate) version: Option<u32>,
    pub(crate) state: Option<String>,
}

/// The artifact, version and state the page address `url` names.
pub(crate) fn page(url: &str) -> Option<Page> {
    let rest = url.strip_prefix(SCHEME)?.strip_prefix("://")?;
    let (rest, state) = split_state(rest);
    let (id, path) = rest.split_once('/').unwrap_or((rest, ""));
    if !served(&format!("/{path}")) {
        return None;
    }
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let version = path.strip_prefix("v/").and_then(|n| n.parse().ok());
    is_id(id).then(|| Page {
        id: id.to_owned(),
        version,
        state,
    })
}

/// Whether the daemon serves an artifact's page at `path`: its latest version at `/` or one
/// version at `/v/<n>`, whatever query follows.
pub(crate) fn served(path: &str) -> bool {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    path == "/"
        || (path.strip_prefix("/v/"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `url` is an artifact's page address, which the Mac app's web view loads with a
/// configuration of its own.
pub(crate) fn is_page(url: &str) -> bool {
    page(url).is_some()
}

/// Opens artifact `id` in state `at` from a link: in the panel's page while Asks shows web
/// pages, else, or when `in_browser`, in the default browser.
pub(crate) fn open(
    state: &mut State,
    id: String,
    at: Option<String>,
    in_browser: bool,
    tx: &mut Tx,
) {
    if !on(state, tx) {
        return;
    }
    if !in_browser && super::panel::shows_web(state) {
        let reference = super::panel::Reference::Artifact { id, state: at };
        return super::panel::open(state, reference, tx);
    }
    open_in_browser(state, &id, at.as_deref(), tx);
}

/// Opens artifact `id` in state `at` in the default browser, at the address the app's daemon
/// serves it on.
pub(crate) fn open_in_browser(state: &mut State, id: &str, at: Option<&str>, tx: &mut Tx) {
    if !on(state, tx) {
        return;
    }
    let port = (state.daemon.daemon())
        .and_then(|daemon| daemon.rsplit_once(':'))
        .map(|(_, port)| port.to_owned());
    let opened = match port {
        Some(port) => {
            let url = format!("http://attn.{id}.localhost:{port}/{}", fragment(at));
            tx.open_url(&url).map_err(|why| why.to_string())
        }
        None => Err("not connected to the daemon".to_owned()),
    };
    if let Err(why) = opened {
        state
            .window
            .notify(format!("Could not open {id}: {why}"), tx);
    }
}

/// Whether artifacts are on; when they are off the person hears how to turn them on.
fn on(state: &mut State, tx: &mut Tx) -> bool {
    let on = crate::setting::on(&state.facts.settings, SETTING);
    if !on {
        state.window.notify(OFF.to_owned(), tx);
    }
    on
}

/// What the app's daemon said of each artifact a panel tab shows.
#[derive(Default)]
pub(crate) struct Feeds {
    wake: Option<rune::Waker>,
    heard: Option<(Sender<Said>, Receiver<Said>)>,
    by_id: HashMap<String, Feed>,
    /// Counts the streams opened, which names each.
    opened: u64,
    /// Counts the times the app's daemon link came back.
    links: u64,
}

/// One artifact's name, its latest version, whether its agent withdrew it and whether someone
/// receives comments on it, with the stream that tells, or none once that stream ended and waits
/// for the daemon link to come back.
pub(crate) struct Feed {
    pub(crate) name: Option<String>,
    pub(crate) latest: Option<u32>,
    pub(crate) withdrawn: bool,
    pub(crate) receiver: bool,
    held: Option<Held>,
}

/// An open stream: its name, the daemon link it opened under, and its socket, shut on drop so
/// its thread's read ends.
struct Held {
    at: u64,
    link: u64,
    socket: TcpStream,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

struct Said {
    id: String,
    at: u64,
    event: Event,
}

/// What a stream says: the artifact's name, whether someone receives comments, a version is the
/// latest, the artifact was withdrawn, or the stream ended.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Name(String),
    Receiver(bool),
    Version(u32),
    Withdrawn,
    Ended,
}

impl Feeds {
    /// Streams' threads call `wake` when they hear something.
    pub(crate) fn start(&mut self, wake: rune::Waker) {
        self.wake = Some(wake);
        self.heard = Some(channel());
    }

    pub(crate) fn of(&self, id: &str) -> Option<&Feed> {
        self.by_id.get(id)
    }

    /// The daemon link is back: each stream that ended under the link before opens again.
    pub(crate) fn reconnected(&mut self) {
        self.links += 1;
        self.by_id
            .retain(|_, feed| feed.held.is_some() || feed.withdrawn);
    }

    /// Takes what the streams said; true when it changed a feed.
    fn take_heard(&mut self) -> bool {
        let Feeds {
            heard: Some((_, heard)),
            by_id,
            links,
            ..
        } = self
        else {
            return false;
        };
        let mut changed = false;
        while let Ok(said) = heard.try_recv() {
            let Some(feed) = by_id.get_mut(&said.id) else {
                continue;
            };
            let Some(link) = (feed.held.as_ref())
                .filter(|held| held.at == said.at)
                .map(|held| held.link)
            else {
                continue;
            };
            match said.event {
                Event::Name(name) => feed.name = Some(name),
                Event::Receiver(receives) => feed.receiver = receives,
                Event::Version(n) => feed.latest = Some(n),
                Event::Withdrawn => {
                    feed.withdrawn = true;
                    feed.held = None;
                }
                Event::Ended if link < *links => {
                    by_id.remove(&said.id);
                }
                Event::Ended => feed.held = None,
            }
            changed = true;
        }
        changed
    }

    /// Holds a feed for each artifact in `wanted` and none other, opening streams from the
    /// daemon at `daemon`.
    fn keep(&mut self, wanted: HashSet<String>, daemon: Option<&str>) {
        self.by_id.retain(|id, _| wanted.contains(id));
        for id in wanted {
            if !self.by_id.contains_key(&id) {
                let held = self.subscribe(&id, daemon);
                let feed = Feed {
                    name: None,
                    latest: None,
                    withdrawn: false,
                    receiver: false,
                    held,
                };
                self.by_id.insert(id, feed);
            }
        }
    }

    /// Opens artifact `id`'s `/events` stream on the daemon at `daemon`, read on a thread of
    /// its own that blocks on the socket while the stream is quiet.
    fn subscribe(&mut self, id: &str, daemon: Option<&str>) -> Option<Held> {
        let wake = self.wake.clone()?;
        let heard = self.heard.as_ref()?.0.clone();
        let daemon = daemon?;
        let (_, port) = daemon.rsplit_once(':')?;
        let mut socket = TcpStream::connect(daemon).ok()?;
        let request = format!(
            "GET /events HTTP/1.0\r\nHost: {id}.localhost:{port}\r\nAccept: text/event-stream\r\n\r\n"
        );
        socket.write_all(request.as_bytes()).ok()?;
        let reading = socket.try_clone().ok()?;
        self.opened += 1;
        let at = self.opened;
        let id = id.to_owned();
        std::thread::Builder::new()
            .name("artifact-events".into())
            .spawn(move || {
                let event = listen(reading, |event| {
                    let said = Said {
                        id: id.clone(),
                        at,
                        event,
                    };
                    let _ = heard.send(said);
                    wake();
                });
                let _ = heard.send(Said { id, at, event });
                wake();
            })
            .ok()?;
        Some(Held {
            at,
            link: self.links,
            socket,
        })
    }
}

/// Reads one `/events` response, telling `heard` each version, until it ends; gives how it
/// ended.
fn listen(socket: TcpStream, mut heard: impl FnMut(Event)) -> Event {
    let mut lines = BufReader::new(socket).lines().map_while(Result::ok);
    let status = lines.next().and_then(|line| {
        let (_, rest) = line.split_once(' ')?;
        rest.split(' ').next()?.parse::<u16>().ok()
    });
    match status {
        Some(200) => {}
        Some(410) => return Event::Withdrawn,
        _ => return Event::Ended,
    }
    if !lines.by_ref().any(|line| line.is_empty()) {
        return Event::Ended;
    }
    let mut events = Events::default();
    for line in lines {
        match events.line(&line) {
            Some(event @ (Event::Name(_) | Event::Version(_) | Event::Receiver(_))) => heard(event),
            Some(end) => return end,
            None => {}
        }
    }
    Event::Ended
}

/// The server-sent events of an artifact's stream, read a line at a time.
#[derive(Default)]
struct Events {
    event: String,
    data: String,
}

impl Events {
    /// Takes one line; the blank line that ends an event gives what it said.
    fn line(&mut self, line: &str) -> Option<Event> {
        if line.is_empty() {
            let event = std::mem::take(&mut self.event);
            let data = std::mem::take(&mut self.data);
            return match event.as_str() {
                "name" => (!data.is_empty()).then_some(Event::Name(data)),
                "version" => data.parse().ok().map(Event::Version),
                "receiver" => data.parse().ok().map(Event::Receiver),
                "withdrawn" => Some(Event::Withdrawn),
                _ => None,
            };
        }
        if let Some(event) = line.strip_prefix("event:") {
            self.event = event.trim().to_owned();
        } else if let Some(data) = line.strip_prefix("data:") {
            self.data = data.trim().to_owned();
        }
        None
    }
}

/// Holds a stream for each artifact a panel tab shows while artifacts are on, and takes what
/// the streams said; true when that changed what the panel shows.
pub(crate) fn poll(state: &mut State) -> bool {
    let asks = &mut state.window.asks;
    let changed = asks.feeds.take_heard();
    if asks.feeds.by_id.is_empty() && !asks.panels.has_artifacts() {
        return changed;
    }
    let wanted = if crate::setting::on(&state.facts.settings, SETTING) {
        asks.panels.artifacts()
    } else {
        HashSet::new()
    };
    asks.feeds.keep(wanted, state.daemon.daemon());
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    type Named<'a> = Option<(&'a str, Option<&'a str>)>;

    #[test]
    fn a_link_names_an_artifact_by_its_id_and_the_state_it_opens_in() {
        let cases: [(&str, Named); 9] = [
            ("attn://artifact/art-m0qake", Some(("art-m0qake", None))),
            (
                "attn://artifact/art-m0qake#b",
                Some(("art-m0qake", Some("b"))),
            ),
            (" attn://artifact/art-7x#", Some(("art-7x", None))),
            ("attn://artifact/art-", None),
            ("attn://artifact/art-M0QAKE", None),
            ("attn://artifact/art-m0/v/2", None),
            ("attn://artifact/page", None),
            ("attn://seed/art-m0qake", None),
            ("https://art-m0qake.localhost/", None),
        ];
        for (href, named) in cases {
            let want = named.map(|(id, at)| (id.to_owned(), at.map(str::to_owned)));
            assert_eq!(link(href), want, "{href}");
        }
    }

    #[test]
    fn a_page_address_names_the_artifact_its_version_and_its_state() {
        let cases: [(Option<u32>, Option<&str>, &str); 4] = [
            (None, None, "attn-artifact://art-a1/"),
            (None, Some("b"), "attn-artifact://art-a1/#b"),
            (Some(3), None, "attn-artifact://art-a1/v/3"),
            (Some(12), Some("s1"), "attn-artifact://art-a1/v/12#s1"),
        ];
        for (pinned, at, url) in cases {
            assert_eq!(page_url("art-a1", pinned, at), url);
            let read = page(url).expect(url);
            assert_eq!(
                (read.id.as_str(), read.version, read.state.as_deref()),
                ("art-a1", pinned, at)
            );
        }
        assert_eq!(page("https://art-a1.localhost/"), None);
        assert_eq!(page("attn-artifact://seed/"), None);
        assert_eq!(page("attn-artifact://art-a1/events"), None);
        let paths = [
            ("/", true),
            ("/?embed=1", true),
            ("/v/12", true),
            ("/v/3?x", true),
            ("/v/", false),
            ("/v/3a", false),
            ("/v/3/", false),
            ("/events", false),
            ("", false),
        ];
        for (path, served_there) in paths {
            assert_eq!(served(path), served_there, "{path}");
        }
    }

    #[test]
    fn the_stream_says_each_version_and_the_withdrawal_its_events_carry() {
        let cases: [(&[&str], &[Event]); 9] = [
            (&["event: version", "data: 3", ""], &[Event::Version(3)]),
            (
                &[
                    "event: version",
                    "data: 1",
                    "",
                    "event: version",
                    "data: 2",
                    "",
                ],
                &[Event::Version(1), Event::Version(2)],
            ),
            (&["event: withdrawn", "data: 4", ""], &[Event::Withdrawn]),
            (
                &[
                    "event: receiver",
                    "data: true",
                    "",
                    "event: version",
                    "data: 2",
                    "",
                ],
                &[Event::Receiver(true), Event::Version(2)],
            ),
            (
                &["event: receiver", "data: false", ""],
                &[Event::Receiver(false)],
            ),
            (
                &[
                    "event: name",
                    "data: upload-card",
                    "",
                    "event: version",
                    "data: 2",
                    "",
                ],
                &[Event::Name("upload-card".to_owned()), Event::Version(2)],
            ),
            (&["event: name", "data:", ""], &[]),
            (&["event: version", "data: x", ""], &[]),
            (&[": comment", "event: other", "data: 1", "", ""], &[]),
        ];
        for (lines, said) in cases {
            let mut events = Events::default();
            let heard: Vec<Event> = lines.iter().filter_map(|l| events.line(l)).collect();
            assert_eq!(heard, said, "{lines:?}");
        }
    }
}
