use std::collections::HashMap;

use attn_rt::KeyedLocks;
use parking_lot::Mutex;

#[derive(Debug, Clone, Copy)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
    pub xpixel: i64,
    pub ypixel: i64,
}

/// An app's window or a phone.
pub type ClientId = u64;

#[derive(Default)]
pub struct SizeClaims {
    pub owner: Option<ClientId>,
    pub requests: Vec<(ClientId, PtySize)>,
    pub claimed_before_asked: Option<ClientId>,
}

#[derive(Default)]
pub struct TerminalSizes {
    pub by_terminal: Mutex<HashMap<String, SizeClaims>>,
    pub applying: KeyedLocks<String>,
}
