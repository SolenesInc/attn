//! A Secret Service of the test's own, on a bus of the test's own.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{connection, interface};

use super::Caller;

type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const ITEM: &str = "/org/freedesktop/secrets/collection/login/1";
const PROMPT: &str = "/org/freedesktop/secrets/prompt/1";
const SESSION: &str = "/org/freedesktop/secrets/session/1";

fn path(path: &str) -> OwnedObjectPath {
    path.to_string().try_into().unwrap()
}

#[derive(Default)]
struct State {
    label: String,
    attributes: HashMap<String, String>,
    secret: Option<Secret>,
    /// What a prompt leads to: a write or a delete happens only once the user has agreed.
    prompted: Option<Option<Secret>>,
    asks_first: bool,
    dismisses: bool,
    locked: bool,
}

impl State {
    fn change(&mut self, to: Option<Secret>) -> OwnedObjectPath {
        if self.asks_first {
            self.prompted = Some(to);
            return path(PROMPT);
        }
        self.secret = to;
        path("/")
    }
}

type Shared = Arc<Mutex<State>>;

struct Service(Shared);

#[interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    fn open_session(&self, algorithm: &str, _input: Value<'_>) -> (OwnedValue, OwnedObjectPath) {
        assert_eq!(algorithm, "plain");
        let none = Value::from("").try_into().unwrap();
        (none, path(SESSION))
    }

    fn unlock(&self, objects: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        if self.0.lock().unwrap().locked {
            return (Vec::new(), path(PROMPT));
        }
        (objects, path("/"))
    }

    #[zbus(property)]
    fn collections(&self) -> Vec<OwnedObjectPath> {
        vec![path(LOGIN)]
    }
}

struct Collection(Shared);

#[interface(name = "org.freedesktop.Secret.Collection")]
impl Collection {
    fn create_item(
        &self,
        mut properties: HashMap<String, OwnedValue>,
        secret: Secret,
        replace: bool,
    ) -> (OwnedObjectPath, OwnedObjectPath) {
        assert!(replace);
        let mut state = self.0.lock().unwrap();
        let mut property = |name: &str| {
            let name = format!("org.freedesktop.Secret.Item.{name}");
            properties.remove(&name).unwrap()
        };
        state.label = property("Label").try_into().unwrap();
        state.attributes = property("Attributes").try_into().unwrap();
        let prompt = state.change(Some(secret));
        (path(ITEM), prompt)
    }

    fn search_items(&self, attributes: HashMap<String, String>) -> Vec<OwnedObjectPath> {
        let state = self.0.lock().unwrap();
        let found = state.secret.is_some() && state.attributes == attributes;
        found.then(|| path(ITEM)).into_iter().collect()
    }
}

struct Item(Shared);

#[interface(name = "org.freedesktop.Secret.Item")]
impl Item {
    fn get_secret(&self, session: OwnedObjectPath) -> (Secret,) {
        assert_eq!(session, path(SESSION));
        (self.0.lock().unwrap().secret.clone().unwrap(),)
    }

    fn delete(&self) -> OwnedObjectPath {
        self.0.lock().unwrap().change(None)
    }
}

struct Session;

#[interface(name = "org.freedesktop.Secret.Session")]
impl Session {
    fn close(&self) {}
}

struct Prompt(Shared);

#[interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    async fn prompt(&self, _window: &str, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let (dismissed, result) = {
            let mut state = self.0.lock().unwrap();
            let dismissed = state.dismisses;
            let result = if state.locked && !dismissed {
                state.locked = false;
                Value::from(vec![path(LOGIN)])
            } else {
                Value::from("")
            };
            if let Some(to) = state.prompted.take()
                && !dismissed
            {
                state.secret = to;
            }
            (dismissed, result)
        };
        Prompt::completed(&emitter, dismissed, result)
            .await
            .unwrap();
    }

    #[zbus(signal)]
    async fn completed(
        emitter: &SignalEmitter<'_>,
        dismissed: bool,
        result: Value<'_>,
    ) -> zbus::Result<()>;
}

struct Bus {
    process: Child,
    address: String,
    _dir: tempfile::TempDir,
}

impl Bus {
    fn start() -> Bus {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("bus.conf");
        let listen = dir.path().display();
        let rules = format!(
            r#"<busconfig><type>session</type><listen>unix:dir={listen}</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>"#
        );
        std::fs::write(&config, rules).unwrap();
        let mut process = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|err| panic!("this test needs dbus-daemon: {err}"));
        let mut address = String::new();
        let mut said = BufReader::new(process.stdout.take().unwrap());
        said.read_line(&mut address).unwrap();
        assert!(address.starts_with("unix:"), "dbus-daemon named no address");
        Bus {
            process,
            address: address.trim().into(),
            _dir: dir,
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

async fn serve(address: &str, state: &Shared) -> zbus::Result<zbus::Connection> {
    connection::Builder::address(address)?
        .serve_at("/org/freedesktop/secrets", Service(state.clone()))?
        .serve_at(LOGIN, Collection(state.clone()))?
        .serve_at(ITEM, Item(state.clone()))?
        .serve_at(PROMPT, Prompt(state.clone()))?
        .serve_at(SESSION, Session)?
        .name("org.freedesktop.secrets")?
        .build()
        .await
}

#[test]
fn an_item_is_kept_in_the_secret_service_as_go_keeps_it() {
    let bus = Bus::start();
    let env = [("DBUS_SESSION_BUS_ADDRESS", &bus.address[..])];
    let caller = Caller(&env);
    caller.asks("get one", "no keychain");

    let state = Shared::default();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let _service = runtime.block_on(serve(&bus.address, &state)).unwrap();

    caller.asks("get one", "error: the keychain has no item for one");
    caller.asks("set one two words é", "set");
    {
        let state = state.lock().unwrap();
        assert_eq!(state.label, "Password for 'd-1/one' on 'attn'");
        let attributes = [("service", "attn"), ("username", "d-1/one")];
        let attributes = attributes.map(|(name, value)| (name.into(), value.into()));
        assert_eq!(state.attributes, HashMap::from(attributes));
        let (_, _, value, content_type) = state.secret.as_ref().unwrap();
        assert_eq!(value, "two words é".as_bytes());
        assert_eq!(content_type, "text/plain; charset=utf-8");
    }
    caller.asks("get one", "two words é");
    caller.asks("get other", "error: the keychain has no item for other");

    let set = |change: fn(&mut State)| change(&mut state.lock().unwrap());
    set(|state| state.locked = true);
    caller.asks("get one", "two words é");
    set(|state| state.asks_first = true);
    caller.asks("set one new", "set");
    caller.asks("get one", "new");
    set(|state| state.dismisses = true);
    caller.asks("delete one", "error: the keyring's prompt was dismissed");
    caller.asks("get one", "new");
    set(|state| state.dismisses = false);
    caller.asks("delete one", "deleted");
    caller.asks("delete one", "deleted");
    caller.asks("get a%b", "error: service and user names must not be empty or start with '-', and may hold only A-Z, a-z, 0-9 and _ @ + = : . / -");
}

#[test]
fn a_bus_that_is_not_on_this_machine_is_no_keychain() {
    let away = [("DBUS_SESSION_BUS_ADDRESS", "tcp:host=127.0.0.1,port=1")];
    Caller(&away).asks("get one", "no keychain");
    let dir = tempfile::tempdir().unwrap();
    let empty = [
        ("DBUS_SESSION_BUS_ADDRESS", ""),
        ("XDG_RUNTIME_DIR", dir.path().to_str().unwrap()),
    ];
    Caller(&empty).asks("get one", "no keychain");
}
