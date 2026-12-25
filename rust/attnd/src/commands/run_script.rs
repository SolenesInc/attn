use super::analytics::exit;
use super::errprintln;

/// The child of the daemon that runs one script.
pub fn run(_: &[String]) {
    if let Err(err) = attn_script::serve(std::io::stdin(), std::io::stdout()) {
        errprintln!("{}: {err}", attn_script::COMMAND);
        exit(1);
    }
}
