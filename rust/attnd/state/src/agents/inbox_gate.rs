//! The turns of the deliveries to one mailbox, or to one session.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use attn_rt::clock::LetGo;
use attn_rt::{CancelCtx, clock, pausepoint};
use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::pausepoints;

/// Hands a state to one delivery at a time, in the order that they came. A delivery that waits lets go of the step clock,
/// and the one before it holds the clock again on its behalf, so that a settled clock never hides a delivery that is due.
pub struct Gate<S>(pub Mutex<Turns<S>>);

pub struct Turns<S> {
    /// None while a delivery has it.
    state: Option<S>,
    waiting: VecDeque<Waiting<S>>,
}

pub struct Waiting<S> {
    let_go: LetGo,
    give: oneshot::Sender<Turn<S>>,
}

/// Has the state until it is dropped.
pub struct Turn<S> {
    gate: Arc<Gate<S>>,
    state: Option<S>,
}

const TAKEN: &str = "a turn has its state until it is dropped";

impl<S> Gate<S> {
    pub async fn lock(self: &Arc<Self>, ctx: &CancelCtx) -> Turn<S> {
        let given = {
            let mut turns = self.0.lock();
            if let Some(state) = turns.state.take() {
                return Turn {
                    gate: self.clone(),
                    state: Some(state),
                };
            }
            let (give, given) = oneshot::channel();
            let let_go = clock::let_go(ctx);
            turns.waiting.push_back(Waiting { let_go, give });
            given
        };
        pausepoint::at(pausepoints::INBOX_DELIVERY_AWAITED).await;
        given.await.expect(TAKEN)
    }
}

impl<S> Turn<S> {
    pub fn gate(&self) -> &Arc<Gate<S>> {
        &self.gate
    }
}

impl<S> Deref for Turn<S> {
    type Target = S;

    fn deref(&self) -> &S {
        self.state.as_ref().expect(TAKEN)
    }
}

impl<S> DerefMut for Turn<S> {
    fn deref_mut(&mut self) -> &mut S {
        self.state.as_mut().expect(TAKEN)
    }
}

impl<S> Drop for Turn<S> {
    fn drop(&mut self) {
        while let Some(state) = self.state.take() {
            let next = {
                let mut turns = self.gate.0.lock();
                let Some(next) = turns.waiting.pop_front() else {
                    turns.state = Some(state);
                    return;
                };
                next
            };
            drop(next.let_go);
            let turn = Turn {
                gate: self.gate.clone(),
                state: Some(state),
            };
            if let Err(mut left) = next.give.send(turn) {
                self.state = left.state.take();
            }
        }
    }
}

/// The gates by what they belong to, each for as long as its state says something.
pub struct Gates<K, S>(pub Mutex<HashMap<K, Arc<Gate<S>>>>);

impl<K, S> Default for Gates<K, S> {
    fn default() -> Gates<K, S> {
        Gates(Mutex::default())
    }
}

impl<K: Eq + Hash + Clone, S: Default> Gates<K, S> {
    pub async fn lock(&self, ctx: &CancelCtx, key: &K) -> Turn<S> {
        loop {
            let gate = self.of(key);
            let turn = gate.lock(ctx).await;
            if self.has(key, &turn) {
                return turn;
            }
        }
    }

    pub fn of(&self, key: &K) -> Arc<Gate<S>> {
        let fresh = || {
            Arc::new(Gate(Mutex::new(Turns {
                state: Some(S::default()),
                waiting: VecDeque::new(),
            })))
        };
        let mut gates = self.0.lock();
        gates.entry(key.clone()).or_insert_with(fresh).clone()
    }

    fn has(&self, key: &K, turn: &Turn<S>) -> bool {
        let gates = self.0.lock();
        gates
            .get(key)
            .is_some_and(|gate| Arc::ptr_eq(gate, &turn.gate))
    }

    /// Drops a state that says nothing anymore. Those who wait for it look for a fresh one.
    pub fn forget(&self, key: &K, turn: &Turn<S>) {
        if self.has(key, turn) {
            self.0.lock().remove(key);
        }
    }

    pub fn all(&self) -> Vec<Arc<Gate<S>>> {
        self.0.lock().values().cloned().collect()
    }
}
