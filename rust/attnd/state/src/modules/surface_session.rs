use std::collections::BTreeMap;
use std::sync::Arc;

use attn_modules::surface::Surface;
use parking_lot::Mutex;
use serde_json::{Map, Value as Json};

use crate::modules::surface_stream::SurfaceStream;

/// The open surfaces by id. An id is never given again.
#[derive(Default)]
pub struct SessionSurfaces(pub Mutex<BTreeMap<String, SessionSurface>>);

#[derive(Default)]
pub struct SessionSurface {
    /// What the script calls it.
    pub name: String,
    pub profile: String,
    pub session: String,
    pub title: String,
    pub host: String,
    pub desktop: String,
    pub tile: String,
    pub tree: Surface,
    pub answers: Option<Map<String, Json>>,
    pub stream: Option<Arc<SurfaceStream>>,
}
