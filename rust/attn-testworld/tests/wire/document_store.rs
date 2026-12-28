use attn_testworld::{Ran, World};

const HELP: &str = "usage: attn doc <command>";

#[test]
fn a_doc_command_with_an_argument_it_does_not_know_changes_nothing() {
    let w = World::with_fake_terminals();
    done(&w, "define acme/app tasks status:string");
    done(&w, "put acme/app tasks t1 {\"status\":\"open\"}");
    let kept = stored(&w);
    assert!(kept.1.contains("t1"), "{kept:?}");

    for change in [
        "delete acme/app tasks t1",
        "undefine acme/app tasks",
        "put acme/app tasks t1 {}",
        "define acme/app tasks",
    ] {
        for asked in ["--help", "-h"] {
            let help = doc(&w, &format!("{change} {asked}"));
            assert_eq!(stored(&w), kept, "after doc {change} {asked}");
            assert!(help.accepted, "doc {change} {asked}: {help:?}");
            assert!(
                help.stdout.starts_with(HELP),
                "doc {change} {asked}: {help:?}"
            );
        }
        for unknown in ["--dry-run", "surplus"] {
            let refused = doc(&w, &format!("{change} {unknown}"));
            assert_eq!(stored(&w), kept, "after doc {change} {unknown}");
            assert!(!refused.accepted, "doc {change} {unknown}: {refused:?}");
            assert!(
                refused.stderr.contains(unknown),
                "doc {change} {unknown}: {refused:?}"
            );
        }
    }

    done(&w, "delete acme/app tasks t1 --expect 1");
    done(&w, "undefine acme/app tasks");
}

fn doc(w: &World, words: &str) -> Ran {
    let words = words.split(' ');
    w.attn(&["doc"].into_iter().chain(words).collect::<Vec<_>>(), "")
}

fn done(w: &World, words: &str) -> String {
    let ran = doc(w, words);
    assert!(ran.accepted, "doc {words}: {ran:?}");
    ran.stdout
}

fn stored(w: &World) -> (Option<String>, String) {
    let declared = done(w, "collections");
    let declared = declared.lines().find(|line| line.starts_with("acme/app"));
    let documents = doc(w, "query acme/app tasks --json").stdout;
    (declared.map(str::to_owned), documents)
}
