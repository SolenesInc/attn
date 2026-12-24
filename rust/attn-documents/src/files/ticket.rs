use std::collections::HashMap;
use std::sync::Arc;

use attn_rt::{CancelCtx, random};
use parking_lot::Mutex;

use super::{Address, File};

#[derive(Clone, Default)]
pub struct Tickets(Arc<Mutex<HashMap<String, Issued>>>);

#[derive(Clone)]
pub struct Issued {
    pub file: Arc<dyn File>,
    /// Ends with the scope that the ticket was issued in.
    pub scope: CancelCtx,
}

/// Holds the tickets that a client's connection was given. They end when it is dropped or its context ends.
pub struct Scope {
    tickets: Tickets,
    ctx: CancelCtx,
    held: Mutex<HashMap<Address, String>>,
}

impl Tickets {
    pub fn scope(&self, ctx: CancelCtx) -> Scope {
        Scope {
            tickets: self.clone(),
            ctx,
            held: Mutex::default(),
        }
    }

    pub fn get(&self, ticket: &str) -> Option<Issued> {
        let issued = self.0.lock().get(ticket).cloned();
        issued.filter(|issued| issued.scope.err().is_none())
    }
}

impl Scope {
    pub fn issue(&self, at: Address, file: Arc<dyn File>) -> String {
        let mut held = self.held.lock();
        let mut issued = self.tickets.0.lock();
        if let Some(earlier) = held.get(&at) {
            if let Some(same) = issued.get(earlier)
                && same.file.info() == file.info()
            {
                return earlier.clone();
            }
            issued.remove(earlier);
        }
        let ticket = new_ticket();
        held.insert(at, ticket.clone());
        let scope = self.ctx.clone();
        issued.insert(ticket.clone(), Issued { file, scope });
        ticket
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        let mut issued = self.tickets.0.lock();
        for ticket in self.held.get_mut().values() {
            issued.remove(ticket);
        }
    }
}

/// Go's rand.Text: 26 letters and digits of base 32 hold 130 random bits.
fn new_ticket() -> String {
    const LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let random = random::bytes(26);
    let letters = random.iter().map(|byte| LETTERS[usize::from(byte % 32)]);
    letters.map(char::from).collect()
}
