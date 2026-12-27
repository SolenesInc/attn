use std::collections::HashMap;
use std::time::SystemTime;

use parking_lot::Mutex;

/// By seed, the version that the edits made in the open document go into, and when the last one was.
#[derive(Default)]
pub struct InlineEdits(pub Mutex<HashMap<String, (i64, SystemTime)>>);
