use attn_rt::gojson;
use attn_rt::golang::quote;
use serde_json::{Map, Value as Json};

pub const ID_PREFIX: &str = "sf-";

gojson::from_json! {
    pub struct SurfaceTile {
        pub surface: String,
        pub title: String,
        pub host: String,
    }
}

pub fn parse_surface_tile_params(raw: &str) -> Result<SurfaceTile, String> {
    let tile: SurfaceTile = gojson::parse_in_any_case(raw.as_bytes())
        .map_err(|_| format!("surface tile_params {raw} are not {{\"surface\", \"title\"?}}"))?;
    if !is_surface_id(&tile.surface) {
        let named = quote(&tile.surface);
        return Err(format!(
            "surface tile_params name {named}, expected an id such as sf-7k3f9m"
        ));
    }
    Ok(tile)
}

pub fn is_surface_id(id: &str) -> bool {
    let rest = id.strip_prefix(ID_PREFIX).unwrap_or_default();
    let mut letters = rest.bytes();
    !rest.is_empty() && letters.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// What the person or an agent did in a surface.
pub struct SurfaceAction {
    pub profile: String,
    pub surface: String,
    pub node: String,
    pub action: String,
    pub run_id: String,
    pub args: Map<String, Json>,
    /// The agent whose press led to it, such as Agent Fix the build, or none when the person did it.
    pub agent: Option<String>,
}
