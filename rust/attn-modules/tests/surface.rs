#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use attn_markdown::json::{Value, json};
use attn_modules::surface::{self, In, MAX_DEPTH, ROOT, Surface};

fn stored(nodes: &[[&str; 3]]) -> Value {
    let entries = nodes.iter().map(|[id, parent, at]| {
        (
            id.to_string(),
            json!({"k": "col", "parent": parent, "at": at}),
        )
    });
    Value::Object(entries.collect())
}

fn written(s: &Surface) -> Vec<String> {
    let mut paths: Vec<String> = s
        .changes("board")
        .iter()
        .map(|change| change.path[2..].join("/"))
        .collect();
    paths.sort();
    paths
}

#[test]
fn kept_nodes_whose_parents_do_not_lead_to_the_top_are_refused_and_a_surface_sent_whole_removes_them()
 {
    let cases: [(&str, &[[&str; 3]], &str); 4] = [
        ("under a missing node", &[["b", "gone", "a0"]], "b"),
        (
            "in a loop of two",
            &[["x", "y", "a0"], ["y", "x", "a0"]],
            "x",
        ),
        ("its own parent", &[["s", "s", "a0"]], "s"),
        ("with an empty id", &[["", "", "a1"]], ""),
    ];
    for (name, broken, under) in cases {
        let mut nodes = vec![["main", "", "a0"], ["c1", "main", "a0"]];
        nodes.extend_from_slice(broken);
        let kept = stored(&nodes);
        let mut s = Surface::load(Some(&kept));
        let refused = s.apply(&[format!(r#"["move", "c1", "{under}", null]"#)]);
        if !under.is_empty() {
            assert_eq!(refused.len(), 1, "{name}: moving c1 under {under}");
            assert_eq!(
                written(&s),
                Vec::<String>::new(),
                "{name}: the refused move"
            );
        }

        let mut s = Surface::load(Some(&kept));
        let refused =
            s.replace(br#"[{"id": "main", "k": "col", "c": [{"id": "c1", "k": "col"}]}]"#);
        assert_eq!(refused, [], "{name}: the whole surface");
        let mut want: Vec<&str> = broken.iter().map(|node| node[0]).collect();
        want.sort();
        assert_eq!(written(&s), want, "{name}: only the strays are removed");
    }
}

#[test]
fn a_whole_surface_with_no_room_for_a_node_changes_nothing() {
    let kept = stored(&[["main", "", "a0"], ["k1", "main", "!"], ["old", "", "a1"]]);
    let mut s = Surface::load(Some(&kept));
    let refused = s.replace(
        br#"[{"id": "main", "k": "col", "c": [{"id": "new", "k": "col"}, {"id": "k1", "k": "col"}]}]"#,
    );
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(refused[0].reason.contains("not changed"), "{refused:?}");
    assert_eq!(written(&s), Vec::<String>::new());
}

#[test]
fn a_move_before_itself_is_a_no_op_only_under_its_own_parent() {
    let kept = stored(&[
        ["main", "", "a0"],
        ["other", "", "a1"],
        ["c1", "main", "a0"],
    ]);
    for (parent, refused) in [("main", 0), ("other", 1)] {
        let mut s = Surface::load(Some(&kept));
        let answer = s.apply(&[format!(r#"["move", "c1", "{parent}", "c1"]"#)]);
        assert_eq!(answer.len(), refused, "under {parent}: {answer:?}");
        assert_eq!(written(&s), Vec::<String>::new(), "under {parent}");
    }
}

fn chain(prefix: &str, n: usize) -> String {
    let open: String = (1..n)
        .map(|i| format!(r#"{{"id":"{prefix}{i}","k":"col","c":["#))
        .collect();
    format!(
        r#"{open}{{"id":"{prefix}{n}","k":"col"}}{}"#,
        "]}".repeat(n - 1)
    )
}

fn add_chain(prefix: &str, n: usize) -> String {
    format!(r#"["add","{prefix}1",null,null,{}]"#, chain(prefix, n))
}

fn refused_for_depth(refused: &[surface::Refusal]) {
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(refused[0].reason.contains("depth"), "{refused:?}");
}

#[test]
fn nesting_past_max_depth_is_refused_on_add() {
    let ops: Vec<String> = (1..=MAX_DEPTH)
        .map(|i| {
            let parent = match i {
                1 => "null".to_string(),
                _ => format!(r#""n{}""#, i - 1),
            };
            format!(r#"["add","n{i}",{parent},null,{{"k":"col"}}]"#)
        })
        .collect();
    assert_eq!(Surface::load(None).apply(&ops), []);

    let mut s = Surface::load(None);
    assert_eq!(s.apply(&[add_chain("n", MAX_DEPTH)]), []);
    let past = format!(r#"["add","too-deep","n{MAX_DEPTH}",null,{{"k":"col"}}]"#);
    refused_for_depth(&s.apply(&[past]));
    assert!(s.node("too-deep").is_none());

    let mut s = Surface::load(None);
    refused_for_depth(&s.apply(&[add_chain("n", MAX_DEPTH + 1)]));
    assert_eq!(written(&s), Vec::<String>::new());
}

#[test]
fn nesting_past_max_depth_is_refused_on_move() {
    let build = |a: usize, b: usize| {
        let mut s = Surface::load(None);
        assert_eq!(s.apply(&[add_chain("a", a), add_chain("b", b)]), []);
        s
    };
    let half = MAX_DEPTH / 2;
    let mut s = build(half, MAX_DEPTH - half);
    assert_eq!(s.apply(&[format!(r#"["move","b1","a{half}",null]"#)]), []);

    let mut s = build(half + 1, MAX_DEPTH - half);
    let before = s.changes("board").len();
    refused_for_depth(&s.apply(&[format!(r#"["move","b1","a{}",null]"#, half + 1)]));
    assert_eq!(s.changes("board").len(), before);
    assert_eq!(s.node("b1").map(|node| node.parent.as_str()), Some(ROOT));
}

#[test]
fn nesting_past_max_depth_is_left_out_of_a_whole_surface() {
    let last = format!("n{MAX_DEPTH}");
    let mut s = Surface::load(None);
    assert_eq!(
        s.replace(format!("[{}]", chain("n", MAX_DEPTH)).as_bytes()),
        []
    );
    assert!(s.node(&last).is_some());

    let mut s = Surface::load(None);
    let refused = s.replace(format!("[{}]", chain("n", MAX_DEPTH + 1)).as_bytes());
    refused_for_depth(&refused);
    assert_eq!(refused[0].id, format!("n{}", MAX_DEPTH + 1));
    assert!(s.node(&last).is_some());
    assert!(s.node(&format!("n{}", MAX_DEPTH + 1)).is_none());
}

fn board(cards: &[&str]) -> String {
    let lane: Vec<String> = cards
        .iter()
        .map(|card| {
            format!(
                r#"{{"id": "{card}", "k": "card", "c": [{{"id": "{card}.t", "k": "text", "p": {{"text": "{card}"}}}}]}}"#
            )
        })
        .collect();
    format!(
        r#"[{{"id": "todo", "k": "col", "p": {{"head": "Todo"}}, "c": [{}]}}]"#,
        lane.join(",")
    )
}

#[test]
fn a_whole_surface_sent_again_writes_only_what_changed() {
    let mut s = Surface::load(None);
    assert_eq!(s.replace(board(&["c1", "c2", "c3"]).as_bytes()), []);
    let first = s.changes("board");
    assert_eq!(first.len(), 7);
    let tree = Value::Object(
        first
            .into_iter()
            .map(|change| (change.path[2].clone(), change.value.unwrap()))
            .collect(),
    );

    let cases: [(&str, &[&str], &[&str]); 5] = [
        ("the same board", &["c1", "c2", "c3"], &[]),
        (
            "one new card at the end",
            &["c1", "c2", "c3", "c4"],
            &["c4", "c4.t"],
        ),
        (
            "one new card in the middle",
            &["c1", "c4", "c2", "c3"],
            &["c4", "c4.t"],
        ),
        ("a card moved to the top", &["c3", "c1", "c2"], &["c3/at"]),
        ("a card removed", &["c1", "c3"], &["c2", "c2.t"]),
    ];
    for (name, cards, want) in cases {
        let mut s = Surface::load(Some(&tree));
        assert_eq!(s.replace(board(cards).as_bytes()), [], "{name}");
        assert_eq!(written(&s), want, "{name}");
        assert_eq!(s.children("todo"), cards, "{name}");
    }
}

#[test]
fn positions_sort_where_they_are_put_and_stay_short() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut keys: Vec<String> = Vec::new();
    for _ in 0..5000 {
        let mut i = random(keys.len() + 1);
        match random(3) {
            0 => i = keys.len(),
            1 => i = 0,
            _ => {}
        }
        let low = if i > 0 { keys[i - 1].as_str() } else { "" };
        let high = keys.get(i).map_or("", String::as_str);
        let key = surface::between(low, high).unwrap();
        assert!(
            low < key.as_str(),
            "between {low:?} and {high:?} gave {key:?}"
        );
        assert!(
            high.is_empty() || key.as_str() < high,
            "between {low:?} and {high:?} gave {key:?}"
        );
        keys.insert(i, key);
    }
    let mut at = String::new();
    for _ in 0..4000 {
        at = surface::between(&at, "").unwrap();
    }
    assert!(
        at.len() <= 4,
        "the 4,000th card put at the end has position {at:?}"
    );
    let spread = surface::spread("a0", "a1", 4000).unwrap();
    assert_eq!(spread.len(), 4000);
    assert!(spread.windows(2).all(|pair| pair[0] < pair[1]));
    let longest = spread.iter().map(String::len).max().unwrap();
    assert!(
        longest <= 6,
        "4,000 positions spread between neighbours reach {longest}"
    );
}

#[test]
fn input_is_one_object_or_one_frame_a_line() {
    let cases = [
        (
            r#"{"title": "Deploy", "nodes": [{"id": "t", "k": "text", "p": {"text": "Ready"}}]}"#,
            Some(("Deploy", 1)),
        ),
        (
            "{\"title\":\"Live\",\"nodes\":[{\"id\":\"a\",\"k\":\"text\",\"p\":{\"text\":\"One\"}}]}\n{\"ops\":[[\"add\",\"b\",null,null,{\"id\":\"b\",\"k\":\"text\",\"p\":{\"text\":\"Two\"}}]]}\n",
            Some(("Live", 2)),
        ),
        (
            "\n{\"nodes\":[{\"id\":\"a\",\"k\":\"text\",\"p\":{\"text\":\"One\"}}]}\n\n",
            Some(("", 1)),
        ),
        ("   \n\t\n", None),
        ("{bad", None),
        (
            r#"{"nodes":[{"id":"a","k":"text","p":{"text":"x"}}],"ops":[]}"#,
            None,
        ),
        (r#"{"title":"empty"}"#, None),
    ];
    for (input, want) in cases {
        let got = surface::parse_input(input.as_bytes())
            .ok()
            .map(|(frames, title)| {
                let mut s = Surface::load(None);
                assert_eq!(surface::apply_frames(&mut s, &frames), [], "{input}");
                (title, s.count())
            });
        assert_eq!(
            got,
            want.map(|(title, count)| (title.to_string(), count)),
            "{input}"
        );
    }
}

fn surface_of(document: &str) -> (Surface, Vec<surface::Refusal>) {
    let (frames, _) = surface::parse_input(document.as_bytes()).unwrap();
    let mut s = Surface::load(None);
    let refused = surface::apply_frames(&mut s, &frames);
    (s, refused)
}

#[test]
fn a_node_the_catalog_does_not_take_is_refused() {
    for (name, node) in [
        ("choice empty options", r#""k":"choice","p":{"options":[]}"#),
        (
            "choice missing options",
            r#""k":"choice","p":{"label":"Pick"}"#,
        ),
        (
            "choice non-string option",
            r#""k":"choice","p":{"options":[123]}"#,
        ),
        ("facts missing rows", r#""k":"facts","p":{}"#),
        ("facts non-list row", r#""k":"facts","p":{"rows":["bad"]}"#),
        ("items missing label", r#""k":"items","p":{"rows":[["a"]]}"#),
        ("items missing rows", r#""k":"items","p":{"label":"Parts"}"#),
        ("field of no lines", r#""k":"field","p":{"lines":0}"#),
        ("field of half a line", r#""k":"field","p":{"lines":1.5}"#),
        ("table missing head", r#""k":"table","p":{"rows":[["a"]]}"#),
        ("table missing rows", r#""k":"table","p":{"head":["A"]}"#),
        ("media missing src", r#""k":"media","p":{"alt":"x"}"#),
    ] {
        let (_, refused) = surface_of(&format!(r#"{{"nodes":[{{"id":"n",{node}}}]}}"#));
        assert!(!refused.is_empty(), "{name}");
    }
}

#[test]
fn items_read_as_their_label_and_a_line_for_each_title_and_detail() {
    let (s, refused) = surface_of(
        r#"{"nodes":[{"id":"i","k":"items","p":{"label":"Parts","rows":[["Roof","Two people"],["Floor"]]}}]}"#,
    );
    assert_eq!(refused, []);
    assert_eq!(surface::plain(&s), "Parts\n- Roof\n  Two people\n- Floor\n");
}

#[test]
fn relative_media_is_resolved_against_the_folder() {
    let (mut s, refused) =
        surface_of(r#"{"nodes":[{"id":"m","k":"media","p":{"src":"shots/ui.png","alt":"UI"}}]}"#);
    assert_eq!(refused, []);
    s.resolve_media("/tmp/work");
    let src = s
        .snapshot()
        .get("m")
        .and_then(|node| node.get("p")?.get("src"))
        .cloned();
    assert_eq!(src, Some(json!("/tmp/work/shots/ui.png")));
}

/// A test runs on a thread of 2 MiB, which plain recursion over these would overflow.
#[test]
fn nesting_from_a_program_never_overflows_the_stack() {
    let nested = |levels: usize| "[".repeat(levels) + &"]".repeat(levels);
    let (frames, _) =
        surface::parse_input(format!(r#"{{"nodes":{}}}"#, nested(9999)).as_bytes()).unwrap();
    let refused = surface::apply_frames(&mut Surface::load(None), &frames);
    assert_eq!(refused.len(), 1);
    for levels in [10_000, 1_000_000] {
        let deep = format!(r#"{{"nodes":{}}}"#, nested(levels));
        assert_eq!(
            surface::parse_input(deep.as_bytes()),
            Err("line 1: exceeded max depth".to_string())
        );
        let refused = Surface::load(None).replace(nested(levels + 1).as_bytes());
        assert_eq!(refused.len(), 1);
        assert_eq!(Surface::load(None).apply(&[nested(levels + 1)]).len(), 1);
    }

    for op in [
        add_chain("n", 4000),
        format!(r#"["set","a",{{"rows":{}}}]"#, nested(9000)),
        format!(
            r#"["add","a",null,null,{{"k":"text","p":{{"text":{}}}}}]"#,
            nested(9000)
        ),
    ] {
        let mut s = Surface::load(None);
        assert_eq!(s.apply(&[op]).len(), 1);
    }
    let mut s = Surface::load(None);
    assert!(
        !s.replace(format!("[{}]", chain("n", 4000)).as_bytes())
            .is_empty()
    );
    let one = In::default();
    assert_eq!(one.clone(), one);
}

#[test]
fn a_stored_chain_of_any_depth_is_walked() {
    let levels = 20_000;
    let entries = (0..levels).map(|i| {
        let parent = if i == 0 {
            String::new()
        } else {
            format!("n{}", i - 1)
        };
        let node = json!({"k": "col", "parent": parent, "at": "a0"});
        (format!("n{i}"), node)
    });
    let mut s = Surface::load(Some(&Value::Object(entries.collect())));
    assert_eq!(s.count(), levels);
    assert_eq!(surface::plain(&s), "");
    let refused = s.apply(&[r#"["move","n0","",null]"#, r#"["del","n0"]"#]);
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(s.count(), 0);
    assert_eq!(s.changes("board").len(), levels);
}

#[test]
fn the_files_of_a_surface_are_its_pictures_and_what_a_person_drags_out() {
    let kept = json!({
        "drawn": {"k": "media", "p": {"src": "/a/drawn.png", "file": "/a/original.png"}, "parent": "", "at": "a0"},
        "row": {"k": "row", "p": {"src": "/a/not-shown.png", "file": "/a/report.pdf"}, "parent": "", "at": "a1"},
        "empty": {"k": "media", "p": {"src": "", "file": ""}, "parent": "", "at": "a2"},
        "bare": {"k": "media", "parent": "", "at": "a3"},
    });
    let s = Surface::load(Some(&kept));
    let mut files = s.files();
    files.sort_unstable();
    assert_eq!(files, ["/a/drawn.png", "/a/original.png", "/a/report.pdf"]);
}
