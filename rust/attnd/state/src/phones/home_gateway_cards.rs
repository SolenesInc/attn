use std::collections::{BTreeMap, BTreeSet};

use attn_links::homegateway::*;
use parking_lot::Mutex;
use serde_json::Value;

use crate::phones::home_gateway_watches::PhoneWatches;

pub type CardResult = HomeGatewayModuleResult;

#[derive(Default)]
pub struct Watched {
    pub subjects: BTreeMap<String, Vec<Value>>,
    /// The keys of each module's split data that the phone reads, as the data's name and the key.
    pub wants: BTreeMap<String, BTreeSet<Vec<String>>>,
    /// Modules that the phone watches anew, and so holds nothing of.
    pub fresh: BTreeSet<String>,
}

#[derive(Default)]
pub struct PhoneCards {
    pub changes: PhoneWatches,
    pub watched: Mutex<Watched>,
}
