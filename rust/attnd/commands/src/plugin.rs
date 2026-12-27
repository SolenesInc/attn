//! `attnd plugin`: installs, restarts, lists and removes plugins, which the running daemon does.

use std::time::Duration;

use attn::go::flag::{Flag, FlagDefault, FlagSet};
use attn_foundation::config;
use attn_modules::plugins::{MANIFEST_NAME, Manifest, is_git_source, load_manifest};
use attn_protocol::{PROTOCOL_VERSION, PluginInfo, PluginIssue};
use attn_rt::golang::text::os_error;
use attn_rt::golang::url::Url;
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, gojson, golang};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::error::ProtocolError;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{WebSocketStream, client_async_with_config};

use crate::analytics::{
    OnFlagError, UNKNOWN_COMMAND, exit, parse_flags, record_usage_error, set_command_path,
};
use crate::print_json;
use attnd_base::commands::output::{write_stderr, write_stdout};
use attnd_base::commands::{block_on, disk};
use attnd_base::{errprint, errprintln};

pub const USAGE: &str = "usage: attn plugin <command> [arguments]

Commands:
  install <source>          install a copy from a directory, a .tgz archive or a Git URL, replacing an installed copy
  link <dir>                link a local checkout, replacing an installed copy
  reload <name> [--no-install]
                            restart a plugin from its current files, running bun install first unless --no-install
  update <name>             install a copied plugin again from the source it was installed from
  enable <name>             enable a disabled plugin
  disable <name>            disable an installed plugin without removing its files
  list                      list installed plugins
  uninstall <name>          remove a plugin that drives no open session
  remove <name>             same as uninstall

install and link also take the source as --path <dir>. Replacing, reloading and
updating a plugin restart it without closing the sessions it drives; when a
replacement fails to start, attn restores the previous copy.
";

const CHANGE_LIMIT: Duration = Duration::from_mins(5);

const SWITCH_LIMIT: Duration = Duration::from_secs(30);

const LIST_LIMIT: Duration = Duration::from_secs(10);

const CLOSE_LIMIT: Duration = Duration::from_secs(5);

const MAX_MESSAGE_BYTES: usize = 16 << 20;

const PLUGINS_UPDATED: &str = "plugins_updated";

const ACTION_RESULT: &str = "plugin_action_result";

