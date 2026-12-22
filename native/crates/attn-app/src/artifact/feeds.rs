use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender, channel};

use crate::State;

#[derive(Default)]
pub(crate) struct Feeds {
    wake: Option<rune::Waker>,
    heard: Option<(Sender<Said>, mpsc::Receiver<Said>)>,
    pending_heard: Arc<AtomicBool>,
    by_id: HashMap<String, Feed>,
    opened: u64,
    links: u64,
    dirty: bool,
    last_enabled: bool,
    last_daemon: Option<String>,
}

impl Feeds {
    pub(crate) fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub(crate) fn needs_poll(&self, enabled: bool, daemon: Option<&str>) -> bool {
        self.pending_heard.load(Ordering::Acquire)
            || self.dirty
            || self.last_enabled != enabled
            || self.last_daemon.as_deref() != daemon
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
        self.dirty = true;
    }

    fn take_heard(&mut self) -> bool {
        let _ = self.pending_heard.swap(false, Ordering::AcqRel);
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

    fn plan_keep(
        &mut self,
        wanted: HashSet<String>,
        enabled: bool,
        daemon: Option<&str>,
    ) -> (Vec<Feed>, Vec<PendingSubscribe>) {
        self.dirty = false;
        self.last_enabled = enabled;
        self.last_daemon = daemon.map(str::to_owned);
        let mut dropped = Vec::new();
        let drop_ids: Vec<String> = self
            .by_id
            .keys()
            .filter(|id| !wanted.contains(*id))
            .cloned()
            .collect();
        for id in drop_ids {
            if let Some(feed) = self.by_id.remove(&id) {
                dropped.push(feed);
            }
        }
        let mut to_open = Vec::new();
        let (Some(wake), Some((heard, _)), Some(daemon)) =
            (self.wake.clone(), self.heard.as_ref(), daemon)
        else {
            for id in wanted {
                self.by_id.entry(id).or_insert(Feed {
                    name: None,
                    latest: None,
                    withdrawn: false,
                    receiver: None,
                    held: None,
                });
            }
            return (dropped, to_open);
        };
        for id in wanted {
            if self.by_id.contains_key(&id) {
                continue;
            }
            self.opened += 1;
            let at = self.opened;
            self.by_id.insert(
                id.clone(),
                Feed {
                    name: None,
                    latest: None,
                    withdrawn: false,
                    receiver: None,
                    held: None,
                },
            );
            to_open.push(PendingSubscribe {
                id,
                at,
                link: self.links,
                wake: wake.clone(),
                heard: heard.clone(),
                pending_heard: self.pending_heard.clone(),
                daemon: daemon.to_owned(),
            });
        }
        (dropped, to_open)
    }

    fn install_held(&mut self, opened: Vec<(String, Held)>) -> Vec<Held> {
        let mut discarded = Vec::new();
        for (id, held) in opened {
            match self.by_id.get_mut(&id) {
                Some(feed) if self.links == held.link && feed.held.is_none() => {
                    feed.held = Some(held);
                }
                _ => discarded.push(held),
            }
        }
        discarded
    }
}

struct PendingSubscribe {
    id: String,
    at: u64,
    link: u64,
    wake: rune::Waker,
    heard: Sender<Said>,
    pending_heard: Arc<AtomicBool>,
    daemon: String,
}

fn subscribe_io(pending: PendingSubscribe) -> Option<(String, Held)> {
    let (_, port) = pending.daemon.rsplit_once(':')?;
    let mut socket = TcpStream::connect(&pending.daemon).ok()?;
    let request = format!(
        "GET /events HTTP/1.0\r\nHost: {}.localhost:{port}\r\nAccept: text/event-stream\r\n\r\n",
        pending.id
    );
    socket.write_all(request.as_bytes()).ok()?;
    let reading = socket.try_clone().ok()?;
    let id = pending.id.clone();
    let at = pending.at;
    let wake = pending.wake;
    let heard = pending.heard;
    let pending_heard = pending.pending_heard;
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
                pending_heard.store(true, Ordering::Release);
                wake();
            });
            let _ = heard.send(Said { id, at, event });
            pending_heard.store(true, Ordering::Release);
            wake();
        })
        .ok()?;
    Some((
        pending.id,
        Held {
            at: pending.at,
            link: pending.link,
            socket,
        },
    ))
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
    let (changed, dropped, to_open) = {
        let mut shared = state.shared.artifacts.lock().unwrap();
        if let Some(asks_wanted) = asks_wanted
            && shared.asks_wanted != asks_wanted
        {
            shared.asks_wanted = asks_wanted;
            shared.feeds.mark_dirty();
        }
        if tiles {
            shared.feeds.mark_dirty();
        }
        let changed = shared.feeds.take_heard();
        if changed {
            shared.revision += 1;
        }
        let should_keep = shared.feeds.dirty
            || shared.feeds.last_enabled != enabled
            || shared.feeds.last_daemon.as_deref() != daemon;
        let (dropped, to_open) = if should_keep {
            let wanted = if enabled {
                let mut wanted = shared.asks_wanted.clone();
                wanted.extend(shared.tiles.values().map(|shown| shown.id.clone()));
                wanted
            } else {
                HashSet::new()
            };
            shared.feeds.plan_keep(wanted, enabled, daemon)
        } else {
            (Vec::new(), Vec::new())
        };
        (changed, dropped, to_open)
    };
    drop(dropped);
    if !to_open.is_empty() {
        let opened: Vec<(String, Held)> = to_open.into_iter().filter_map(subscribe_io).collect();
        if !opened.is_empty() {
            let discarded = state
                .shared
                .artifacts
                .lock()
                .unwrap()
                .feeds
                .install_held(opened);
            drop(discarded);
        }
    }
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
