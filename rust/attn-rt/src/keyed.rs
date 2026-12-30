use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::{OwnedMutexGuard, watch};

use crate::BoxFuture;

struct Entry {
    lock: Arc<tokio::sync::Mutex<()>>,
    refs: usize,
}

pub struct KeyedLocks<K: Eq + Hash + Clone>(Arc<Mutex<HashMap<K, Entry>>>);

impl<K: Eq + Hash + Clone> Default for KeyedLocks<K> {
    fn default() -> Self {
        KeyedLocks(Arc::default())
    }
}

struct Lease<K: Eq + Hash + Clone> {
    table: Arc<Mutex<HashMap<K, Entry>>>,
    key: K,
}

impl<K: Eq + Hash + Clone> Drop for Lease<K> {
    fn drop(&mut self) {
        let mut table = self.table.lock();
        if let Some(entry) = table.get_mut(&self.key) {
            entry.refs -= 1;
            if entry.refs == 0 {
                table.remove(&self.key);
            }
        }
    }
}

#[must_use = "keep the guard until the work under this key ends"]
pub struct KeyedGuard<K: Eq + Hash + Clone> {
    _held: OwnedMutexGuard<()>,
    _lease: Lease<K>,
}

impl<K: Eq + Hash + Clone> KeyedLocks<K> {
    pub async fn lock(&self, key: K) -> KeyedGuard<K> {
        let (lock, lease) = {
            let mut table = self.0.lock();
            let entry = table.entry(key.clone()).or_insert_with(|| Entry {
                lock: Arc::default(),
                refs: 0,
            });
            entry.refs += 1;
            (
                entry.lock.clone(),
                Lease {
                    table: self.0.clone(),
                    key,
                },
            )
        };
        KeyedGuard {
            _held: lock.lock_owned().await,
            _lease: lease,
        }
    }

    pub fn len(&self) -> usize {
        self.0.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

type Command = BoxFuture<()>;

/// A send under a key: started in its turn, it hands on its `Answered` to whatever waits for the answer.
pub type Send<K> = Box<dyn FnOnce(Answered<K>) -> Command + std::marker::Send>;

enum Queued<K: Eq + Hash + Clone> {
    Command(Command),
    Send(Send<K>),
}

struct Keys<K: Eq + Hash + Clone> {
    queued: HashMap<K, VecDeque<Queued<K>>>,
    unanswered: HashMap<K, watch::Sender<usize>>,
}

impl<K: Eq + Hash + Clone> Default for Keys<K> {
    fn default() -> Self {
        Keys {
            queued: HashMap::new(),
            unanswered: HashMap::new(),
        }
    }
}

type Shared<K> = Arc<Mutex<Keys<K>>>;

/// One send whose answer has not come: dropping it answers the send.
pub struct Answered<K: Eq + Hash + Clone> {
    keys: Shared<K>,
    key: K,
}

impl<K: Eq + Hash + Clone> Drop for Answered<K> {
    fn drop(&mut self) {
        let mut keys = self.keys.lock();
        if let Some(count) = keys.unanswered.get(&self.key) {
            count.send_modify(|n| *n -= 1);
            if *count.borrow() == 0 {
                keys.unanswered.remove(&self.key);
            }
        }
    }
}

/// Runs the commands queued under one key. It holds the key from the moment `queue` returns it: dropped before it has run
/// them all, started or not, it drops the ones still queued and frees the key.
#[must_use = "dropping it drops the command"]
pub struct Runner<K: Eq + Hash + Clone> {
    keys: Shared<K>,
    key: K,
    ended: bool,
}

impl<K: Eq + Hash + Clone> Runner<K> {
    pub async fn run(mut self) {
        loop {
            let next = {
                let mut keys = self.keys.lock();
                match keys.queued.get_mut(&self.key).and_then(VecDeque::pop_front) {
                    Some(next) => next,
                    None => {
                        keys.queued.remove(&self.key);
                        self.ended = true;
                        return;
                    }
                }
            };
            match next {
                Queued::Command(command) => {
                    self.answers().await;
                    command.await;
                }
                Queued::Send(send) => {
                    let answered = self.unanswered();
                    send(answered).await;
                }
            }
        }
    }

    fn unanswered(&self) -> Answered<K> {
        self.keys
            .lock()
            .unanswered
            .entry(self.key.clone())
            .or_insert_with(|| watch::channel(0).0)
            .send_modify(|n| *n += 1);
        Answered {
            keys: self.keys.clone(),
            key: self.key.clone(),
        }
    }

    async fn answers(&self) {
        let count = self
            .keys
            .lock()
            .unanswered
            .get(&self.key)
            .map(watch::Sender::subscribe);
        if let Some(mut count) = count {
            let _ = count.wait_for(|n| *n == 0).await;
        }
    }
}

impl<K: Eq + Hash + Clone> Drop for Runner<K> {
    fn drop(&mut self) {
        if !self.ended {
            let abandoned = self.keys.lock().queued.remove(&self.key);
            drop(abandoned);
        }
    }
}

/// Commands and sends under each key, in the order they came. A send starts once those before it have, without waiting
/// for their answers; a command waits until every send before it is answered.
pub struct KeyedOrder<K: Eq + Hash + Clone>(Shared<K>);

impl<K: Eq + Hash + Clone> Default for KeyedOrder<K> {
    fn default() -> Self {
        KeyedOrder(Arc::default())
    }
}

impl<K: Eq + Hash + Clone + std::marker::Send + Sync + 'static> KeyedOrder<K> {
    /// Hands the command back when nothing runs under the key, for the caller to await in place. While a send is not
    /// answered, what it hands back holds the key and waits for the answer first.
    #[must_use = "await the command if it comes back unqueued"]
    pub fn queue_behind_running(&self, key: &K, command: Command) -> Option<Command> {
        let mut keys = self.0.lock();
        if let Some(queue) = keys.queued.get_mut(key) {
            queue.push_back(Queued::Command(command));
            return None;
        }
        if !keys.unanswered.contains_key(key) {
            return Some(command);
        }
        drop(keys);
        let runner = self.push(key, Queued::Command(command))?;
        Some(Box::pin(runner.run()))
    }
}

impl<K: Eq + Hash + Clone> KeyedOrder<K> {
    /// Hands back the key's runner when nothing runs under the key.
    #[must_use = "if a runner comes back, await runner.run() or the queued commands are dropped"]
    pub fn queue(&self, key: &K, command: Command) -> Option<Runner<K>> {
        self.push(key, Queued::Command(command))
    }

    /// Hands back the key's runner when nothing runs under the key.
    #[must_use = "if a runner comes back, await runner.run() or the queued sends are dropped"]
    pub fn send(&self, key: &K, send: Send<K>) -> Option<Runner<K>> {
        self.push(key, Queued::Send(send))
    }

    fn push(&self, key: &K, queued: Queued<K>) -> Option<Runner<K>> {
        let mut keys = self.0.lock();
        let starts = !keys.queued.contains_key(key);
        keys.queued
            .entry(key.clone())
            .or_default()
            .push_back(queued);
        starts.then(|| Runner {
            keys: self.0.clone(),
            key: key.clone(),
            ended: false,
        })
    }
}