#[derive(Default, Serialize)]
pub struct Done {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    plugin: Option<Manifest>,
    #[serde(skip_serializing_if = "String::is_empty")]
    plugin_dir: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    link_target: String,
    name: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Listed {
    plugins: Option<Vec<PluginInfo>>,
    #[serde(skip_serializing_if = "has_no_issue")]
    issues: Option<Vec<PluginIssue>>,
}

fn has_no_issue(issues: &Option<Vec<PluginIssue>>) -> bool {
    issues.as_ref().is_none_or(Vec::is_empty)
}

pub fn run(args: &[String]) {
    let Some((command, args)) = args.split_first() else {
        write_stderr(USAGE.as_bytes());
        exit(1);
    };
    let command = command.as_str();
    match command {
        "help" | "--help" | "-h" => return write_stdout(USAGE.as_bytes()),
        "install" | "link" | "reload" | "update" | "enable" | "disable" | "list" | "uninstall"
        | "remove" => set_command_path(&format!("plugin {command}")),
        _ => {
            record_usage_error("plugin", UNKNOWN_COMMAND);
            errprint!("unknown plugin command: {command}\n{USAGE}");
            exit(1);
        }
    }
    let result = match command {
        "install" | "link" => install(command, args),
        "reload" => reload(args),
        "list" => list(),
        _ => act_on_named(command, args),
    };
    if let Err(err) = result {
        errprintln!("plugin {command}: {err}");
        exit(1);
    }
}

fn wrong_usage(usage: &str) -> ! {
    errprintln!("usage: attn plugin {usage}");
    exit(1);
}

/// The words between the flags, which may stand anywhere.
fn parse(flags: &mut FlagSet, args: &[String]) -> Vec<String> {
    let mut words = Vec::new();
    let mut args = args.to_vec();
    loop {
        let _ = parse_flags(flags, &args, OnFlagError::Exit);
        let Some((word, rest)) = flags.args().split_first() else {
            return words;
        };
        words.push(word.clone());
        args = rest.to_vec();
    }
}

fn install(verb: &str, args: &[String]) -> Result<(), String> {
    let set = format!("plugin {verb}");
    let path = Flag {
        name: "path",
        default: FlagDefault::String(""),
        usage: "local plugin directory",
    };
    let mut flags = FlagSet::new(&set, &[path]);
    let words = parse(&mut flags, args);
    let link = verb == "link";
    let source = match (&words[..], flags.string("path").trim()) {
        ([], path) => path,
        ([word], "") => word.trim(),
        _ => "",
    };
    if source.is_empty() {
        wrong_usage(if link {
            "link <dir>"
        } else {
            "install <source>"
        });
    }
    let source = if link || !is_git_source(source) {
        resolve_path(source)?
    } else {
        source.into()
    };
    let mut asked = json!({"cmd": "install_plugin", "source": source});
    if link {
        asked["link"] = true.into();
    }
    change(verb, &asked)
}

fn reload(args: &[String]) -> Result<(), String> {
    let no_install = Flag {
        name: "no-install",
        default: FlagDefault::Bool(false),
        usage: "restart without running bun install",
    };
    let mut flags = FlagSet::new("plugin reload", &[no_install]);
    let words = parse(&mut flags, args);
    let name = match &words[..] {
        [name] if !name.trim().is_empty() => name.trim(),
        _ => wrong_usage("reload <name> [--no-install]"),
    };
    let mut asked = json!({"cmd": "reload_plugin", "name": name});
    if flags.bool("no-install") {
        asked["skip_install"] = true.into();
    }
    change("reload", &asked)
}

fn act_on_named(verb: &str, args: &[String]) -> Result<(), String> {
    let name = match args {
        [name] if !name.trim().is_empty() => name.trim(),
        _ => wrong_usage(&format!("{verb} <name>")),
    };
    let asked = match verb {
        "update" => return change(verb, &json!({"cmd": "update_plugin", "name": name})),
        "enable" | "disable" => {
            json!({"cmd": "set_plugin_enabled", "name": name, "enabled": verb == "enable"})
        }
        _ => json!({"cmd": format!("{verb}_plugin"), "name": name}),
    };
    ask_daemon(&asked, ACTION_RESULT, Some(verb), SWITCH_LIMIT)?;
    let plugin_dir = match verb {
        "remove" => config::plugin_dir(),
        _ => String::new(),
    };
    print_json(&Done {
        ok: true,
        plugin_dir,
        name: name.into(),
        ..Done::default()
    });
    Ok(())
}

/// Asks for something that ends with an installed plugin, and prints that plugin.
fn change(verb: &str, asked: &Value) -> Result<(), String> {
    let event = ask_daemon(asked, ACTION_RESULT, Some(verb), CHANGE_LIMIT)?;
    let name = event["name"].as_str().unwrap_or_default().trim();
    if name.is_empty() {
        return Err("daemon returned no installed plugin name".into());
    }
    let plugin_dir = config::plugin_dir();
    let folder = filepath::join(&[&plugin_dir, name]);
    let manifest = filepath::join(&[&folder, MANIFEST_NAME]);
    let plugin = disk(|fs| load_manifest(fs, &manifest))
        .map_err(|err| format!("load installed plugin {}: {err}", quote(name)))?;
    let link = disk(|fs| fs.read_link(&folder));
    print_json(&Done {
        ok: true,
        plugin: Some(plugin),
        link_target: link.map_or_else(
            |_| String::new(),
            |target| target.to_string_lossy().into_owned(),
        ),
        name: name.into(),
        plugin_dir,
    });
    Ok(())
}

fn list() -> Result<(), String> {
    let asked = json!({"cmd": "list_plugins"});
    let event = ask_daemon(&asked, PLUGINS_UPDATED, None, LIST_LIMIT)?;
    let listed: Listed =
        serde_json::from_value(event).map_err(|err| format!("decode response: {err}"))?;
    print_json(&listed);
    Ok(())
}

fn resolve_path(path: &str) -> Result<String, String> {
    let home = || {
        config::user_home_dir().ok_or("resolve home directory: $HOME is not defined".to_string())
    };
    let path = match path.strip_prefix("~/") {
        Some(below) => filepath::join(&[&home()?, below]),
        None if path == "~" => home()?,
        None => path.into(),
    };
    filepath::abs(&path).map_err(|err| format!("resolve path {}: {}", quote(&path), os_error(&err)))
}

type Socket = WebSocketStream<TcpStream>;

/// Sends one command over the daemon's web socket and waits for the event that answers it.
fn ask_daemon(
    asked: &Value,
    event: &str,
    action: Option<&str>,
    limit: Duration,
) -> Result<Value, String> {
    let port = disk(|fs| config::ws_port(fs));
    let token = disk(|fs| config::client_token(fs));
    let hello = json!({
        "cmd": "client_hello",
        "client_kind": "attn-cli",
        "version": format!("protocol-{PROTOCOL_VERSION}"),
        "capabilities": [],
        "client_token": token,
    });
    let answer = block_on(async {
        let (ctx, _limit) = CancelCtx::background().with_timeout(limit);
        let mut socket = connect(&ctx, &port)
            .await
            .map_err(|err| format!("connect to daemon: failed to WebSocket dial: {err}"))?;
        send(&ctx, &mut socket, &hello).await?;
        receive(&ctx, &mut socket)
            .await
            .map_err(|err| format!("read daemon state: {err}"))?;
        send(&ctx, &mut socket, asked).await?;
        let answer = loop {
            let message = receive(&ctx, &mut socket)
                .await
                .map_err(|err| format!("wait for daemon response: {err}"))?;
            let Some(message) = gojson::read::<Value>(&message) else {
                continue;
            };
            if message["event"] == event && action.is_none_or(|action| message["action"] == action)
            {
                break message;
            }
        };
        #[expect(clippy::disallowed_methods, reason = "it limits a socket")]
        let _ = tokio::time::timeout(CLOSE_LIMIT, close(&mut socket)).await;
        Ok::<_, String>(answer)
    })?;
    if answer["success"] == false {
        return Err(match answer["error"].as_str() {
            None | Some("") => "plugin action failed".into(),
            Some(err) => err.into(),
        });
    }
    Ok(answer)
}

async fn connect(ctx: &CancelCtx, port: &str) -> Result<Socket, String> {
    let address = format!("127.0.0.1:{port}");
    let url = format!("ws://{address}/ws");
    Url::parse(&url).map_err(|err| format!("failed to parse url: {err}"))?;
    let asked = quote(&format!("http://{address}/ws"));
    let unanswered = |err: &str| format!("failed to send handshake request: Get {asked}: {err}");
    let number: u16 = port
        .parse()
        .map_err(|_| unanswered(&format!("dial tcp: address {port}: invalid port")))?;
    let dialed = ctx.wait(TcpStream::connect(("127.0.0.1", number))).await;
    let stream = dialed
        .map_err(|ended| unanswered(&ended.to_string()))?
        .map_err(|err| unanswered(&format!("dial tcp {address}: connect: {}", os_error(&err))))?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    let opened = ctx.wait(client_async_with_config(&url, stream, Some(config)));
    match opened.await {
        Ok(Ok((socket, _))) => Ok(socket),
        Ok(Err(Error::Http(answer))) => Err(format!(
            "expected handshake response status code 101 but got {}",
            answer.status().as_u16()
        )),
        Ok(Err(Error::Protocol(ProtocolError::HandshakeIncomplete))) => Err(unanswered("EOF")),
        Ok(Err(err)) => Err(unanswered(&err.to_string())),
        Err(ended) => Err(unanswered(&ended.to_string())),
    }
}

const CONNECTION_CLOSED: &str = "use of closed network connection";

async fn send(ctx: &CancelCtx, socket: &mut Socket, message: &Value) -> Result<(), String> {
    let message = golang::json(message).map_err(|err| err.to_string())?;
    let sent = ctx.wait(socket.send(Message::text(message))).await;
    let failed = match sent {
        Ok(Ok(())) => return Ok(()),
        Ok(Err(err)) => err.to_string(),
        Err(_) => CONNECTION_CLOSED.into(),
    };
    Err(format!(
        "write daemon command: failed to write msg: {failed}"
    ))
}

async fn receive(ctx: &CancelCtx, socket: &mut Socket) -> Result<Vec<u8>, String> {
    loop {
        let Ok(message) = ctx.wait(socket.next()).await else {
            return Err(format!("failed to get reader: {CONNECTION_CLOSED}"));
        };
        return match message {
            Some(Ok(Message::Text(text))) => Ok(text.as_bytes().to_vec()),
            Some(Ok(Message::Binary(data))) => Ok(data.to_vec()),
            Some(Ok(Message::Close(frame))) => Err(format!(
                "failed to get reader: received close frame: {}",
                close_words(frame.as_ref())
            )),
            Some(Ok(_)) => continue,
            Some(Err(Error::Capacity(_))) => Err(format!(
                "failed to read: read limited at {} bytes",
                MAX_MESSAGE_BYTES + 1
            )),
            None | Some(Err(Error::Protocol(ProtocolError::ResetWithoutClosingHandshake))) => {
                Err("failed to get reader: failed to read frame header: EOF".into())
            }
            Some(Err(err)) => Err(format!("failed to get reader: {err}")),
        };
    }
}

fn close_words(frame: Option<&CloseFrame>) -> String {
    let (code, reason) = frame.map_or((1005, ""), |frame| (frame.code.into(), &*frame.reason));
    let name = match code {
        1000 => "StatusNormalClosure",
        1001 => "StatusGoingAway",
        1002 => "StatusProtocolError",
        1003 => "StatusUnsupportedData",
        1005 => "StatusNoStatusRcvd",
        1007 => "StatusInvalidFramePayloadData",
        1008 => "StatusPolicyViolation",
        1009 => "StatusMessageTooBig",
        1010 => "StatusMandatoryExtension",
        1011 => "StatusInternalError",
        1012 => "StatusServiceRestart",
        1013 => "StatusTryAgainLater",
        1014 => "StatusBadGateway",
        _ => &format!("StatusCode({code})"),
    };
    format!("status = {name} and reason = {}", quote(reason))
}

/// Says goodbye and reads until the daemon has done the same.
async fn close(socket: &mut Socket) {
    let normal = CloseFrame {
        code: CloseCode::Normal,
        reason: "".into(),
    };
    if socket.close(Some(normal)).await.is_ok() {
        while let Some(Ok(message)) = socket.next().await {
            if message.is_close() {
                return;
            }
        }
    }
}
