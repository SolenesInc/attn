//! What holds of every layout, whatever was done to it. The values that Go prints say what each step does.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::{BTreeMap, HashMap, HashSet};

use attn_garden::layouttree::*;

const ROUNDS: u64 = 300;
const STEPS: usize = 40;

struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, sides: usize) -> usize {
        (self.roll() % sides as u64) as usize
    }

    fn coin(&mut self) -> bool {
        self.below(2) == 0
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len())]
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * (self.below(1 << 20) as f64 / f64::from(1 << 20))
    }
}

fn rounds(round: impl Fn(&mut Dice)) {
    for seed in 1..=ROUNDS {
        round(&mut Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)));
    }
}

fn check_well_formed(node: &Node) {
    match &node.kind[..] {
        "pane" => assert!(
            !node.pane_id.is_empty() && node.children.is_empty(),
            "{node:?}"
        ),
        "tile" => assert!(
            !node.tile_id.is_empty() && !node.tile_kind.is_empty() && node.children.is_empty(),
            "{node:?}"
        ),
        "split" => {
            assert_eq!(node.children.len(), 2, "{node:?}");
            assert!(
                [DIRECTION_VERTICAL, DIRECTION_HORIZONTAL].contains(&&node.direction[..]),
                "{node:?}"
            );
            assert!(
                node.ratio > 0.0 && node.ratio < 1.0,
                "a side collapses: {node:?}"
            );
            node.children.iter().for_each(check_well_formed);
        }
        kind => panic!("{kind} is no pane, tile or split"),
    }
}

fn along(node: &Node, direction: &str) -> bool {
    node.kind == "split" && node.direction == direction
}

fn tiles_along(node: &Node, direction: &str) -> usize {
    match along(node, direction) {
        true => node
            .children
            .iter()
            .map(|child| tiles_along(child, direction))
            .sum(),
        false => 1,
    }
}

fn shares(node: &Node, direction: &str, share: f64) -> Vec<f64> {
    if !along(node, direction) {
        return vec![share];
    }
    if node.ratio_locked {
        let tiles = tiles_along(node, direction);
        return vec![share / tiles as f64; tiles];
    }
    let mut each = shares(&node.children[0], direction, share * node.ratio);
    each.extend(shares(
        &node.children[1],
        direction,
        share * (1.0 - node.ratio),
    ));
    each
}

fn check_automatic_chains_share_equally(node: &Node) {
    if node.kind == "split" && !node.ratio_locked {
        let shares = shares(node, &node.direction, 1.0);
        let equal = shares.iter().all(|share| (share - shares[0]).abs() < 1e-9);
        assert!(equal, "{} shares {shares:?}", node.split_id);
    }
    node.children
        .iter()
        .for_each(check_automatic_chains_share_equally);
}

fn splits(node: &Node) -> Vec<&Node> {
    let below = node.children.iter().flat_map(splits);
    let own = (node.kind == "split").then_some(node);
    own.into_iter().chain(below).collect()
}

fn leaves(node: &Node) -> Vec<&Node> {
    match &node.kind[..] {
        "split" => node.children.iter().flat_map(leaves).collect(),
        "" => Vec::new(),
        _ => vec![node],
    }
}

