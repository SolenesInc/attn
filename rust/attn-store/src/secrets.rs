use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::keychain::Keychain;
use attn_foundation::setting::{self, SECRET_IN_DATABASE, SECRET_IN_KEYCHAIN};
use attn_rt::golang::{self, quote};
use attn_rt::{CancelCtx, db, files};
use rusqlite::{Connection, OptionalExtension};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::error::{Doing, Kind, Result, StoreError};
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

// Go's number: a healthy macOS Keychain or unlocked Linux Secret Service answers in milliseconds; 5 s is a tripwire for
// a locked or headless prompt nobody answers, so boot and bridge finish never hang.
const MOVED_SECRET_KEYCHAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// The secrets of the home, and the keychain they are kept in when the machine has one. It holds the lock on writes, so
/// the daemon makes one and clones it: writes of secrets take their turn.
#[derive(Clone)]
pub struct Secrets {
    store: Store,
    keychain_of: Arc<str>,
    writes: Arc<tokio::sync::Mutex<()>>,
}

fn secret_keys() -> impl Iterator<Item = &'static str> {
    setting::all()
        .filter(|known| known.kind == setting::Kind::Secret)
        .map(|known| &*known.key)
}

async fn keychain_of(daemon_id: &str) -> Option<Keychain> {
    if daemon_id.is_empty() {
        return None;
    }
    Keychain::find(daemon_id).await
}

fn fenced() -> StoreError {
    StoreError::of(
        Kind::Fenced,
        "the home is moving; this database takes no writes until the move ends",
    )
}

pub async fn read_secret_in_keychain(daemon_id: &str, key: &str) -> Result<String> {
    let Some(keychain) = keychain_of(daemon_id).await else {
        return Err(StoreError::new(format!(
            "{key} is in the keychain, and attn finds no keychain on this machine"
        )));
    };
    Ok(keychain.get(key).await?)
}

async fn delete_each_secret(daemon_id: &str) -> Result<()> {
    let Some(keychain) = keychain_of(daemon_id).await else {
        return Ok(());
    };
    let mut refused = Vec::new();
    for key in secret_keys() {
        if let Err(why) = keychain.delete(key).await {
            refused.push(format!("the keychain refused to delete {key}: {why}"));
        }
    }
    match refused.is_empty() {
        true => Ok(()),
        false => Err(StoreError::new(refused.join("\n"))),
    }
}

/// A keychain can keep a call unanswered for good, so no Lifetime counts the task that makes it. The task runs to its end
/// also when nobody waits for it any more.
fn outside_the_daemons_lifetime(work: impl Future<Output = ()> + Send + 'static) {
    #[expect(
        clippy::disallowed_methods,
        reason = "keychain secret transfer runs outside the daemon lifetime"
    )]
    tokio::spawn(work);
}

/// Deletes every secret that the daemon keeps in this machine's keychain.
pub async fn forget_secrets_in_keychain(daemon_id: &str) -> Result<()> {
    if daemon_id.is_empty() {
        return Ok(());
    }
    let daemon_id = daemon_id.to_string();
    let (answer, answered) = oneshot::channel();
    outside_the_daemons_lifetime(async move {
        let _ = answer.send(delete_each_secret(&daemon_id).await);
    });
    let (limit, _limit) = CancelCtx::background().with_timeout(MOVED_SECRET_KEYCHAIN_TIMEOUT);
    match limit.wait(answered).await {
        Ok(done) => done.expect("the task answers before it ends"),
        Err(gave_up) => Err(StoreError::new(format!(
            "the keychain did not answer within {}: {gave_up}",
            golang::duration_string(MOVED_SECRET_KEYCHAIN_TIMEOUT)
        ))),
    }
}

enum MovedSecret {
    Stored,
    NoKeychain,
    Refused(String),
    GaveUp(String),
}

