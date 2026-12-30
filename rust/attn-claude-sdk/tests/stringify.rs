//! A CLI may nest a value deeper than a thread's stack holds. The port writes it, and refuses one past 10000 levels.

use attn_claude_sdk::claudesdk::json_stringify;

fn nested(levels: usize) -> String {
    format!(
        "{}1{}",
        "{\"a\":[".repeat(levels / 2),
        "]}".repeat(levels / 2)
    )
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn a_deeply_nested_value_is_written_on_a_small_stack() {
    let written = std::thread::Builder::new()
        .stack_size(128 << 10)
        .spawn(|| {
            (
                json_stringify(&format!(" {}", nested(10_000))),
                json_stringify(&format!("[ {} ]", nested(10_000))),
            )
        })
        .expect("a thread")
        .join()
        .expect("no overflow");

    assert_eq!(written.0, nested(10_000));
    assert_eq!(written.1, format!("[ {} ]", nested(10_000)));
}
