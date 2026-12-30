use std::path::Path;
use std::process::ExitCode;

#[expect(
    clippy::print_stdout,
    reason = "CLI checker writes JSON problems to stdout"
)]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: attn-module-check <folder> <module> [<screen.luau>...]");
        return ExitCode::from(2);
    }
    let folder = &args[0];
    let module = &args[1];
    let screens = &args[2..];
    let problems = attn_tile::module::check(Path::new(folder), module, screens);
    for problem in &problems {
        println!("{}", problem.json());
    }
    match problems.is_empty() {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}
