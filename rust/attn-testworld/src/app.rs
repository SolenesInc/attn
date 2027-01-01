use std::collections::{HashMap, HashSet, VecDeque};
use std::net::TcpStream;
use std::sync::Arc;
use std::thread;

use attn_foundation::protocol::{CourierFrame, FRAME_CHAT_ROWS, RequestFrame};
use attn_machine::courier::inflate;
use attn_protocol::{
    AttachResultMessage, AttachSessionMessage, BusStatusGetMessage, ClientHelloMessage, Desktop,
    DesktopKind, DesktopSetCurrentMessage, InitialStateMessage, Profile,
    ProfileActionResultMessage, ProfileRef, PtyInputMessage, ReloadSessionMessage,
    ReloadSessionResultMessage, Session,
};
use jiff::Timestamp;
use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tungstenite::protocol::{Role, WebSocketConfig};
use tungstenite::{Message, WebSocket};
use uuid::Uuid;

use crate::watched::Watched;

/// An app connected to the daemon. Each wait takes the event that satisfied it, so that no later wait sees it again.
#[derive(Clone)]
pub struct App {
    pub initial: Arc<InitialStateMessage>,
    pub(crate) address: String,
    pub(crate) server: String,
    out: Arc<Mutex<WebSocket<TcpStream>>>,
    received: Arc<Watched<Received>>,
}

#[derive(Default)]
struct Received {
    frames: Vec<Frame>,
    courier_frames: HashMap<String, VecDeque<Vec<u8>>>,
    desktops: HashMap<String, Desktop>,
    attached: HashSet<String>,
    syncs: HashSet<String>,
    pages: HashMap<String, Vec<u8>>,
    closed: Option<String>,
}

