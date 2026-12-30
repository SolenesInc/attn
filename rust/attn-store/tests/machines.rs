//! What the values from Go cannot show: a keychain. The calls that reach a keychain run in a process of its own, whose
//! environment names one of the test's.
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod play;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};

use attn_foundation::setting::{self, Kind, SECRET_IN_DATABASE, SECRET_IN_KEYCHAIN};
use attn_rt::CancelCtx;
use attn_store::{
    PhonePushBell, Secrets, effective_phone_push_bell, forget_secrets_in_keychain,
    keep_moved_secrets,
};
use play::World;
use rusqlite::Connection;

const SCENE: &str = "KEYCHAIN_SCENE";
const BROUT: &str = "brout.secrets";
const OPENAI: &str = "attnx.openai_key";
const ANTHROPIC: &str = "attnx.anthropic_key";

fn a_folder() -> (tempfile::TempDir, World) {
    let dir = tempfile::tempdir().unwrap();
    let mirror = play::new_folder(dir.path(), &[]);
    let world = World::open(dir.path(), &mirror);
    (dir, world)
}

#[derive(Default)]
struct Kept {
    items: BTreeMap<String, String>,
    asked: Vec<String>,
    held: bool,
    released: bool,
    deleted: bool,
}

/// A keychain that refuses the value "refuse" and answers for the value "hang" only after `/release`.
#[derive(Default)]
struct FakeKeychain {
    kept: Mutex<Kept>,
    changed: Condvar,
}

impl FakeKeychain {
    fn change(&self, change: impl FnOnce(&mut Kept)) {
        change(&mut self.kept.lock().unwrap());
        self.changed.notify_all();
    }

    fn wait_until(&self, done: impl Fn(&Kept) -> bool) {
        let kept = self.kept.lock().unwrap();
        drop(self.changed.wait_while(kept, |kept| !done(kept)).unwrap());
    }

    fn answer(&self, conn: TcpStream) {
        let mut request = BufReader::new(&conn);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            request.read_line(&mut head).unwrap();
        }
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "));
        let mut body = vec![0; length.map_or(0, |length| length.parse().unwrap())];
        request.read_exact(&mut body).unwrap();
        let body = String::from_utf8(body).unwrap();
        let mut words = head.split(' ');
        let (method, path) = (words.next().unwrap(), words.next().unwrap());
        let key = path.split_once("%2F").map(|(_, key)| key.to_string());
        let answer = match (method, key) {
            ("GET", None) => {
                match path {
                    "/held" => self.wait_until(|kept| kept.held),
                    "/release" => self.change(|kept| kept.released = true),
                    "/gone" => self.wait_until(|kept| kept.deleted),
                    _ => {}
                }
                "200 OK\r\n\r\n".into()
            }
            ("GET", Some(key)) => match self.kept.lock().unwrap().items.get(&key) {
                Some(value) => format!("200 OK\r\n\r\n{value}"),
                None => "404 Not Found\r\n\r\n".into(),
            },
            ("PUT", Some(key)) => {
                self.change(|kept| kept.asked.push(format!("PUT {key} {body}")));
                if body == "hang" {
                    self.change(|kept| kept.held = true);
                    self.wait_until(|kept| kept.released);
                }
                match body.as_str() {
                    "refuse" => "500 Error\r\n\r\nlocked".into(),
                    _ => {
                        self.change(|kept| drop(kept.items.insert(key, body.clone())));
                        "200 OK\r\n\r\n".into()
                    }
                }
            }
            ("DELETE", Some(key)) => {
                self.change(|kept| {
                    kept.asked.push(format!("DELETE {key}"));
                    kept.items.remove(&key);
                    kept.deleted = true;
                });
                "200 OK\r\n\r\n".into()
            }
            _ => panic!("{head}"),
        };
        write!(&conn, "HTTP/1.0 {answer}").unwrap();
    }
}

/// Runs `scene` against a fake keychain, and answers with what the keychain was asked to change and what it keeps.
fn with_a_keychain(scene: &str) -> (Vec<String>, BTreeMap<String, String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let keychain = Arc::new(FakeKeychain::default());
    let serving = keychain.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let (serving, conn) = (serving.clone(), conn.unwrap());
            std::thread::spawn(move || serving.answer(conn));
        }
    });
    let ran = Command::new(std::env::current_exe().unwrap())
        .args(["a_process_uses_the_keychain", "--exact", "--nocapture"])
        .env(SCENE, scene)
        .env("ATTN_TEST_KEYCHAIN", url)
        .output()
        .unwrap();
    assert!(ran.status.success(), "{ran:?}");
    let kept = keychain.kept.lock().unwrap();
    (kept.asked.clone(), kept.items.clone())
}

