//! What the shared state asks of the features. The program connects each interface to the feature that implements it.

pub mod socket;

use std::sync::OnceLock;

pub struct Interfaces {
    pub socket: socket::SocketInterfaceTable,
}

static CONNECTED: OnceLock<Interfaces> = OnceLock::new();

/// The program calls it once, before anything else.
pub fn connect(interfaces: Interfaces) {
    let first = CONNECTED.set(interfaces).is_ok();
    assert!(first, "the interfaces are connected twice");
}

pub(crate) fn connected() -> &'static Interfaces {
    CONNECTED
        .get()
        .expect("the program connects the interfaces first")
}
