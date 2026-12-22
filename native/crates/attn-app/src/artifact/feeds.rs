use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{self, Sender, channel};

use crate::State;

#[derive(Default)]
pub(crate) struct Feeds {
    wake: Option<rune::Waker>,
    heard: Option<(Sender<Said>, mpsc::Receiver<Said>)>,
    by_id: HashMap<String, Feed>,
    opened: u64,
    links: u64,
}

impl Feeds {
    pub(crate) fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FeedInfo {
    pub(crate) name: Option<String>,
    pub(crate) latest: Option<u32>,
    pub(crate) withdrawn: bool,
    pub(crate) receiver: Option<Receiver>,
}

pub(crate) struct Feed {
    pub(crate) name: Option<String>,
    pub(crate) latest: Option<u32>,
    pub(crate) withdrawn: bool,
    pub(crate) receiver: Option<Receiver>,
    held: Option<Held>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Receiver {
    To(String),
    Nobody(String),
}

impl Receiver {
    fn parse(data: &str) -> Option<Self> {
        #[derive(serde::Deserialize)]
        struct Said {
            to: Option<String>,
            none: Option<String>,
        }
        match serde_json::from_str(data).ok()? {
            Said { to: Some(to), .. } => Some(Self::To(to)),
            Said {
                none: Some(why), ..
            } => Some(Self::Nobody(why)),
            Said { .. } => None,
        }
    }
}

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

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Name(String),
    Receiver(Receiver),
    Version(u32),
    Withdrawn,
    Ended,
}

impl Feeds {
    pub(crate) fn start_once(&mut self, wake: rune::Waker) {
        if self.heard.is_none() {
            self.wake = Some(wake);
            self.heard = Some(channel());
        }
    }

    pub(crate) fn of(&self, id: &str) -> Option<&Feed> {
        self.by_id.get(id)
    }

    pub(crate) fn info(&self, id: &str) -> Option<FeedInfo> {
        let feed = self.by_id.get(id)?;
        Some(FeedInfo {
            name: feed.name.clone(),
            latest: feed.latest,
            withdrawn: feed.withdrawn,
            receiver: feed.receiver.clone(),
        })
    }
    pub(crate) fn reconnected(&mut self) {
        self.links += 1;
        self.by_id
            .retain(|_, feed| feed.held.is_some() || feed.withdrawn);
    }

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
                Event::Receiver(receiver) => feed.receiver = Some(receiver),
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

    fn keep(&mut self, wanted: HashSet<String>, daemon: Option<&str>) {
        self.by_id.retain(|id, _| wanted.contains(id));
        for id in wanted {
            if !self.by_id.contains_key(&id) {
                let held = self.subscribe(&id, daemon);
                let feed = Feed {
                    name: None,
                    latest: None,
                    withdrawn: false,
                    receiver: None,
                    held,
                };
                self.by_id.insert(id, feed);
            }
        }
    }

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

#[derive(Default)]
struct Events {
    event: String,
    data: String,
}

impl Events {
    fn line(&mut self, line: &str) -> Option<Event> {
        if line.is_empty() {
            let event = std::mem::take(&mut self.event);
            let data = std::mem::take(&mut self.data);
            return match event.as_str() {
                "name" => (!data.is_empty()).then_some(Event::Name(data)),
                "version" => data.parse().ok().map(Event::Version),
                "receiver" => Receiver::parse(&data).map(Event::Receiver),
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

pub(crate) fn poll(state: &mut State) -> bool {
    let tiles = super::tile::keep(state);
    let asks_wanted = state
        .window
        .tile
        .is_none()
        .then(|| state.window.asks.panels.artifacts());
    let enabled = crate::setting::on(&state.facts.settings, super::SETTING);
    let daemon = state.daemon.daemon();
    let changed = {
        let mut shared = state.shared.artifacts.lock().unwrap();
        if let Some(asks_wanted) = asks_wanted {
            shared.asks_wanted = asks_wanted;
        }
        let changed = shared.feeds.take_heard();
        if changed {
            shared.revision += 1;
        }
        if !shared.feeds.by_id.is_empty()
            || !shared.asks_wanted.is_empty()
            || !shared.tiles.is_empty()
        {
            let wanted = if enabled {
                let mut wanted = shared.asks_wanted.clone();
                wanted.extend(shared.tiles.values().map(|shown| shown.id.clone()));
                wanted
            } else {
                HashSet::new()
            };
            shared.feeds.keep(wanted, daemon);
        }
        changed
    };
    if changed || tiles {
        state
            .shared
            .wake_peers(state.window.tile.as_ref().map(|t| t.key()));
    }
    changed || tiles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stream_says_each_version_and_the_withdrawal_its_events_carry() {
        let cases: [(&[&str], &[Event]); 10] = [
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
                    r#"data: {"to":"Fix the parser"}"#,
                    "",
                    "event: version",
                    "data: 2",
                    "",
                ],
                &[
                    Event::Receiver(Receiver::To("Fix the parser".to_owned())),
                    Event::Version(2),
                ],
            ),
            (
                &[
                    "event: receiver",
                    r#"data: {"none":"the session that published it has ended"}"#,
                    "",
                ],
                &[Event::Receiver(Receiver::Nobody(
                    "the session that published it has ended".to_owned(),
                ))],
            ),
            (&["event: receiver", "data: true", ""], &[]),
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