fn control(path: &str) {
    let url = std::env::var("ATTN_TEST_KEYCHAIN").unwrap();
    let address = url.trim_start_matches("http://").trim_end_matches('/');
    let mut conn = TcpStream::connect(address).unwrap();
    write!(conn, "GET {path} HTTP/1.0\r\n\r\n").unwrap();
    conn.read_to_string(&mut String::new()).unwrap();
}

/// The other process. Under `cargo test` nobody names a scene, and it does nothing.
#[test]
fn a_process_uses_the_keychain() {
    let Ok(scene) = std::env::var(SCENE) else {
        return;
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    match scene.as_str() {
        "secrets" => runtime.block_on(secrets_in_use()),
        "moved" => runtime.block_on(secrets_that_moved()),
        "silent" => runtime.block_on(secrets_with_a_silent_keychain()),
        _ => panic!("{scene}"),
    }
}

fn rows(database: &std::path::Path, query: &str) -> Vec<(String, String)> {
    let conn = Connection::open(database).unwrap();
    let mut statement = conn.prepare(query).unwrap();
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    rows.unwrap().map(Result::unwrap).collect()
}

async fn secrets_in_use() {
    let (dir, world) = a_folder();
    let secrets = Secrets::new(world.store.clone(), "d-1");
    let database = dir.path().join("home.db");
    let in_database = "SELECT key, value FROM secrets";

    let shown = secrets.set_secret(BROUT, "s1").await.unwrap();
    assert_eq!(shown, SECRET_IN_KEYCHAIN);
    assert_eq!(world.store.setting(BROUT), SECRET_IN_KEYCHAIN);
    assert_eq!(secrets.secret(BROUT).await.unwrap(), "s1");
    assert_eq!(rows(&database, in_database), []);

    let copy = dir.path().join("copy.db");
    secrets.snapshot(&copy).await.unwrap();
    assert_eq!(rows(&copy, in_database), [(BROUT.into(), "s1".into())]);
    assert_eq!(rows(&database, in_database), []);

    let fence = world.store.home().fence();
    let refused = secrets.set_secret(BROUT, "s2").await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "the home is moving; this database takes no writes until the move ends"
    );
    drop(fence);
    assert_eq!(secrets.secret(BROUT).await.unwrap(), "s1");

    let refused = secrets.set_secret(OPENAI, "refuse").await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "the keychain refused attnx.openai_key: locked"
    );
    assert_eq!(world.store.setting(OPENAI), "");

    assert_eq!(secrets.set_secret(BROUT, "").await.unwrap(), "");
    assert_eq!(secrets.secret(BROUT).await.unwrap(), "");
    secrets.set_secret(ANTHROPIC, "a1").await.unwrap();
    forget_secrets_in_keychain("d-1").await.unwrap();
}

#[test]
fn secrets_go_to_the_keychain_of_a_machine_that_has_one() {
    let (asked, kept) = with_a_keychain("secrets");
    assert_eq!(
        asked[..4],
        [
            "PUT brout.secrets s1".to_string(),
            "PUT attnx.openai_key refuse".into(),
            "DELETE brout.secrets".into(),
            "PUT attnx.anthropic_key a1".into(),
        ]
    );
    let mut forgotten = asked[4..].to_vec();
    forgotten.sort();
    let mut every_secret: Vec<String> = setting::all()
        .filter(|known| known.kind == Kind::Secret)
        .map(|known| format!("DELETE {}", known.key))
        .collect();
    every_secret.sort();
    assert_eq!(forgotten, every_secret);
    assert!(kept.is_empty(), "{kept:?}");
}

