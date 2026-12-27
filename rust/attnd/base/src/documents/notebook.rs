use attn_foundation::config;
use attn_rt::golang::{filepath, quote};

pub fn expand_notebook_root(configured: &str) -> Result<String, String> {
    if configured.contains('\n') {
        return Err(format!(
            "{} has a line break, which a Notebook folder path cannot hold",
            quote(configured)
        ));
    }
    if let Some(rest) = configured.strip_prefix("~/") {
        let home = config::user_home_dir()
            .ok_or("resolve home directory: $HOME is not defined".to_owned())?;
        return Ok(filepath::join(&[&home, rest]));
    }
    Ok(filepath::clean(configured))
}
