use attn_term::{Grid, Vt};

fn screen(vt: &mut Vt) -> Grid {
    let mut grid = Grid::default();
    vt.sync(&mut grid);
    grid
}

#[test]
fn only_rows_that_changed_are_read_again() {
    let mut vt = Vt::new(10, 3);
    vt.write(b"one\r\ntwo");
    let mut grid = screen(&mut vt);
    let stamps = grid.stamps().to_vec();
    assert!(!vt.sync(&mut grid), "nothing changed since the last read");
    vt.write(b"\r\nthree");
    assert!(vt.sync(&mut grid));
    assert_eq!(grid.row_text(2), "three");
    assert_eq!(grid.stamps()[0], stamps[0], "the first row did not change");
    assert_ne!(grid.stamps()[2], stamps[2]);
}

#[test]
fn a_resize_keeps_the_rows_the_daemon_wrote() {
    let mut vt = Vt::new(10, 3);
    vt.write(b"abcdefghijkl");
    vt.resize(6, 3, (8, 16));
    let grid = screen(&mut vt);
    assert_eq!(grid.row_text(0), "abcdef");
    assert_eq!(grid.row_text(1), "kl");
    assert!(vt.dec_mode(7), "wraparound is back on after the resize");
}

#[test]
fn every_clipboard_write_is_found_wherever_the_output_splits_among_other_escapes_and_multibyte_text()
 {
    let output = "é\x1b[31m\x1b]52;c;YQ==\x07\x1b]0;title\x07ü\x1b]52;c;Yg==\x1b\\\x1b[0m\x1b]52;c;?\x07\x1b"
        .as_bytes();
    for split in 0..=output.len() {
        let mut vt = Vt::new(20, 4);
        vt.write(&output[..split]);
        let mut got = vt.take_clipboard_writes();
        vt.write(&output[split..]);
        got.extend(vt.take_clipboard_writes());
        assert_eq!(got, ["a", "b"], "split at {split}");
    }
}

#[test]
fn clipboard_writes_are_read_whole_from_split_chunks_with_either_terminator() {
    let cases: &[(&[&[u8]], &[&str])] = &[
        (&[b"\x1b]52;c;aGVsbG8=\x07"], &["hello"]),
        (&[b"x\x1b]52;p;d29ybGQ=\x1b\\y"], &["world"]),
        (&[b"\x1b]5", b"2;c;aGk=", b"\x07"], &["hi"]),
        (&[b"\x1b]52;c;?\x07"], &[]),
        (&[b"\x1b]52;c;!!notbase64\x07"], &[]),
        (&[b"\x1b]52;c;\x07"], &[""]),
        (&[b"\x1b]52;c;aGk\x07"], &["hi"]),
        (&[b"\x1b]52;c;?\x1b\\\x1b]52;c;d29ybGQ=\x1b\\"], &["world"]),
    ];
    for (chunks, want) in cases {
        let mut vt = Vt::new(20, 4);
        let got: Vec<String> = chunks
            .iter()
            .flat_map(|c| {
                vt.write(c);
                vt.take_clipboard_writes()
            })
            .collect();
        assert_eq!(got, *want, "{chunks:?}");
    }
}

#[test]
fn wide_character_wrap_spacers_are_omitted_while_typed_spaces_and_cell_indices_stay() {
    type Case<'a> = (&'a str, &'a str, &'a str, [&'a str; 8], [&'a str; 8]);
    let cases: &[Case] = &[
        (
            "abcdefg界hi",
            "abcdefg",
            "界hi    ",
            ["a", "b", "c", "d", "e", "f", "g", ""],
            ["界", "", "h", "i", " ", " ", " ", " "],
        ),
        (
            "abcdefg hi",
            "abcdefg ",
            "hi      ",
            ["a", "b", "c", "d", "e", "f", "g", " "],
            ["h", "i", " ", " ", " ", " ", " ", " "],
        ),
        (
            "abcdef 界hi",
            "abcdef ",
            "界hi    ",
            ["a", "b", "c", "d", "e", "f", " ", ""],
            ["界", "", "h", "i", " ", " ", " ", " "],
        ),
        (
            "abcdefghij",
            "abcdefgh",
            "ij      ",
            ["a", "b", "c", "d", "e", "f", "g", "h"],
            ["i", "j", " ", " ", " ", " ", " ", " "],
        ),
    ];
    for (input, row0, row1, cells0, cells1) in cases {
        let mut vt = Vt::new(8, 3);
        vt.write(input.as_bytes());
        assert!(vt.row_continues(1), "{input:?} wraps onto row 1");
        let text0 = vt.row_text(0, 0..8);
        let text1 = vt.row_text(1, 0..8);
        assert_eq!(text0, *row0, "row_text(0) for {input:?}");
        assert_eq!(text1, *row1, "row_text(1) for {input:?}");
        let joined = attn_term::selection::join_wrapped_lines([
            (text0, vt.row_continues(0)),
            (text1, vt.row_continues(1)),
        ]);
        assert_eq!(
            joined.iter().map(|l| l.trim_end()).collect::<Vec<_>>(),
            [*input],
            "joined row_text for {input:?}"
        );

        assert_eq!(
            vt.link_row(0).cells,
            *cells0,
            "link_row(0) cells for {input:?}"
        );
        assert_eq!(
            vt.link_row(1).cells,
            *cells1,
            "link_row(1) cells for {input:?}"
        );

        let looks0: String = vt.row_looks(0, 0..8).into_iter().map(|(t, _)| t).collect();
        let looks1: String = vt.row_looks(1, 0..8).into_iter().map(|(t, _)| t).collect();
        assert_eq!(looks0, *row0, "row_looks(0) for {input:?}");
        assert_eq!(looks1, *row1, "row_looks(1) for {input:?}");
    }
}
