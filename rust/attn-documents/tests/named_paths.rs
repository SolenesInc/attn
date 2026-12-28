use attn_documents::named_paths::{is_hidden, named_paths};

fn named(text: &str) -> Vec<String> {
    named_paths(text, "/work/app", "/home/me", 100)
}

#[test]
fn a_text_names_files_by_full_relative_and_home_paths() {
    let text =
        "I wrote `docs/plan.md`, src/main.rs:42:7 and ~/notes/a.txt also\nRead(/tmp/out.log)";
    assert_eq!(
        named(text),
        [
            "/tmp/out.log",
            "/home/me/notes/a.txt",
            "/work/app/src/main.rs",
            "/work/app/docs/plan.md"
        ]
    );
}

#[test]
fn words_and_addresses_are_no_files() {
    assert!(named("See https://example.com/a.md or ask someone. Done!").is_empty());
}

#[test]
fn a_path_that_a_box_breaks_over_rows_is_named_whole() {
    let text = "│ Wrote /work/app/docs/a-long-  │\n│   name-of-a-plan.md and more  │";
    let named = named(text);
    assert!(
        named.contains(&"/work/app/docs/a-long-name-of-a-plan.md".to_owned()),
        "{named:?}"
    );
}

#[test]
fn a_hidden_step_counts_only_below_the_folder_of_the_session() {
    let folders = ["/home/me/.trees/app".to_owned()];
    assert!(!is_hidden("/home/me/.trees/app/src/a.rs", &folders));
    assert!(is_hidden("/home/me/.trees/app/.env", &folders));
    assert!(is_hidden("/home/me/.ssh/id.pub", &folders));
    assert!(is_hidden("/home/me/.trees/apple/a.rs", &folders));
}
