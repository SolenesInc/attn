use std::collections::HashMap;

use attn_documents::fsdoc;
use parking_lot::Mutex;

/// One store for each folder, so that two writes below it take turns.
#[derive(Default)]
pub struct FsStores(pub Mutex<HashMap<String, fsdoc::Store>>);
