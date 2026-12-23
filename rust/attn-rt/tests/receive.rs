use std::sync::Arc;
use std::time::Duration;

use attn_protocol::DelegateStatusMessage;
use attn_rt::receive::{
    Arrival, Client, Commands, Denied, Host, Route, SocketCaller, everyone, within_profile,
};
use attn_rt::socket::{self, Limits};
use attn_rt::{BoxFuture, KeyedOrder, Lifetime};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

type Borrowed<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

struct App {
    order: KeyedOrder<String>,
}

impl Client for App {
    fn announced(&self) -> bool {
        true
    }

    fn arrival(&self) -> Arrival {
        Arrival {
            profile: String::new(),
            ctx: attn_rt::CancelCtx::background(),
        }
    }

    fn order(&self) -> &KeyedOrder<String> {
        &self.order
    }
}

/// Terminal t-own runs session s-own of profile p-own; session s-named belongs to profile p-named.
struct Daemon {
    commands: Commands<Daemon>,
    life: Lifetime,
}

impl Host for Daemon {
    type Client = App;

    fn commands(&self) -> &Commands<Daemon> {
        &self.commands
    }

    fn life(&self) -> &Lifetime {
        &self.life
    }

    fn logf(&self, _: &str) {}

    fn recovering(&self) -> bool {
        false
    }

    fn command_error(&self, _: &Arc<App>, _: &str, _: &str) {}

    fn hang_up_unannounced(&self, _: &Arc<App>, _: &str) {}

    fn socket_caller<'a>(&'a self, frame: &'a [u8]) -> Borrowed<'a, SocketCaller> {
        let fields: Value = serde_json::from_slice(frame).unwrap();
        let own = fields["caller_id"] == "t-own";
        Box::pin(async move {
            match own {
                true => SocketCaller {
                    session: "s-own".into(),
                    profile: "p-own".into(),
                },
                false => SocketCaller::default(),
            }
        })
    }

    fn session_profile<'a>(&'a self, session: &'a str) -> Borrowed<'a, String> {
        let profile = match session {
            "s-named" => "p-named",
            "s-own" => "p-own",
            _ => "",
        };
        Box::pin(async move { profile.to_string() })
    }
}

fn no_pause() -> BoxFuture<()> {
    Box::pin(async {})
}

async fn served(
    register: impl FnOnce(&mut Commands<Daemon>),
) -> (tempfile::TempDir, std::path::PathBuf) {
    let mut commands = Commands::default();
    register(&mut commands);
    let d = Arc::new(Daemon {
        commands,
        life: Lifetime::new(),
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("attn.sock");
    let limits = Limits {
        frame_bytes: 1 << 20,
        write_after_stop: Duration::from_secs(1),
        on_admitted: no_pause,
    };
    socket::serve(&d, &path, &Lifetime::new(), limits)
        .await
        .unwrap();
    (dir, path)
}

async fn ask(path: &std::path::Path, frame: Value) -> Value {
    let mut conn = UnixStream::connect(path).await.unwrap();
    conn.write_all(frame.to_string().as_bytes()).await.unwrap();
    let mut line = String::new();
    BufReader::new(conn).read_line(&mut line).await.unwrap();
    serde_json::from_str(&line).unwrap()
}

fn delegate_status(r: &mut Commands<Daemon>) {
    r.socket(
        |_, _, _: DelegateStatusMessage| async { json!({"ok": true}) },
        within_profile(|_: &Daemon, profile, _: &DelegateStatusMessage| {
            let refused = Err(Denied {
                reason: format!("checked as {profile}"),
            });
            Box::pin(async move { refused })
        })
        .caller_in(|m| m.source_session_id.as_deref()),
    );
}

#[tokio::test]
async fn a_socket_command_without_a_caller_is_checked_as_the_session_its_field_names() {
    let (_dir, path) = served(delegate_status).await;
    let named = ask(
        &path,
        json!({"cmd": "delegate_status", "id": "x", "source_session_id": " s-named "}),
    )
    .await;
    assert_eq!(named, json!({"ok": false, "error": "checked as p-named"}));
    let own = ask(&path, json!({"cmd": "delegate_status", "id": "x", "caller_id": "t-own", "source_session_id": "s-named"})).await;
    assert_eq!(own, json!({"ok": false, "error": "checked as p-own"}));
    let unknown = ask(
        &path,
        json!({"cmd": "delegate_status", "id": "x", "source_session_id": "s-gone"}),
    )
    .await;
    assert_eq!(unknown, json!({"ok": true}));
    let unnamed = ask(&path, json!({"cmd": "delegate_status", "id": "x"})).await;
    assert_eq!(unnamed, json!({"ok": true}));
}

#[tokio::test]
async fn a_command_a_package_leaves_out_is_refused_with_what_happens_in_its_place() {
    let (_dir, path) = served(|r| {
        r.left_out(
            Route::Socket,
            &["delegate"],
            "start the agent with attn delegate on the Go daemon",
        );
    })
    .await;
    let refused = ask(&path, json!({"cmd": "delegate"})).await;
    assert_eq!(
        refused,
        json!({"ok": false, "error": "delegate is not converted: start the agent with attn delegate on the Go daemon"})
    );
    let forgotten = ask(&path, json!({"cmd": "delegate_status"})).await;
    assert_eq!(
        forgotten,
        json!({"ok": false, "error": "delegate_status is not converted: this daemon runs only the commands it has converted"})
    );
}

#[test]
#[should_panic(expected = "commands neither served nor left out: [\"delegate_status\"]")]
fn a_daemon_that_forgot_a_command_never_starts() {
    let mut r: Commands<Daemon> = Commands::default();
    r.left_out(Route::BetweenMachines, &["delegate"], "nowhere");
    r.account_for(&["delegate", "delegate_status"]);
}

#[test]
#[should_panic(expected = "delegate_status is both served and left out on Socket")]
fn a_command_cannot_be_served_and_left_out_on_one_route() {
    let mut r: Commands<Daemon> = Commands::default();
    delegate_status(&mut r);
    r.left_out(Route::Socket, &["delegate_status"], "nowhere");
}

#[test]
#[should_panic(
    expected = "delegate_status names a caller field, which only a socket command reads"
)]
fn only_a_socket_command_names_its_caller_in_a_field() {
    let mut r: Commands<Daemon> = Commands::default();
    r.app(
        |_, _, _: DelegateStatusMessage| async {},
        attn_rt::receive::Holds,
        everyone::<Daemon, DelegateStatusMessage>("test")
            .caller_in(|m| m.source_session_id.as_deref()),
        attn_rt::receive::Recovery::Served,
        attn_rt::receive::Rules::default(),
    );
}