fn id(leaf: &Node) -> &str {
    if leaf.kind == "pane" {
        &leaf.pane_id
    } else {
        &leaf.tile_id
    }
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

fn minting(prefix: &'static str) -> impl FnMut() -> String {
    let mut minted = 0;
    move || {
        minted += 1;
        format!("{prefix}{minted}")
    }
}

#[test]
fn a_layout_stays_a_tree_of_the_leaves_it_was_given() {
    const DIRECTIONS: [&str; 4] = [DIRECTION_VERTICAL, DIRECTION_HORIZONTAL, "", "diagonal"];
    const PARAMS: [&str; 3] = ["", "/tmp/notes.md", "  /tmp/spaced.md  "];
    const SESSIONS: [&str; 3] = ["", "sess-a", "  sess-b  "];
    rounds(|dice| {
        let mut mint = minting("n");
        let mut tree = default_layout("p0");
        let mut panes = vec!["p0".to_string()];
        let mut tiles: BTreeMap<String, [String; 3]> = BTreeMap::new();
        let mut windows: HashMap<String, TileWindow> = HashMap::new();
        for _ in 0..STEPS {
            let all: Vec<String> = panes.iter().chain(tiles.keys()).cloned().collect();
            let leaf = dice.pick(&all).clone();
            let direction = *dice.pick(&DIRECTIONS);
            let ratio = dice.between(-1.0, 2.0);
            let next = match dice.below(8) {
                0 if !panes.is_empty() => {
                    let (target, new) = (dice.pick(&panes).clone(), mint());
                    panes.push(new.clone());
                    split(&tree, &target, &new, &mint(), direction, ratio)
                }
                1 => {
                    let known: Vec<&String> = tiles.keys().filter(|tile| **tile != leaf).collect();
                    let tile = match known.is_empty() || dice.coin() {
                        true => mint(),
                        false => (*dice.pick(&known)).clone(),
                    };
                    let kind = *dice.pick(&["markdown", "browser", " seed "]);
                    let (params, session) = (*dice.pick(&PARAMS), *dice.pick(&SESSIONS));
                    let before = tiles.get(&tile).map(|[_, _, session]| session.clone());
                    let kept = match session.trim() {
                        "" => before.unwrap_or_default(),
                        session => session.into(),
                    };
                    tiles.insert(
                        tile.clone(),
                        [kind.trim().into(), params.trim().into(), kept],
                    );
                    let docked = TileLeaf {
                        tile_id: tile,
                        tile_kind: kind.into(),
                        tile_params: params.into(),
                        tile_session_id: attn_protocol::SessionID::new(session),
                    };
                    let at = Placement::new(direction, dice.coin(), &mint(), ratio);
                    dock_tile(&tree, &leaf, &at, &docked)
                }
                2 if all.len() > 1 => {
                    panes.retain(|pane| *pane != leaf);
                    tiles.remove(&leaf);
                    windows.remove(&leaf);
                    remove(&tree, &leaf)
                }
                3 => {
                    let frame = TileWindow {
                        x: dice.between(-2000.0, 4000.0),
                        width: dice.between(1.0, 4000.0),
                        ..TileWindow::default()
                    };
                    windows.insert(leaf.clone(), frame);
                    pop_out(&tree, &leaf, frame)
                }
                4 => {
                    windows.remove(&leaf);
                    bring_back(&tree, &leaf)
                }
                5 if tiles.contains_key(&leaf) => {
                    let (params, session) = (*dice.pick(&PARAMS), *dice.pick(&SESSIONS));
                    let kept = tiles.get_mut(&leaf).unwrap();
                    (kept[1], kept[2]) = (params.trim().into(), session.trim().into());
                    let next = update_tile_params(&tree, &leaf, params).unwrap();
                    update_tile_session_id(&next, &leaf, session)
                }
                6 if tree.kind == "split" => {
                    let resized = dice.pick(&splits(&tree)).split_id.clone();
                    let ratio = if dice.below(4) == 0 { 0.0 } else { ratio };
                    let next = set_split_ratio(&tree, &resized, ratio).unwrap();
                    let split = splits(&next)
                        .into_iter()
                        .find(|split| split.split_id == resized);
                    let split = split.unwrap();
                    assert_eq!(split.ratio_locked, ratio != 0.0);
                    if ratio != 0.0 {
                        assert_eq!(split.ratio, ratio.clamp(0.001, 0.999));
                    }
                    Some(next)
                }
                _ => {
                    let next = rebalance(tree.clone());
                    assert_eq!(
                        rebalance(next.clone()),
                        next,
                        "a second rebalance changes nothing"
                    );
                    check_automatic_chains_share_equally(&next);
                    Some(next)
                }
            };
            tree = next.expect("the leaf is in the layout");
            check_well_formed(&tree);
            validate(&tree).unwrap();
            assert_eq!(sorted(pane_ids(&tree)), sorted(panes.clone()));
            assert_eq!(
                sorted(tile_ids(&tree)),
                tiles.keys().cloned().collect::<Vec<_>>()
            );
            for leaf in leaves(&tree) {
                assert_eq!(leaf.window.as_ref(), windows.get(id(leaf)));
            }
            for tile in tile_leaves(&tree) {
                let kept = [
                    tile.tile_kind,
                    tile.tile_params,
                    tile.tile_session_id.to_string(),
                ];
                assert_eq!(kept, tiles[&tile.tile_id]);
            }
            let main = main_leaf_ids(&tree);
            for closing in &main {
                let left: HashSet<String> =
                    main.iter().filter(|id| *id != closing).cloned().collect();
                match next_in_position(&tree, closing, &left, &[]) {
                    Some(next) => assert!(left.contains(&next)),
                    None => assert!(
                        left.is_empty(),
                        "closing {closing} leaves nothing active of {main:?}"
                    ),
                }
            }
        }
    });
}

fn real_layouts() -> Vec<Node> {
    let layouts = include_str!("../../../internal/layouttree/testdata/real_layouts.json");
    let layouts: Vec<serde_json::Value> = serde_json::from_str(layouts).unwrap();
    let layouts = layouts
        .iter()
        .map(|layout| decode_layout(&layout.to_string()).unwrap());
    layouts.collect()
}

fn prefixed(mut node: Node, prefix: &str) -> Node {
    for id in [&mut node.pane_id, &mut node.tile_id, &mut node.split_id] {
        if !id.is_empty() {
            id.insert_str(0, prefix);
        }
    }
    let children = std::mem::take(&mut node.children).into_iter();
    node.children = children.map(|child| prefixed(child, prefix)).collect();
    node
}

#[test]
fn every_leaf_is_kept_as_it_was_across_moves_between_two_layouts() {
    let layouts = real_layouts();
    let records = |trees: &[Node; 2]| {
        let each = trees.iter().flat_map(leaves);
        let mut each: Vec<Node> = each.cloned().collect();
        each.sort_by(|a, b| id(a).cmp(id(b)));
        each
    };
    rounds(|dice| {
        let mut trees = [
            prefixed(dice.pick(&layouts).clone(), "a-"),
            prefixed(dice.pick(&layouts).clone(), "b-"),
        ];
        let want = records(&trees);
        let mut mint = minting("minted-");
        for _ in 0..STEPS {
            let from = dice.below(2);
            let (source, target) = (&trees[from], &trees[1 - from]);
            let movable = leaf_ids(source);
            if movable.is_empty() {
                continue;
            }
            let leaf = dice.pick(&movable);
            let mut anchors = leaf_ids(target);
            anchors.push(String::new());
            let direction = *dice.pick(&[DIRECTION_VERTICAL, DIRECTION_HORIZONTAL]);
            let at = Placement::new(direction, dice.coin(), &mint(), dice.between(0.1, 0.9));
            let moved =
                move_leaf_between_layouts(source, target, leaf, dice.pick(&anchors), &at, "taken");
            let moved = moved.expect("the leaf is in the source");
            assert_eq!(
                moved.final_leaf_id, *leaf,
                "no id of the two layouts is the same"
            );
            trees[from] = moved.source_layout;
            trees[1 - from] = moved.target_layout;
            trees.iter().for_each(|tree| validate(tree).unwrap());
            assert_eq!(records(&trees), want);
        }
    });
}

fn generated(dice: &mut Dice, depth: usize, mint: &mut impl FnMut() -> String) -> Node {
    if depth == 0 || dice.below(4) == 0 {
        let mut leaf = default_layout(&mint());
        leaf.wanted_cols = dice.below(200) as i64;
        return leaf;
    }
    Node {
        kind: "split".into(),
        split_id: mint(),
        direction: dice
            .pick(&[DIRECTION_VERTICAL, DIRECTION_HORIZONTAL])
            .to_string(),
        ratio: dice.between(0.1, 0.9),
        ratio_locked: dice.coin(),
        children: vec![
            generated(dice, depth - 1, mint),
            generated(dice, depth - 1, mint),
        ]
        .into(),
        ..Node::default()
    }
}

fn check_a_rebuilt_row_keeps_everything(tree: &Node) {
    let row: Vec<Node> = columns(tree).into_iter().cloned().collect();
    let rebuilt = from_columns(row.clone(), &mut minting("rebuilt-"));
    assert_eq!(leaf_ids(&rebuilt), leaf_ids(tree));
    let again: Vec<Node> = columns(&rebuilt).into_iter().cloned().collect();
    assert_eq!(again, row);
    validate(&rebuilt).unwrap();
}

#[test]
fn a_row_rebuilt_from_its_columns_keeps_each_column_and_their_order() {
    real_layouts()
        .iter()
        .for_each(check_a_rebuilt_row_keeps_everything);
    rounds(|dice| {
        let depth = dice.below(7);
        check_a_rebuilt_row_keeps_everything(&generated(dice, depth, &mut minting("n")));
    });
}

fn heights(stack: &Node, height: f64) -> Vec<(String, f64)> {
    if !along(stack, DIRECTION_HORIZONTAL) {
        return vec![(id(stack).into(), height)];
    }
    let mut each = heights(&stack.children[0], height * stack.ratio);
    each.extend(heights(&stack.children[1], height * (1.0 - stack.ratio)));
    each
}

#[test]
fn a_tile_moved_in_its_stack_trades_places_and_keeps_every_height() {
    rounds(|dice| {
        let mut mint = minting("n");
        let mut stack = default_layout("p0");
        for _ in 0..dice.below(6) {
            let target = dice.pick(&leaf_ids(&stack)).clone();
            stack = split(&stack, &target, &mint(), &mint(), DIRECTION_HORIZONTAL, 0.5).unwrap();
            stack = rebalance(stack);
        }
        let ids: Vec<String> = splits(&stack)
            .iter()
            .map(|split| split.split_id.clone())
            .collect();
        for id in ids {
            if dice.coin() {
                stack = set_split_ratio(&stack, &id, dice.between(0.05, 0.95)).unwrap();
            }
        }
        let mut left = default_layout("left");
        left.wanted_cols = 70;
        let row = Node {
            kind: "split".into(),
            split_id: "row".into(),
            direction: DIRECTION_VERTICAL.into(),
            ratio: 0.3,
            ratio_locked: true,
            children: vec![left.clone(), stack].into(),
            ..Node::default()
        };
        let wanted = ColumnTraits {
            wanted_cols: 90,
            ..ColumnTraits::default()
        };
        let tree = set_column_traits(&row, "p0", wanted).unwrap();
        let mut order = leaf_ids(columns(&tree)[1]);
        let at = dice.below(order.len());
        let (leaf, down) = (order[at].clone(), dice.coin());
        let to = if down {
            Some(at + 1)
        } else {
            at.checked_sub(1)
        };
        let next = move_in_stack(&tree, &leaf, down);
        let Some(to) = to.filter(|to| *to < order.len()) else {
            assert_eq!(next, None, "{leaf} is at the end of its stack");
            return;
        };
        let next = next.unwrap();
        check_well_formed(&next);
        order.swap(at, to);
        let stack = columns(&next)[1];
        assert_eq!(leaf_ids(stack), order);
        let before: BTreeMap<String, f64> = heights(columns(&tree)[1], 1.0).into_iter().collect();
        for (id, height) in heights(stack, 1.0) {
            assert!(
                (before[&id] - height).abs() < 1e-9,
                "{id}: {} to {height}",
                before[&id]
            );
        }
        assert_eq!(column_traits_of(&next, &leaf), wanted);
        assert_eq!(next.children[0], left);
    });
}

#[test]
fn a_layout_nested_as_deep_as_json_goes_is_read_changed_and_written() {
    // Go refuses JSON nested past 10,000 levels; a split takes two of them, its object and its list.
    const SPLITS: usize = 4_990;
    let mut stored = String::new();
    for at in 0..SPLITS {
        stored += &format!(
            r#"{{"type":"split","split_id":"s{at}","direction":"vertical","ratio":0.5,"children":[{{"type":"pane","pane_id":"p{at}"}},"#
        );
    }
    stored += r#"{"type":"pane","pane_id":"last"}"#;
    stored += &"]}".repeat(SPLITS);
    let tree = decode_layout(&stored).unwrap();
    validate(&tree).unwrap();
    assert_eq!(leaf_ids(&tree).len(), SPLITS + 1);
    let next = remove(&rebalance(tree.clone()), "last").unwrap();
    assert_eq!(leaf_ids(&next).len(), SPLITS);
    let moved = split(&next, "p7", "new", "s", DIRECTION_HORIZONTAL, 0.5).unwrap();
    assert_eq!(columns(&moved).len(), SPLITS);
    assert_eq!(
        decode_layout(&encode_layout(&moved).unwrap()).unwrap(),
        moved
    );
    let too_deep = "[".repeat(10_001);
    assert!(decode_layout(&format!(r#"{{"children":{too_deep}"#)).is_err());
}
