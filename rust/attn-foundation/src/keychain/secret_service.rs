//! The keychain of a Linux desktop: the Secret Service on the session's D-Bus.

use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use zbus::message::Body;
use zbus::zvariant::{DynamicType, ObjectPath, OwnedObjectPath, OwnedValue, Type, Value};
use zbus::{Connection, MatchRule, MessageStream, connection};

use super::Fault;
use crate::config;

const NAME: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const DEFAULT: &str = "/org/freedesktop/secrets/aliases/default";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const ITEM: &str = "org.freedesktop.Secret.Item";
const PROMPT: &str = "org.freedesktop.Secret.Prompt";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const SESSION: &str = "org.freedesktop.Secret.Session";

// Go's own number. A healthy session D-Bus answers NameHasOwner in milliseconds; 5 s is a tripwire for a wedged bus.
const PROBE_LIMIT: Duration = Duration::from_secs(5);

/// The session, the parameters of its encryption, the value and its content type.
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

fn told(err: zbus::Error) -> String {
    match err {
        zbus::Error::MethodError(_, Some(why), _) => why,
        zbus::Error::MethodError(name, None, _) => name.to_string(),
        err => err.to_string(),
    }
}

/// Called on the call's own thread. Only a local unix socket, so the secrets are never sent over a network. It never starts a bus.
#[expect(
    clippy::disallowed_methods,
    reason = "secret service client runs on a dedicated blocking thread"
)]
fn bus_address() -> Result<String, String> {
    let mut address = config::env("DBUS_SESSION_BUS_ADDRESS");
    if address.is_empty() || address == "autolaunch:" {
        let mut dir = config::env("XDG_RUNTIME_DIR");
        if dir.is_empty() {
            dir = format!("/run/user/{}", unsafe { libc::getuid() });
        }
        let bus = attn_rt::golang::filepath::join(&[&dir, "bus"]);
        if !attn_rt::files::here(|fs| fs.metadata(&bus).is_ok()) {
            return Err("no session bus: DBUS_SESSION_BUS_ADDRESS is unset and $XDG_RUNTIME_DIR/bus does not exist".into());
        }
        let escape = |b: u8| match b {
            b if b.is_ascii_alphanumeric() || b"-_/.\\*".contains(&b) => char::from(b).to_string(),
            b => format!("%{b:02x}"),
        };
        address = format!("unix:path={}", bus.bytes().map(escape).collect::<String>());
    }
    if !address.split(';').all(|entry| entry.starts_with("unix:")) {
        let address = attn_rt::golang::quote(&address);
        return Err(format!(
            "session bus address {address} is not a local unix socket"
        ));
    }
    Ok(address)
}

async fn connect() -> Result<Connection, String> {
    let address = bus_address()?;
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

/// A runtime of the call's own thread. The connection's tasks run on it and end with it.
fn block_on<T>(work: impl Future<Output = Result<T, Fault>>) -> Result<T, Fault> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;
    runtime.block_on(work)
}

#[expect(
    clippy::disallowed_methods,
    reason = "it limits a call over the D-Bus socket"
)]
pub fn present() -> bool {
    let probe = async {
        let conn = connect().await?;
        let bus = zbus::fdo::DBusProxy::new(&conn).await.map_err(told)?;
        let name = zbus::names::BusName::try_from(NAME).map_err(|err| err.to_string())?;
        if bus.name_has_owner(name).await.unwrap_or(false) {
            return Ok(true);
        }
        let names = bus.list_activatable_names().await;
        let names = names.map_err(|err| err.to_string())?;
        Ok(names.iter().any(|name| name.as_str() == NAME))
    };
    let limited = async {
        tokio::time::timeout(PROBE_LIMIT, probe)
            .await
            .unwrap_or(Ok(false))
    };
    block_on(limited).unwrap_or(false)
}

struct Service(Connection);

impl Service {
    async fn open() -> Result<Service, String> {
        connect().await.map(Service)
    }

    async fn call(
        &self,
        at: &ObjectPath<'_>,
        interface: &str,
        method: &str,
        args: &(impl serde::Serialize + DynamicType),
    ) -> Result<Body, String> {
        let called = self
            .0
            .call_method(Some(NAME), at, Some(interface), method, args);
        Ok(called.await.map_err(told)?.body())
    }

    async fn session(&self) -> Result<OwnedObjectPath, String> {
        let args = ("plain", Value::from(""));
        let opened = self.call(&root(), SERVICE, "OpenSession", &args).await?;
        let (_, session): (OwnedValue, OwnedObjectPath) = read(&opened)?;
        Ok(session)
    }

    async fn end(&self, session: &OwnedObjectPath) {
        let _ = self.call(session, SESSION, "Close", &()).await;
    }

