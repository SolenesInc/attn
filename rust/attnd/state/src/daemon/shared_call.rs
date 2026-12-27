//! Work that several callers ask for at once and that runs once for them all.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

use attn_rt::{BoxFuture, CancelCtx, CancelGuard, Lifetime, pausepoint};
use parking_lot::Mutex;
use tokio::sync::watch;

use crate::daemon::STOPPING;
use crate::pausepoints::SHARED_CALL_JOINED;

pub struct Call<V> {
    id: u64,
    waiters: usize,
    /// Ends the work when the call is dropped.
    _ends: CancelGuard,
    answered: watch::Receiver<Option<Result<V, String>>>,
}

pub struct Active<K, V> {
    next: u64,
    calls: HashMap<K, Call<V>>,
}

pub struct SharedCalls<K, V> {
    name: &'static str,
    life: Lifetime,
    /// Whether the work goes on when nobody waits for it any more.
    detached: bool,
    active: Arc<Mutex<Active<K, V>>>,
}

impl<K, V> SharedCalls<K, V>
where
    K: Clone + Eq + Hash + Send + 'static,
    V: Clone + Send + Sync + 'static,
{
    pub fn new(life: Lifetime, name: &'static str) -> SharedCalls<K, V> {
        let active = Active {
            next: 0,
            calls: HashMap::new(),
        };
        SharedCalls {
            name,
            life,
            detached: false,
            active: Arc::new(Mutex::new(active)),
        }
    }

    pub fn detached(life: Lifetime, name: &'static str) -> SharedCalls<K, V> {
        SharedCalls {
            detached: true,
            ..SharedCalls::new(life, name)
        }
    }

    pub async fn run(
        &self,
        ctx: &CancelCtx,
        key: K,
        work: impl FnOnce(CancelCtx) -> BoxFuture<Result<V, String>> + Send + 'static,
    ) -> Result<V, String> {
        let (id, mut answered, joined) = self.join(&key, work);
        let leaves = Leaves {
            calls: self,
            key,
            id,
        };
        if joined {
            pausepoint::at(&format!("{SHARED_CALL_JOINED}:{}", self.name)).await;
        }
        let answer = match ctx.wait(answered.wait_for(Option::is_some)).await {
            Ok(Ok(answer)) => answer.clone().expect("it waited for an answer"),
            Ok(Err(_)) => Err(STOPPING.into()),
            Err(err) => Err(err.to_string()),
        };
        drop(leaves);
        answer
    }

    fn join(
        &self,
        key: &K,
        work: impl FnOnce(CancelCtx) -> BoxFuture<Result<V, String>> + Send + 'static,
    ) -> (u64, watch::Receiver<Option<Result<V, String>>>, bool) {
        let mut active = self.active.lock();
        if let Some(call) = active.calls.get_mut(key) {
            call.waiters += 1;
            return (call.id, call.answered.clone(), true);
        }
        active.next += 1;
        let id = active.next;
        let (ctx, ends) = CancelCtx::background().with_cancel();
        let (answer, answered) = watch::channel(None);
        let call = Call {
            id,
            waiters: 1,
            _ends: ends,
            answered: answered.clone(),
        };
        active.calls.insert(key.clone(), call);
        let (calls, over) = (self.active.clone(), key.clone());
        let started = self.life.go(self.name, async move {
            let said = work(ctx).await;
            let mut active = calls.lock();
            answer.send_replace(Some(said));
            forget(&mut active, &over, id);
        });
        if !started {
            forget(&mut active, key, id);
        }
        (id, answered, false)
    }
}

fn forget<K: Eq + Hash, V>(active: &mut Active<K, V>, key: &K, id: u64) {
    if active.calls.get(key).is_some_and(|call| call.id == id) {
        active.calls.remove(key);
    }
}

pub struct Leaves<'a, K: Eq + Hash, V> {
    calls: &'a SharedCalls<K, V>,
    key: K,
    id: u64,
}

impl<K: Eq + Hash, V> Drop for Leaves<'_, K, V> {
    fn drop(&mut self) {
        let mut active = self.calls.active.lock();
        let Some(call) = active
            .calls
            .get_mut(&self.key)
            .filter(|call| call.id == self.id)
        else {
            return;
        };
        call.waiters -= 1;
        if call.waiters == 0 && !self.calls.detached {
            active.calls.remove(&self.key);
        }
    }
}
