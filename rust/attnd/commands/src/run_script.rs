use crate::analytics::exit;
use attnd_base::errprintln;

/// The child of the daemon that runs one script.
pub fn run(_: &[String]) {
    #[expect(
        clippy::disallowed_methods,
        reason = "the script answers the daemon on its stdout"
    )]
    let answers = std::io::stdout();
    if let Err(err) = attn_script::serve(std::io::stdin(), answers) {
        errprintln!("{}: {err}", attn_script::COMMAND);
        exit(1);
    }
}