    /// The login collection, or the default one where there is no login collection.
    async fn collection(&self) -> ObjectPath<'static> {
        let args = (SERVICE, "Collections");
        let properties = "org.freedesktop.DBus.Properties";
        let held = self.call(&root(), properties, "Get", &args).await;
        let held = held.and_then(|held| read::<OwnedValue>(&held));
        let held = held.map(|held| Vec::<OwnedObjectPath>::try_from(held).unwrap_or_default());
        let has_login = held.is_ok_and(|held| held.iter().any(|path| path.as_str() == LOGIN));
        ObjectPath::from_static_str_unchecked(if has_login { LOGIN } else { DEFAULT })
    }

    async fn unlock(&self, what: &ObjectPath<'_>) -> Result<(), String> {
        let args = (vec![what],);
        let answer = self.call(&root(), SERVICE, "Unlock", &args).await?;
        let (mut unlocked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = read(&answer)?;
        if let Some(result) = self.prompt(&prompt).await? {
            unlocked.extend(Vec::<OwnedObjectPath>::try_from(result).unwrap_or_default());
        }
        match &unlocked[..] {
            [one] if what.as_str() == DEFAULT || one.as_str() == what.as_str() => Ok(()),
            _ => Err(format!(
                "failed to unlock correct collection '{}'",
                what.as_str()
            )),
        }
    }

    /// Shows the prompt that the service asks for, if any, and waits until the user has answered it.
    async fn prompt(&self, prompt: &OwnedObjectPath) -> Result<Option<OwnedValue>, String> {
        if prompt.as_str() == "/" {
            return Ok(None);
        }
        let completed = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path(prompt.as_str())
            .and_then(|rule| rule.interface(PROMPT))
            .and_then(|rule| rule.member("Completed"))
            .map_err(told)?
            .build();
        let signals = MessageStream::for_match_rule(completed, &self.0, None).await;
        let mut signals = signals.map_err(told)?;
        self.call(prompt, PROMPT, "Prompt", &("",)).await?;
        let Some(Ok(signal)) = signals.next().await else {
            let prompt = prompt.as_str();
            return Err(format!(
                "the session bus closed while prompt {prompt} was open"
            ));
        };
        let (dismissed, result): (bool, OwnedValue) = read(&signal.body())?;
        if dismissed {
            return Err("the keyring's prompt was dismissed".into());
        }
        Ok(Some(result))
    }

    async fn find(&self, service: &str, user: &str) -> Result<OwnedObjectPath, Fault> {
        let collection = self.collection().await;
        self.unlock(&collection).await?;
        let search = (attributes(service, user),);
        let found = self
            .call(&collection, COLLECTION, "SearchItems", &search)
            .await?;
        let found: Vec<OwnedObjectPath> = read(&found)?;
        found.into_iter().next().ok_or(Fault::NotFound)
    }
}

fn root() -> ObjectPath<'static> {
    ObjectPath::from_static_str_unchecked(ROOT)
}

fn read<T: DeserializeOwned + Type>(body: &Body) -> Result<T, String> {
    body.deserialize().map_err(told)
}

fn attributes<'a>(service: &'a str, user: &'a str) -> HashMap<&'a str, &'a str> {
    HashMap::from([("username", user), ("service", service)])
}

pub fn get(service: &str, user: &str) -> Result<String, Fault> {
    block_on(async {
        let secrets = Service::open().await?;
        let item = secrets.find(service, user).await?;
        let session = secrets.session().await?;
        let read_item = async {
            secrets.unlock(&item).await?;
            let args = (&session,);
            let secret = secrets.call(&item, ITEM, "GetSecret", &args).await?;
            let ((_, _, value, _),): (Secret,) = read(&secret)?;
            Ok(String::from_utf8_lossy(&value).into_owned())
        };
        let value = read_item.await;
        secrets.end(&session).await;
        value
    })
}

pub fn set(service: &str, user: &str, secret: &str) -> Result<(), Fault> {
    block_on(async {
        let secrets = Service::open().await?;
        let session = secrets.session().await?;
        let stored = async {
            let collection = secrets.collection().await;
            secrets.unlock(&collection).await?;
            let label = format!("Password for '{user}' on '{service}'");
            let properties = HashMap::from([
                ("org.freedesktop.Secret.Item.Label", Value::from(label)),
                (
                    "org.freedesktop.Secret.Item.Attributes",
                    Value::from(attributes(service, user)),
                ),
            ]);
            let content_type = "text/plain; charset=utf-8";
            let secret = (&session, &[] as &[u8], secret.as_bytes(), content_type);
            let args = (properties, secret, true);
            let created = secrets
                .call(&collection, COLLECTION, "CreateItem", &args)
                .await?;
            let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = read(&created)?;
            secrets.prompt(&prompt).await?;
            Ok(())
        };
        let stored = stored.await;
        secrets.end(&session).await;
        stored
    })
}

pub fn delete(service: &str, user: &str) -> Result<(), Fault> {
    block_on(async {
        let secrets = Service::open().await?;
        let item = secrets.find(service, user).await?;
        let deleted = secrets.call(&item, ITEM, "Delete", &()).await?;
        secrets.prompt(&read(&deleted)?).await?;
        Ok(())
    })
}
