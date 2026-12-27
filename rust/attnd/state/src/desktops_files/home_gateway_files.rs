use std::collections::HashMap;
use std::sync::Arc;

use attn_documents::files::File;
use parking_lot::Mutex;

/// The files that a phone holds open, each in the version that it was opened in.
#[derive(Default)]
pub struct PhoneFiles(pub Mutex<Held>);

#[derive(Default)]
pub struct Held {
    pub opened: u64,
    pub open: HashMap<String, Arc<dyn File>>,
}
