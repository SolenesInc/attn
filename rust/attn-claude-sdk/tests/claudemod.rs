#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::path::Path;

use attn_claude_sdk::claudemod;

fn tree(root: &Path, under: &Path, into: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(under).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            tree(root, &path, into);
        } else {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            into.insert(name, std::fs::read(&path).unwrap());
        }
    }
}

fn read(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    tree(root, root, &mut files);
    files
}

#[test]
fn install_writes_every_file_of_the_mod_go_embeds() {
    let installed = tempfile::tempdir().unwrap();
    let dir = installed.path().to_str().unwrap();
    attn_rt::files::here(|fs| claudemod::install(fs, dir)).unwrap();
    let embedded = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../internal/claudemod/mod");
    assert_eq!(read(installed.path()), read(&embedded));
}