struct Frame {
    event: String,
    text: String,
    taken: bool,
    taken_for: HashSet<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Envelope {
    event: String,
    request_id: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Sessions {
    session: Option<Session>,
    sessions: Option<Vec<Session>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Arrangement {
    desktops: Option<Vec<Desktop>>,
    profile: Option<Profile>,
}

impl App {
    pub(crate) fn connect(address: &str, hello: &ClientHelloMessage) -> App {
        let mut app = App::dial(address, hello);
        app.initial = Arc::new(app.await_event("initial_state", |_| true));
        app
    }

    pub(crate) fn dial(address: &str, hello: &ClientHelloMessage) -> App {
        let stream = TcpStream::connect(address).unwrap();
        let local = stream.local_addr().unwrap().to_string();
        let limits = WebSocketConfig::default()
            .max_message_size(None)
            .max_frame_size(None);
        let writing = stream.try_clone().unwrap();
        let url = format!("ws://{address}/ws");
        let (reading, _) =
            tungstenite::client::client_with_config(url, stream, Some(limits)).unwrap();
        let received = Arc::new(Watched::<Received>::default());
        let told = received.clone();
        thread::spawn(move || read(reading, &told));
        let app = App {
            initial: Arc::default(),
            address: local,
            server: address.to_owned(),
            out: Arc::new(Mutex::new(WebSocket::from_raw_socket(
                writing,
                Role::Client,
                None,
            ))),
            received,
        };
        app.send(hello);
        app
    }

    pub fn send(&self, command: &impl Serialize) {
        let text = serde_json::to_string(command).unwrap();
        self.out.lock().send(Message::text(text)).unwrap();
    }

    pub fn close(&self) {
        let _ = self.out.lock().close(None);
        let _ = self.out.lock().flush();
        self.received.wait(
            |_: &Received| "the closed connection".into(),
            |received| received.closed.as_ref().map(|_| ()),
        );
    }

    pub fn request<T: DeserializeOwned>(
        &self,
        command: &impl Serialize,
        event: &str,
        matches: impl Fn(&T) -> bool,
    ) -> T {
        self.send(command);
        self.await_event(event, matches)
    }

    /// A page of a chat, which the daemon sends as a binary frame.
    pub(crate) fn await_page<T: DeserializeOwned>(&self, request_id: &str) -> T {
        let page = self.wait(
            |_| format!("the page that answers {request_id}"),
            |received| received.pages.remove(request_id),
        );
        serde_json::from_slice(&page).unwrap()
    }

    /// The page of a chat that answers the command with this request id.
    pub(crate) fn page<T: DeserializeOwned>(&self, command: &impl Serialize, request: &str) -> T {
        self.send(command);
        self.await_page(request)
    }

    pub fn await_event<T: DeserializeOwned>(&self, event: &str, matches: impl Fn(&T) -> bool) -> T {
        let mut scanned = 0;
        self.wait(
            |_| event.to_string(),
            |received| {
                while let Some(frame) = received.frames.get_mut(scanned) {
                    scanned += 1;
                    if frame.taken {
                        continue;
                    }
                    if frame.event == event {
                        let candidate: T = serde_json::from_str(&frame.text)
                            .unwrap_or_else(|err| panic!("decode {event}: {err}: {}", frame.text));
                        if matches(&candidate) {
                            frame.taken = true;
                            return Some(candidate);
                        }
                    }
                    frame.assert_no_refusal();
                }
                None
            },
        )
    }

    /// Takes every event of this name that has arrived and that no wait took.
    pub fn take_events<T: DeserializeOwned>(&self, event: &str) -> Vec<T> {
        self.received.change(|received| {
            let frames = received.frames.iter_mut();
            let left = frames.filter(|frame| frame.event == event && !frame.taken);
            left.map(|frame| {
                frame.taken = true;
                serde_json::from_str(&frame.text).unwrap()
            })
            .collect()
        })
    }

    /// Whether anything that the daemon has sent this app mentions the text.
    pub fn was_told_of(&self, text: &str) -> bool {
        self.received.change(|received| {
            received
                .frames
                .iter()
                .any(|frame| frame.text.contains(text))
        })
    }

    pub fn session_history(&self, id: &str) -> Vec<Session> {
        self.received.change(|received| {
            received
                .frames
                .iter()
                .flat_map(|frame| frame.sessions().1)
                .filter(|session| session.id.as_str() == id)
                .collect()
        })
    }

    pub fn await_session(&self, id: &str, matches: impl Fn(&Session) -> bool) -> Session {
        let mut scanned = 0;
        self.wait(
            |received| {
                let shown: Vec<_> = received
                    .frames
                    .iter()
                    .flat_map(|f| f.states_of(id))
                    .collect();
                format!("an update of session {id}; shown so far: {shown:?}")
            },
            |received| {
                while let Some(frame) = received.frames.get_mut(scanned) {
                    scanned += 1;
                    if let Some(found) = frame.take_session(id, &matches) {
                        return Some(found);
                    }
                    if !frame.taken {
                        frame.assert_no_refusal();
                    }
                }
                None
            },
        )
    }

    pub fn await_state_after(
        &self,
        previous: &Session,
        matches: impl Fn(&Session) -> bool,
    ) -> Session {
        self.await_session(previous.id.as_str(), |session| {
            is_after(session, previous) && matches(session)
        })
    }

    /// The session as this app was shown it when it connected, or else in an update since.
    pub fn await_shown(&self, id: &str, matches: impl Fn(&Session) -> bool) -> Session {
        let mut sessions = self.initial.sessions.iter().flatten();
        match sessions.find(|session| session.id.as_str() == id && matches(session)) {
            Some(shown) => shown.clone(),
            None => self.await_session(id, matches),
        }
    }

    pub fn await_shown_after(
        &self,
        previous: &Session,
        matches: impl Fn(&Session) -> bool,
    ) -> Session {
        self.await_shown(previous.id.as_str(), |session| {
            is_after(session, previous) && matches(session)
        })
    }

    /// The terminal in the pane that shows the session.
    pub fn terminal(&self, session: &str) -> attn_protocol::TerminalID {
        self.wait(
            |_| format!("a pane that shows session {session}"),
            |received| {
                let mut panes = received.desktops.values().flat_map(|desk| &desk.panes);
                let shows =
                    panes.find(|p| p.session_id.as_str() == session && !p.runtime_id.is_empty());
                shows.map(|pane| pane.runtime_id.clone())
            },
        )
    }

    /// The `(desktop_id, pane_id)` currently showing the session, if any.
    pub fn pane(&self, session: &str) -> Option<(String, String)> {
        self.sync();
        self.received.change(|received| {
            for desktop in received.desktops.values() {
                if let Some(pane) = desktop
                    .panes
                    .iter()
                    .find(|p| p.session_id.as_str() == session)
                {
                    return Some((desktop.id.clone(), pane.pane_id.clone()));
                }
            }
            None
        })
    }

    pub fn type_line(&self, session: &str, text: &str) {
        let terminal = self.terminal(session);
        self.attach(terminal.as_str());
        self.send(&PtyInputMessage {
            id: terminal,
            data: format!("{text}\r"),
            ..PtyInputMessage::new()
        });
    }

    fn attach(&self, terminal: &str) {
        if (self.received).change(|received| !received.attached.insert(terminal.into())) {
            return;
        }
        let attach = AttachSessionMessage {
            id: attn_protocol::TerminalID::new(terminal),
            ..AttachSessionMessage::new()
        };
        let attached: AttachResultMessage =
            self.request(&attach, "attach_result", |result: &AttachResultMessage| {
                result.id.as_str() == terminal
            });
        assert!(attached.success, "attach {terminal}: {:?}", attached.error);
    }

    /// Ends the session's agent. A terminal starts another at once, and a chat does with what it says next.
    pub fn reload(&self, session: &str) {
        let reload = ReloadSessionMessage {
            id: attn_protocol::SessionID::new(session),
            cols: 100,
            rows: 30,
            ..ReloadSessionMessage::new()
        };
        let answers = |result: &ReloadSessionResultMessage| result.id.as_str() == session;
        let reloaded = self.request(&reload, "reload_session_result", answers);
        assert!(reloaded.success, "reload: {:?}", reloaded.error);
    }

    pub fn selected_profile(&self) -> String {
        let selected = self.initial.selected_profile_id.clone().unwrap_or_default();
        let mut profiles = self.initial.profiles.iter().flatten();
        match profiles.next() {
            Some(first) if selected.is_empty() => first.id.to_string(),
            _ => selected.into_inner(),
        }
    }

    /// Leaves Home, where a new profile starts, for the profile's first ordinary desktop.
    pub fn leave_home(&self) {
        let mut desktops = self.initial.desktops.iter().flatten();
        let first = desktops.find(|desktop| desktop.kind != DesktopKind::Home);
        let to = first.expect("an ordinary desktop").id.clone();
        let go = DesktopSetCurrentMessage {
            desktop_id: to.clone(),
            profile_id: ProfileRef::new(self.selected_profile()),
            request_id: to,
            ..DesktopSetCurrentMessage::new()
        };
        let went: ProfileActionResultMessage = self.request(
            &go,
            "profile_action_result",
            |told: &ProfileActionResultMessage| told.request_id == go.request_id,
        );
        assert!(went.success, "leave Home: {:?}", went.error);
    }

    /// Returns once every event that the daemon queued for this app before the call has arrived.
    pub(crate) fn sync(&self) {
        if self.received.change(|received| received.closed.is_some()) {
            return;
        }
        let id = format!("sync-{}", Uuid::new_v4());
        self.received
            .change(|received| received.syncs.insert(id.clone()));
        self.send(&BusStatusGetMessage {
            request_id: id.clone(),
            ..BusStatusGetMessage::new()
        });
        self.wait(
            |_| "the answer to a bus status request".into(),
            |received| (!received.syncs.contains(&id)).then_some(()),
        );
    }

    pub(crate) fn next_courier_frame(&self, courier: &str, shown: &Value) -> Vec<u8> {
        self.wait(
            |_| format!("a change of the chat, which shows {shown}"),
            |received| received.courier_frames.get_mut(courier)?.pop_front(),
        )
    }

    fn wait<R>(
        &self,
        what: impl Fn(&Received) -> String,
        mut check: impl FnMut(&mut Received) -> Option<R>,
    ) -> R {
        self.received.wait(&what, |received| {
            let found = check(received);
            if let (None, Some(closed)) = (&found, &received.closed) {
                panic!(
                    "the connection closed ({closed}) while awaiting {}",
                    what(received)
                );
            }
            found
        })
    }
}

fn is_after(session: &Session, previous: &Session) -> bool {
    let since = |session: &Session| session.state_since.parse::<Timestamp>().unwrap();
    since(session) > since(previous)
}

impl Frame {
    fn assert_no_refusal(&self) {
        assert!(
            self.event != "command_error",
            "the daemon refused a command: {}",
            self.text
        );
    }

    fn sessions(&self) -> (bool, Vec<Session>) {
        let shown: Sessions = serde_json::from_str(&self.text).unwrap_or_default();
        let mut sessions = shown.sessions.unwrap_or_default();
        let listed = sessions.len() > 1;
        sessions.extend(shown.session);
        (listed, sessions)
    }

    fn states_of(&self, id: &str) -> Vec<String> {
        let (_, sessions) = self.sessions();
        let shown = sessions.iter().filter(|session| session.id.as_str() == id);
        shown
            .map(|session| {
                let (owed, snoozed) = (session.turn_owed, &session.turn_snoozed_until);
                format!("{} owed={owed:?} snoozed={snoozed:?}", session.state)
            })
            .collect()
    }

    /// An event that lists several sessions can still be taken for each of the others.
    fn take_session(&mut self, id: &str, matches: impl Fn(&Session) -> bool) -> Option<Session> {
        let (listed, sessions) = self.sessions();
        let wholly = self.taken && (!listed || self.taken_for.is_empty());
        if wholly || self.taken_for.contains(id) {
            return None;
        }
        let mut sessions = sessions.into_iter();
        let found = sessions.find(|session| session.id.as_str() == id && matches(session))?;
        self.taken = true;
        if listed {
            self.taken_for.insert(id.into());
        }
        Some(found)
    }
}

impl Received {
    fn hear(&mut self, text: &str) {
        let envelope: Envelope = serde_json::from_str(text).unwrap();
        if envelope.event == "bus_status_result"
            && (envelope.request_id).is_some_and(|id| self.syncs.remove(&id))
        {
            return;
        }
        if ["initial_state", "profile_arrangement_changed"].contains(&envelope.event.as_str()) {
            self.arrange(serde_json::from_str(text).unwrap());
        }
        self.frames.push(Frame {
            event: envelope.event,
            text: text.into(),
            taken: false,
            taken_for: HashSet::new(),
        });
    }

    fn hear_courier(&mut self, frame: Vec<u8>) {
        if let Ok(CourierFrame { courier, .. }) = CourierFrame::decode(&frame) {
            let frames = self.courier_frames.entry(courier).or_default();
            frames.push_back(frame);
        }
    }

    fn hear_page(&mut self, frame: &[u8]) {
        if let Ok(page) = RequestFrame::decode(FRAME_CHAT_ROWS, frame) {
            let whole = inflate(page.body).unwrap();
            self.pages.insert(page.request_id, whole);
        }
    }

    /// An arrangement names every desktop of its profile.
    fn arrange(&mut self, arrangement: Arrangement) {
        if let Some(profile) = arrangement.profile {
            (self.desktops).retain(|_, desktop| desktop.profile_id != profile.id);
        }
        for desktop in arrangement.desktops.into_iter().flatten() {
            self.desktops.insert(desktop.id.clone(), desktop);
        }
    }
}

fn read(mut socket: WebSocket<TcpStream>, received: &Watched<Received>) {
    loop {
        match socket.read() {
            Ok(Message::Text(text)) => received.change(|received| received.hear(&text)),
            Ok(Message::Binary(frame)) => received.change(|received| {
                received.hear_page(&frame);
                received.hear_courier(frame.to_vec());
            }),
            Ok(_) => {}
            Err(err) => {
                return received.change(|received| received.closed = Some(err.to_string()));
            }
        }
    }
}
