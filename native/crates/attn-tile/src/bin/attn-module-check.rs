use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((folder, screens)) = args.split_first() else {
        eprintln!("usage: attn-module-check <folder> [<screen.luau>...]");
        return ExitCode::from(2);
    };
    let problems = attn_tile::module::check(Path::new(folder), screens);
    for problem in &problems {
        println!("{problem}");
    }
    match problems.is_empty() {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}
