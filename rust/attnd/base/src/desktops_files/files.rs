use attn_rt::golang::filepath;

/// The path from the folder to what is below it.
pub fn path_under(folder: &str, path: &str) -> Option<String> {
    let rel = filepath::rel(folder, path).ok()?;
    (rel != "." && filepath::is_local(&rel)).then_some(rel)
}
