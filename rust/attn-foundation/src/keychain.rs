//! The machine's keychain, in which the daemon keeps secrets under its own id.
//!
//! Each call runs on a thread of its own and to its end, also when nobody waits for it any more, because a keychain may
//! ask the user first and may wait for an answer for as long as they take.

use attn_rt::golang::quote;
use tokio::sync::oneshot;

use crate::config;

#[cfg(target_os = "linux")]
mod secret_service;
#[cfg(any(target_os = "macos", test))]
mod security;
mod served;

#[cfg(target_os = "linux")]
use secret_service as system;
#[cfg(target_os = "macos")]
use security as system;

const SERVICE: &str = "attn";

/// Why a keychain did not answer with an item.
#[derive(Debug, PartialEq)]
enum Fault {
    NotFound,
    Refused(String),
}

impl From<String> for Fault {
    fn from(why: String) -> Fault {
        Fault::Refused(why)
    }
}

impl Fault {
    fn told(self) -> String {
        match self {
            Fault::NotFound => "secret not found in keyring".into(),
            Fault::Refused(why) => why,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Keychain {
    /// The address of a test's keychain, or none for the system's.
    served: Option<String>,
    daemon: String,
}

enum Call {
    Get,
    Set(String),
    Delete,
}

impl Keychain {
    /// None on a machine that has no keychain.
    pub async fn find(daemon_id: &str) -> Option<Keychain> {
        let served = match config::env(config::TEST_KEYCHAIN_ENV) {
            served if served.is_empty() => None,
            served if served == config::NO_KEYCHAIN => return None,
            served => Some(served.trim_end_matches('/').to_string()),
        };
        let at = served.clone();
        let present = on_a_thread(move || {
            Ok(match at {
                Some(url) => served::present(&url),
                None => system::present(),
            })
        });
        present.await.unwrap_or(false).then(|| Keychain {
            served,
            daemon: daemon_id.into(),
        })
    }

    pub async fn get(&self, key: &str) -> Result<String, String> {
        self.call(key, Call::Get)
            .await
            .map_err(|fault| match fault {
                Fault::NotFound => format!("the keychain has no item for {key}"),
                Fault::Refused(why) => why,
            })
    }

    pub async fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let set = self.call(key, Call::Set(value.into())).await;
        set.map(drop).map_err(Fault::told)
    }

    /// An item that is not there is deleted already.
    pub async fn delete(&self, key: &str) -> Result<(), String> {
        match self.call(key, Call::Delete).await {
            Ok(_) | Err(Fault::NotFound) => Ok(()),
            Err(Fault::Refused(why)) => Err(why),
        }
    }

    async fn call(&self, key: &str, call: Call) -> Result<String, Fault> {
        let user = format!("{}/{key}", self.daemon);
        let served = self.served.clone();
        on_a_thread(move || match (served, call) {
            (Some(url), Call::Get) => served::call(&url, "GET", SERVICE, &user, ""),
            (Some(url), Call::Set(value)) => served::call(&url, "PUT", SERVICE, &user, &value),
            (Some(url), Call::Delete) => served::call(&url, "DELETE", SERVICE, &user, ""),
            (None, _) if !valid_name(&user) => Err(Fault::Refused(INVALID_NAME.into())),
            (None, Call::Get) => system::get(SERVICE, &user),
            (None, Call::Set(value)) => system::set(SERVICE, &user, &value).map(|()| String::new()),
            (None, Call::Delete) => system::delete(SERVICE, &user).map(|()| String::new()),
        })
        .await
    }
}

/// Deletes the entry in which a named instance's macOS app keeps the key of its Chromium cookies
/// (`chromium_keychain_service` in native/crates/attn-app/src/instance.rs). It never touches the default instance's.
pub async fn forget_instance_browser(instance: &str) -> Result<(), String> {
    if instance.is_empty() || !config::env(config::TEST_KEYCHAIN_ENV).is_empty() {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let entry = format!("{SERVICE}-{instance} Safe Storage");
        let forgotten = on_a_thread(move || security::forget(&entry, SERVICE)).await;
        forgotten.map_err(Fault::told)?;
    }
    Ok(())
}

async fn on_a_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Fault> + Send + 'static,
) -> Result<T, Fault> {
    let (answer, answered) = oneshot::channel();
    let thread = std::thread::Builder::new().name("keychain".into());
    #[expect(
        clippy::disallowed_methods,
        reason = "keychain operations run on a dedicated OS thread"
    )]
    let started = thread.spawn(move || {
        let _ = answer.send(work());
    });
    started.map_err(|err| format!("start a thread for the keychain: {err}"))?;
    let lost = || Fault::Refused(format!("the thread {} ended", quote("keychain")));
    answered.await.unwrap_or_else(|_| Err(lost()))
}

const INVALID_NAME: &str = "service and user names must not be empty or start with '-', and may hold only A-Z, a-z, 0-9 and _ @ + = : . / -";

/// What security(1) reads as plain text in a command line that it splits itself. The Secret Service takes any name, and
/// Go refuses the same ones there.
fn valid_name(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"_@+=:./-".contains(&b);
    !name.is_empty() && !name.starts_with('-') && name.bytes().all(plain)
}