/// A secret that the keychain takes after nobody waits for it is deleted again, because the database keeps it then.
async fn set_moved_secret(ctx: &CancelCtx, daemon_id: &str, key: &str, value: &str) -> MovedSecret {
    let (limit, _limit) = ctx.with_timeout(MOVED_SECRET_KEYCHAIN_TIMEOUT);
    let (answer, mut answered) = oneshot::channel();
    let (daemon_id, key, value) = (daemon_id.to_string(), key.to_string(), value.to_string());
    outside_the_daemons_lifetime(async move {
        let Some(keychain) = keychain_of(&daemon_id).await else {
            let _ = answer.send(MovedSecret::NoKeychain);
            return;
        };
        match keychain.set(&key, &value).await {
            Err(why) => {
                let _ = answer.send(MovedSecret::Refused(why));
            }
            Ok(()) => {
                if answer.send(MovedSecret::Stored).is_err() {
                    let _ = keychain.delete(&key).await;
                }
            }
        }
    });
    match limit.wait(&mut answered).await {
        Ok(done) => done.expect("the task answers before it ends"),
        Err(gave_up) => {
            answered.close();
            let late = || MovedSecret::GaveUp(format!("timed out waiting for keychain: {gave_up}"));
            answered.try_recv().unwrap_or_else(|_| late())
        }
    }
}

/// In the transaction of a home's move: puts the secrets that came with the home into this
/// machine's keychain, and leaves in the database what the keychain does not take. It blocks, so it is for a thread that
/// may, inside the runtime.
pub fn keep_moved_secrets(
    ctx: &CancelCtx,
    tx: &Connection,
    daemon_id: &str,
    logf: impl Fn(String),
) -> Result<()> {
    let moved: Vec<(String, String)> =
        tx.all("SELECT key, value FROM main.secrets", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    let mut skip_keychain = daemon_id.is_empty();
    for (key, value) in moved {
        let mut shown = SECRET_IN_DATABASE;
        if !skip_keychain {
            let set = set_moved_secret(ctx, daemon_id, &key, &value);
            let kept = |why: &str| {
                logf(format!(
                    "home move: keeping secret {key} in attn database because the keychain did not take it: {why}"
                ));
            };
            #[expect(
                clippy::disallowed_methods,
                reason = "keychain secret transfer runs outside the daemon lifetime"
            )]
            let moved = Handle::current().block_on(set);
            match moved {
                MovedSecret::Stored => {
                    tx.exec("DELETE FROM main.secrets WHERE key = ?", [&key])?;
                    shown = SECRET_IN_KEYCHAIN;
                }
                MovedSecret::NoKeychain => skip_keychain = true,
                MovedSecret::Refused(why) => kept(&why),
                MovedSecret::GaveUp(why) => {
                    kept(&why);
                    skip_keychain = true;
                }
            }
        }
        tx.exec(
            "UPDATE main.settings SET value = ? WHERE key = ?",
            [shown, &key],
        )?;
    }
    Ok(())
}

impl Secrets {
    /// `keychain_of` is the daemon's id, under which the keychain keeps its secrets. Empty keeps them in the database.
    pub fn new(store: Store, keychain_of: &str) -> Secrets {
        Secrets {
            store,
            keychain_of: keychain_of.into(),
            writes: Arc::default(),
        }
    }

    pub fn keychain_daemon_id(&self) -> &str {
        &self.keychain_of
    }

    /// Empty when the secret is not set.
    pub async fn secret(&self, key: &str) -> Result<String> {
        match self.store.setting(key).as_str() {
            "" => return Ok(String::new()),
            SECRET_IN_KEYCHAIN => return read_secret_in_keychain(&self.keychain_of, key).await,
            _ => {}
        }
        let key = key.to_string();
        let read = move |files: &Files| {
            let query = "SELECT value FROM secrets WHERE key = ?";
            let value = files.home().value::<String>(query, [&key]).optional();
            let value = value.doing(|| format!("read secret {}", quote(&key)))?;
            Ok(value.unwrap_or_default())
        };
        self.store.0.read(read).await
    }

    /// Answers with what the setting of the key shows afterwards. An empty value removes the secret. Once it has
    /// started it runs to its end, also when the caller no longer waits.
    pub async fn set_secret(&self, key: &str, value: &str) -> Result<String> {
        let (secrets, key, value) = (self.clone(), key.to_string(), value.to_string());
        let (answer, answered) = oneshot::channel();
        outside_the_daemons_lifetime(async move {
            let _ = answer.send(secrets.set_in_turn(&key, &value).await);
        });
        answered.await.expect("the task answers before it ends")
    }

