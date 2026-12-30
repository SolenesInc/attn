use attn_documents::notebook::instance_root;
use attn_foundation::config;
use attn_rt::files::here;

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn the_default_notebook_lies_inside_a_temporary_data_folder_and_beside_an_instances_own() {
    let temporary = tempfile::tempdir().unwrap();
    let temporary = temporary.path().to_str().unwrap();
    let home = config::user_home_dir().unwrap();
    let production = config::data_dir_for_instance("");
    let named = config::data_dir_for_instance("own-folder");
    let inside = format!("{temporary}/notebook");
    for (instance, data_dir, want) in [
        ("", temporary, inside.clone()),
        ("own-folder", temporary, inside),
        ("", &production, format!("{home}/attn-notebook")),
        (
            "",
            &format!("{production}/"),
            format!("{home}/attn-notebook"),
        ),
        (
            "own-folder",
            &named,
            format!("{home}/attn-notebook-own-folder"),
        ),
    ] {
        for (name, value) in [
            ("ATTN_HARNESS_DATA_DIR", ""),
            ("ATTN_INSTANCE", instance),
            ("ATTN_DATA_DIR", data_dir),
        ] {
            unsafe { std::env::set_var(name, value) };
        }
        assert_eq!(
            here(|fs| instance_root(fs)),
            Ok(want),
            "{instance:?} on {data_dir}"
        );
    }
}
