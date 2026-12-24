use attn_rt::files::Fs;

/// Gives a daemon that the Mac's app started the PATH that a terminal has. Call it at start, before any other thread
/// runs: it sets the environment, and it waits for path_helper.
#[cfg(target_os = "macos")]
pub fn ensure_gui_path(fs: &Fs) {
    let mut path = crate::config::env("PATH");
    if let Some(helper) = run_path_helper() {
        path = merge_paths(&path, &helper);
    }
    let home = crate::config::user_home_dir();
    let own = home.map(|home| attn_rt::golang::filepath::join(&[&home, ".local", "bin"]));
    let common = [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/bin",
        "/usr/local/sbin",
    ];
    for folder in common.into_iter().chain(own.as_deref()) {
        if fs.metadata(folder).is_ok() {
            path = merge_paths(&path, folder);
        }
    }
    unsafe { std::env::set_var("PATH", path) };
}

#[cfg(not(target_os = "macos"))]
pub fn ensure_gui_path(_: &Fs) {}

#[cfg(target_os = "macos")]
fn run_path_helper() -> Option<String> {
    let mut helper = attn_rt::process::std_command("/usr/libexec/path_helper");
    helper.arg("-s").stdout(std::process::Stdio::piped());
    let output = helper.spawn().ok()?.wait_with_output().ok()?;
    let said = String::from_utf8_lossy(&output.stdout);
    output.status.success().then(|| path_of(&said).to_string())
}

#[cfg(any(target_os = "macos", test))]
fn path_of(output: &str) -> &str {
    let value = output
        .split_once("PATH=\"")
        .and_then(|(_, rest)| rest.split_once('"'));
    value.map_or("", |(path, _)| path)
}

#[cfg(any(target_os = "macos", test))]
fn merge_paths(primary: &str, secondary: &str) -> String {
    let mut merged: Vec<&str> = Vec::new();
    for part in primary.split(':').chain(secondary.split(':')) {
        if !part.is_empty() && !merged.contains(&part) {
            merged.push(part);
        }
    }
    merged.join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_path_helper_adds_comes_after_what_was_there() {
        let helper = path_of("PATH=\"/usr/local/bin:/usr/bin:/bin\"; export PATH;\n");
        assert_eq!(helper, "/usr/local/bin:/usr/bin:/bin");
        assert_eq!(
            merge_paths("/own:/bin::", helper),
            "/own:/bin:/usr/local/bin:/usr/bin"
        );
        assert_eq!(path_of("PATH=\"cut"), "");
    }
}