    async fn set_in_turn(&self, key: &str, value: &str) -> Result<String> {
        let _turn = self.writes.lock().await;
        self.secret_writable().await?;
        let keychain = keychain_of(&self.keychain_of).await;
        let in_keychain = || self.store.setting(key) == SECRET_IN_KEYCHAIN;
        if value.is_empty() {
            if in_keychain() {
                let Some(keychain) = keychain else {
                    return Err(StoreError::new(format!(
                        "{key} is in the keychain, and attn finds no keychain on this machine to delete it from"
                    )));
                };
                let deleted = keychain.delete(key).await;
                deleted.map_err(|why| format!("the keychain refused to delete {key}: {why}"))?;
            }
            self.write_secret(key, "", "").await?;
            return Ok(String::new());
        }
        if let Some(keychain) = keychain {
            let set = keychain.set(key, value).await;
            set.map_err(|why| format!("the keychain refused {key}: {why}"))?;
            self.write_secret(key, "", SECRET_IN_KEYCHAIN).await?;
            return Ok(SECRET_IN_KEYCHAIN.into());
        }
        if in_keychain() {
            return Err(StoreError::new(format!(
                "{key} is in the keychain, and attn finds no keychain on this machine to replace it"
            )));
        }
        self.write_secret(key, value, SECRET_IN_DATABASE).await?;
        Ok(SECRET_IN_DATABASE.into())
    }

    async fn secret_writable(&self) -> Result<()> {
        let writable = |files: &Files| match files.store.writes.fenced() {
            true => Err(fenced()),
            false => Ok(()),
        };
        self.store.0.read(writable).await
    }

    async fn write_secret(&self, key: &str, in_database: &str, shown: &'static str) -> Result<()> {
        let (key, in_database) = (key.to_string(), in_database.to_string());
        let write = move |files: &mut Files| {
            if files.store.writes.fenced() {
                return Err(fenced());
            }
            let tx = files.begin()?;
            let written = match in_database.as_str() {
                "" => tx.exec("DELETE FROM secrets WHERE key = ?", [&key]),
                value => tx.exec(
                    "INSERT INTO secrets (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [&key, value],
                ),
            };
            written.doing(|| format!("set secret {}", quote(&key)))?;
            tx.exec(
                "INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)",
                [&key, shown],
            )
            .doing(|| format!("set setting {}", quote(&key)))?;
            tx.commit()
                .doing(|| format!("set secret {}", quote(&key)))?;
            let mut settings = files.store.home_settings.write();
            settings.insert(key, shown.into());
            Ok(())
        };
        self.store.0.locked(write).await
    }

    /// `HomeStore::snapshot`, with the secrets that are in the keychain written into the copy.
    pub async fn snapshot(&self, to: &Path) -> Result<()> {
        let secrets = self.clone();
        let carry = move |copy: &Path| secrets.carry_keychain_secrets(copy);
        self.store.home().snapshot(to, carry).await
    }

    fn carry_keychain_secrets(&self, path: &Path) -> Result<()> {
        let in_keychain = |key: &&str| self.store.setting(key) == SECRET_IN_KEYCHAIN;
        let held: Vec<&str> = secret_keys().filter(in_keychain).collect();
        if held.is_empty() {
            return Ok(());
        }
        let runtime = Handle::current();
        #[expect(
            clippy::disallowed_methods,
            reason = "keychain secret transfer runs outside the daemon lifetime"
        )]
        let value = |key| Ok((key, runtime.block_on(self.secret(key))?));
        let values: Vec<(&str, String)> = held.into_iter().map(value).collect::<Result<_>>()?;
        #[expect(
            clippy::disallowed_methods,
            reason = "keychain secret transfer runs on the database worker thread"
        )]
        let copy = files::here(|fs| db::connect_as_it_is(fs, path))?;
        for (key, value) in values {
            copy.exec(
                "INSERT INTO secrets (key, value) VALUES (?, ?)",
                [key, &value],
            )
            .doing(|| format!("carry secret {}", quote(key)))?;
        }
        Ok(())
    }
}
