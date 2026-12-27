mod content;
mod cut;
mod delegation_preferences;
mod hints;
mod manifest;
mod model;
mod resources;
mod session;

use std::sync::LazyLock;

pub use content::{Files, files};
pub use cut::cut_at_rune;
pub use delegation_preferences::*;
pub use hints::*;
pub use manifest::*;
pub use model::*;
pub use resources::*;
pub use session::*;

/// Written by cmd/promptgen from Go's definitions, over the same texts that both languages embed.
const MANIFEST: &str = include_str!("../../../internal/prompts/catalog.generated.json");

/// Where the repository keeps the files that a node or a trace names as its source.
pub const SOURCE_FOLDER: &str = "internal/prompts";

static BUILTIN: LazyLock<Catalog> = LazyLock::new(|| {
    load_manifest(MANIFEST, &files()).unwrap_or_else(|err| panic!("prompts: {err}"))
});

pub fn builtin() -> &'static Catalog {
    &BUILTIN
}

pub fn render_text(recipient: &str, event: &str, values: Values) -> String {
    let rendered = builtin().render(recipient, event, values);
    rendered.unwrap_or_else(|err| panic!("prompts: {err}")).text
}