async fn secrets_that_moved() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE secrets (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO secrets VALUES ('refused', 'refuse'), ('taken', 't'), ('unanswered', 'hang'), ('later', 'l');
         INSERT INTO settings SELECT key, 'before' FROM secrets;",
    )
    .unwrap();
    let (ctx, giving_up) = CancelCtx::background().with_cancel();
    let mut moving = tokio::task::spawn_blocking(move || {
        let logged = Mutex::new(Vec::new());
        let logf = |line| logged.lock().unwrap().push(line);
        keep_moved_secrets(&ctx, &conn, "d-1", logf).unwrap();
        (conn, logged.into_inner().unwrap())
    });
    tokio::select! {
        held = tokio::task::spawn_blocking(|| control("/held")) => held.unwrap(),
        ended = &mut moving => panic!("the move ended before the keychain held a secret: {:?}", ended.map(drop)),
    }
    giving_up.cancel();
    let (conn, logged) = moving.await.unwrap();

    let kept = |key: &str, why: &str| {
        format!(
            "home move: keeping secret {key} in attn database because the keychain did not take it: {why}"
        )
    };
    assert_eq!(
        logged,
        [
            kept("refused", "locked"),
            kept(
                "unanswered",
                "timed out waiting for keychain: context canceled"
            ),
        ]
    );
    let listed = |query: &str| {
        let mut statement = conn.prepare(query).unwrap();
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
        let rows: Vec<(String, String)> = rows.unwrap().map(Result::unwrap).collect();
        rows
    };
    let pair = |key: &str, value: &str| (key.to_string(), value.to_string());
    assert_eq!(
        listed("SELECT key, value FROM secrets ORDER BY rowid"),
        [
            pair("refused", "refuse"),
            pair("unanswered", "hang"),
            pair("later", "l")
        ]
    );
    assert_eq!(
        listed("SELECT key, value FROM settings ORDER BY key"),
        [
            pair("later", SECRET_IN_DATABASE),
            pair("refused", SECRET_IN_DATABASE),
            pair("taken", SECRET_IN_KEYCHAIN),
            pair("unanswered", SECRET_IN_DATABASE),
        ]
    );
    tokio::task::spawn_blocking(|| {
        control("/release");
        control("/gone");
    })
    .await
    .unwrap();
}

#[test]
fn a_moved_secret_stays_in_the_database_when_the_keychain_does_not_take_it() {
    let (asked, kept) = with_a_keychain("moved");
    assert_eq!(
        asked,
        [
            "PUT refused refuse",
            "PUT taken t",
            "PUT unanswered hang",
            "DELETE unanswered",
        ]
    );
    assert_eq!(kept, BTreeMap::from([("taken".into(), "t".into())]));
}

async fn secrets_with_a_silent_keychain() {
    tokio::time::pause();
    let forgotten = forget_secrets_in_keychain("d-1").await;
    assert_eq!(
        forgotten.unwrap_err().to_string(),
        "the keychain did not answer within 5s: context deadline exceeded"
    );

    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE secrets (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO secrets VALUES ('one', '1');
         INSERT INTO settings VALUES ('one', 'before');",
    )
    .unwrap();
    let ctx = CancelCtx::background();
    let runtime = tokio::runtime::Handle::current();
    let (answer, moved) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _runtime = runtime.enter();
        let logged = Mutex::new(Vec::new());
        let logf = |line| logged.lock().unwrap().push(line);
        keep_moved_secrets(&ctx, &conn, "d-1", logf).unwrap();
        let shown = conn.query_row("SELECT value FROM settings", [], |row| {
            row.get::<_, String>(0)
        });
        let _ = answer.send((shown.unwrap(), logged.into_inner().unwrap()));
    });
    let (shown, logged) = moved.await.unwrap();
    assert_eq!(shown, SECRET_IN_DATABASE);
    assert_eq!(
        logged,
        [
            "home move: keeping secret one in attn database because the keychain did not take it: timed out waiting for keychain: context deadline exceeded"
        ]
    );
}

#[test]
fn a_keychain_that_never_answers_is_given_up() {
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let ran = Command::new(std::env::current_exe().unwrap())
        .args(["a_process_uses_the_keychain", "--exact", "--nocapture"])
        .env(SCENE, "silent")
        .env(
            "ATTN_TEST_KEYCHAIN",
            format!("http://{}/", silent.local_addr().unwrap()),
        )
        .output()
        .unwrap();
    assert!(ran.status.success(), "{ran:?}");
}

#[test]
fn a_phones_own_bell_wins_over_the_bell_of_the_session() {
    let bell = |device: &str, level: &str| PhonePushBell {
        device_id: device.into(),
        level: level.into(),
        ..PhonePushBell::default()
    };
    let bells = [
        bell("phone-a", "none"),
        bell("", "attention"),
        bell("phone-b", "all"),
    ];
    let level = |bells: &[PhonePushBell], device| {
        effective_phone_push_bell(bells, device).map(|bell| bell.level)
    };
    assert_eq!(level(&bells, "phone-a").as_deref(), Some("none"));
    assert_eq!(level(&bells, "phone-b").as_deref(), Some("all"));
    assert_eq!(level(&bells, "phone-c").as_deref(), Some("attention"));
    assert_eq!(level(&bells, "").as_deref(), Some("attention"));
    assert_eq!(level(&bells[..1], "phone-c"), None);
    assert_eq!(level(&bells[..1], ""), None);
}
