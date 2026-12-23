//! A syntax error names its file and line as a runtime error does: `tile.luau:2: ...`.

use crate::{Script, Sources};

#[test]
fn fork_a_syntax_error_names_its_file_and_line() {
    let script = Script::new(
        "broken",
        Sources::new()
            .with("tile.luau", "return {\n  render = function( end,\n}")
            .entry("tile.luau"),
    );
    let message = script.error().expect("a syntax error").message;
    assert!(message.starts_with("tile.luau:2: "), "{message}");
}
