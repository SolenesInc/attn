use std::collections::HashMap;
use std::sync::Arc;

use attn_documents::notebook::Store;
use parking_lot::Mutex;

#[derive(Default)]
pub struct Notebooks {
    pub stores: Mutex<HashMap<String, Arc<Store>>>,
}
