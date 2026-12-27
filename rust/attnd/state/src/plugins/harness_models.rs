use std::collections::HashMap;
use std::sync::Arc;

use attn_protocol::{HarnessModel, TierDefaults};
use parking_lot::Mutex;
use tokio::sync::watch;

#[derive(Clone, Debug, Default)]
pub struct ModelCatalog {
    pub models: Vec<HarnessModel>,
    pub detail: String,
    pub tier_defaults: TierDefaults,
}

/// Whose models of what. The profile is empty for those of the machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ModelScope {
    pub profile: String,
    pub harness: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CatalogKey {
    pub scope: ModelScope,
    pub executable: String,
}

/// What a harness answered, a refusal too, and the program that answered.
pub struct Discovery {
    pub catalog: Result<ModelCatalog, String>,
    pub binary: String,
}

pub type Answered = watch::Receiver<Option<Arc<Discovery>>>;

/// The models each harness listed, and the questions that wait for an answer. Whoever asks while a question waits gets
/// its answer, unless the question was forgotten.
#[derive(Default)]
pub struct ModelCatalogs(pub Mutex<Known>);

#[derive(Default)]
pub struct Known {
    pub stored: HashMap<CatalogKey, Arc<Discovery>>,
    pub asked: HashMap<CatalogKey, Answered>,
}
