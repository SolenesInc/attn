use attn_rt::golang::{filepath, quote};

pub fn seed_file_name(name: &str) -> std::result::Result<&str, String> {
    if name.is_empty() {
        return Err("a seed file name is required".into());
    }
    if name.starts_with('.') || name.contains(['/', '\\']) || filepath::base(name) != name {
        return Err(format!(
            "{} is not the name of a visible file directly in the seed's folder",
            quote(name)
        ));
    }
    Ok(name)
}
