use attn_rt::gojson;

use super::tile_kinds::NotebookTile;

pub fn notebook_file_of(params: &str) -> NotebookTile {
    let shown: Option<Option<NotebookTile>> = gojson::read(params.as_bytes());
    match shown {
        Some(shown) => shown.unwrap_or_default(),
        None => NotebookTile {
            path: params.into(),
            ..NotebookTile::default()
        },
    }
}
