use attn_livedoc::{Splice, diff, in_turn, word_changes};

fn applied(text: &str, splices: &[Splice]) -> String {
    let mut out = text.to_owned();
    for s in splices {
        out.replace_range(s.at..s.at + s.del, &s.ins);
    }
    out
}

#[test]
fn word_changes_in_turn_keep_the_text_between_two_changes() {
    for (a, b, want) in [
        ("", "", vec![]),
        ("a\nb\n", "a\nb\n", vec![]),
        ("a\nc\n", "a\nb\nc\n", vec![(2, 0, "b\n")]),
        ("red blue green", "red blue GREEN", vec![(9, 5, "GREEN")]),
        ("red blue green", "red green", vec![(4, 5, "")]),
        (
            "one two three four five",
            "ONE two three four FIVE",
            vec![(0, 3, "ONE"), (19, 4, "FIVE")],
        ),
        (
            "alpha b gamma",
            "ALPHA b GAMMA",
            vec![(0, 5, "ALPHA"), (8, 5, "GAMMA")],
        ),
        (
            "Title\nMiddle\nEnd\n",
            "Mine.\nTitle\nMiddle\nEnd\nTheirs.\n",
            vec![(0, 0, "Mine.\n"), (23, 0, "Theirs.\n")],
        ),
    ] {
        let got = in_turn(word_changes(a, b));
        let got: Vec<(usize, usize, &str)> =
            got.iter().map(|s| (s.at, s.del, s.ins.as_str())).collect();
        assert_eq!(got, want, "{a:?} -> {b:?}");
    }
}

#[test]
fn either_diff_turns_one_text_into_the_other() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let words = ["alpha", " ", "beta", "\n", "é", ".", "  ", "gamma\n"];
    for _ in 0..4000 {
        let mut text = |len: u64| -> String {
            (0..next(len))
                .map(|_| words[next(words.len() as u64) as usize])
                .collect()
        };
        let (a, b) = (text(24), text(24));
        assert_eq!(
            applied(&a, &in_turn(word_changes(&a, &b))),
            b,
            "{a:?} -> {b:?}"
        );
        assert_eq!(applied(&a, &diff(&a, &b)), b, "{a:?} -> {b:?}");
    }
}
