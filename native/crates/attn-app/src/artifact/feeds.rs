//! The versions an artifact's agent publishes while a page shows it, heard from the app's own
//! daemon on one `/events` stream per artifact.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::State;

/// What the app's daemon said of each artifact a page of the window shows.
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

/// Holds a stream for each artifact a page of the window shows while artifacts are on, and takes
/// what the streams said; true when that changed what a page shows.
pub(crate) fn poll(state: &mut State) -> bool {
    let feeds = &mut state.window.artifacts.feeds;
    let panels = &state.window.asks.panels;
    let changed = feeds.take_heard();
    if feeds.by_id.is_empty() && !panels.has_artifacts() {
        return changed;
    }
    let wanted = if crate::setting::on(&state.facts.settings, super::SETTING) {
        panels.artifacts()
    } else {
        HashSet::new()
    };
    feeds.keep(wanted, state.daemon.daemon());
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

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
