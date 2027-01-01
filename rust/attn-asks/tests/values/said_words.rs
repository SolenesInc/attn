use attn_asks::said_words::terms;

#[test]
fn a_query_looks_for_the_words_that_carry_meaning() {
    for (query, expected) in [
        ("worktree cleanup", &["worktree", "cleanup"][..]),
        ("the cleanup of a Worktree", &["cleanup", "worktree"]),
        ("cleanup, cleanup!", &["cleanup"]),
        ("foo-bar.rs", &["foo", "bar", "rs"]),
        ("what's the user's port", &["user", "port"]),
        ("O'Brien", &["o", "brien"]),
        ("réunion 東京", &["réunion", "東京"]),
        ("\"On the phone\" cleanup", &["on the phone", "cleanup"]),
        ("an \"unfinished phrase", &["unfinished phrase"]),
        ("Why did we choose sqlite?", &["sqlite"]),
        ("what did you decide", &["decide"]),
        ("choose sqlite", &["choose", "sqlite"]),
        ("who are you", &["who", "are", "you"]),
        ("the \"the\"", &["the"]),
        ("", &[]),
        ("-- \"?!\" …", &[]),
    ] {
        assert_eq!(terms(query), expected, "{query}");
    }
}
