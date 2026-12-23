use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::OwnedMutexGuard;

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

type Queues<K> = Arc<Mutex<HashMap<K, VecDeque<Command>>>>;

/// Runs the commands queued under one key. It holds the key from the moment `queue` returns it: dropped before it has run
/// them all, started or not, it drops the ones still queued and frees the key.
#[must_use = "dropping it drops the command"]
pub struct Runner<K: Eq + Hash + Clone> {
    queues: Queues<K>,
    key: K,
    ended: bool,
}

impl<K: Eq + Hash + Clone> Runner<K> {
    pub async fn run(mut self) {
        loop {
            let next = {
                let mut queues = self.queues.lock();
                match queues.get_mut(&self.key).and_then(VecDeque::pop_front) {
                    Some(next) => next,
                    None => {
                        queues.remove(&self.key);
                        self.ended = true;
                        return;
                    }
                }
            };
            next.await;
        }
    }
}

impl<K: Eq + Hash + Clone> Drop for Runner<K> {
    fn drop(&mut self) {
        if !self.ended {
            let abandoned = self.queues.lock().remove(&self.key);
            drop(abandoned);
        }
    }
}

pub struct KeyedOrder<K: Eq + Hash + Clone>(Queues<K>);

impl<K: Eq + Hash + Clone> Default for KeyedOrder<K> {
    fn default() -> Self {
        KeyedOrder(Arc::default())
    }
}

impl<K: Eq + Hash + Clone> KeyedOrder<K> {
    /// Hands the command back when nothing runs under the key, for the caller to await in place.
    pub fn queue_behind_running(&self, key: &K, command: Command) -> Option<Command> {
        match self.0.lock().get_mut(key) {
            Some(queue) => {
                queue.push_back(command);
                None
            }
            None => Some(command),
        }
    }

    /// Hands back the key's runner when nothing runs under the key.
    pub fn queue(&self, key: &K, command: Command) -> Option<Runner<K>> {
        let mut queues = self.0.lock();
        let starts = !queues.contains_key(key);
        queues.entry(key.clone()).or_default().push_back(command);
        starts.then(|| Runner {
            queues: self.0.clone(),
            key: key.clone(),
            ended: false,
        })
    }
}
