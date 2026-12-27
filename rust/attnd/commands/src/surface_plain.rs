use std::io::{ErrorKind, Read};

use attn_modules::surface::{Surface, apply_frames, parse_input, plain};
use attn_rt::golang::text::os_error;

use crate::analytics::exit;
use crate::stdin_error;
use attnd_base::commands::disk;
use attnd_base::commands::output::write_stdout;
use attnd_base::errprintln;

/// Prints what a file of surface frames, or stdin, looks like as text.
pub fn run(args: &[String]) {
    let path = args.first().map_or("", String::as_str);
    let data = if path.is_empty() || path == "-" {
        let mut data = Vec::new();
        let read = std::io::stdin().read_to_end(&mut data);
        read.map(|_| data).map_err(|err| stdin_error(&err))
    } else {
        disk(|fs| fs.read(path)).map_err(|err| {
            let op = match err.kind() {
                ErrorKind::IsADirectory => "read",
                _ => "open",
            };
            format!("{op} {path}: {}", os_error(&err))
        })
    };
    let frames = data.and_then(|data| parse_input(&data));
    let (frames, _) = frames.unwrap_or_else(|err| {
        errprintln!("{err}");
        exit(1);
    });
    let mut tree = Surface::load(None);
    for refused in apply_frames(&mut tree, &frames) {
        errprintln!("refused: {}", refused.reason);
    }
    write_stdout(plain(&tree).as_bytes());
}
