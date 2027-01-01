//! The D-Bus of the user's session on Linux, on which the keychain and the systemd user manager answer.

use attn_rt::files;
use attn_rt::golang::{filepath, quote};
use zbus::{Connection, connection};

use crate::config;

pub fn told(err: zbus::Error) -> String {
    match err {
        zbus::Error::MethodError(_, Some(why), _) => why,
        zbus::Error::MethodError(name, None, _) => name.to_string(),
        err => err.to_string(),
    }
}

/// Only a local unix socket, so that nothing said on it, such as a secret, goes over a network. It never starts a bus.
async fn bus_address() -> Result<String, String> {
    let mut address = config::env("DBUS_SESSION_BUS_ADDRESS");
    if address.is_empty() || address == "autolaunch:" {
        let mut dir = config::env("XDG_RUNTIME_DIR");
        if dir.is_empty() {
            dir = format!("/run/user/{}", unsafe { libc::getuid() });
        }
        let bus = filepath::join(&[&dir, "bus"]);
        let socket = bus.clone();
        let exists = files::run(move |fs| fs.metadata(&socket).is_ok()).await;
        if !exists {
            return Err("no session bus: DBUS_SESSION_BUS_ADDRESS is unset and $XDG_RUNTIME_DIR/bus does not exist".into());
        }
        let escape = |b: u8| match b {
            b if b.is_ascii_alphanumeric() || b"-_/.\\*".contains(&b) => char::from(b).to_string(),
            b => format!("%{b:02x}"),
        };
        address = format!("unix:path={}", bus.bytes().map(escape).collect::<String>());
    }
    if !address.split(';').all(|entry| entry.starts_with("unix:")) {
        let address = quote(&address);
        return Err(format!(
            "session bus address {address} is not a local unix socket"
        ));
    }
    Ok(address)
}

pub async fn connect() -> Result<Connection, String> {
    let address = bus_address().await?;
    let mut last = String::new();
    for entry in address.split(';') {
        let connecting = async { connection::Builder::address(entry)?.build().await };
        match connecting.await {
            Ok(conn) => return Ok(conn),
            Err(err) => last = told(err),
        }
    }
    Err(last)
}
