use std::io::Read;
use std::process::ExitCode;

#[expect(
    clippy::print_stdout,
    reason = "CLI example writes skipped Mermaid statements to stdout"
)]
fn main() -> ExitCode {
    let mut source = String::new();
    if let Err(error) = std::io::stdin().read_to_string(&mut source) {
        eprintln!("reading the source on stdin: {error}");
        return ExitCode::from(3);
    }
    if !rune_kit::mermaid::supported(&source) {
        return ExitCode::from(2);
    }
    let skipped = rune_kit::mermaid::skipped(&source);
    for statement in &skipped {
        println!("{statement}");
    }
    ExitCode::from(u8::from(!skipped.is_empty()))
}
