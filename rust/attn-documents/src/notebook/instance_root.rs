use attn_foundation::config;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;

pub fn instance_root(fs: &Fs) -> Result<String, String> {
    let named = config::harness_notebook_root();
    if !named.is_empty() {
        return Ok(named);
    }
    let is_foreign = config::data_dir_is_foreign(fs)
        .map_err(|err| format!("compare the data folder with the instance's own: {err}"))?;
    if is_foreign {
        return Ok(filepath::join(&[&config::data_dir(), "notebook"]));
    }
    let home = config::user_home_dir().ok_or("resolve home directory: $HOME is not defined")?;
    Ok(super::default_root(&home, &config::instance()))
}
