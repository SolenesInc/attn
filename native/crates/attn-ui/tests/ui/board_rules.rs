//! The rules a board of cards holds, read from the gallery's board story.

use rune::{App, AppSpec, Cx, El, ElementInfo, Env, Runtime, el};

const WINDOW: (f32, f32) = (1400.0, 1100.0);

fn view(_: &(), _: &mut Cx<()>) -> El {
    el()
}

fn story(dark: bool, variant: &str) -> Runtime<()> {
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("board-rules", WINDOW, || (), view)
    })
    .playground(attn_ui::playground::<()>().enabled(true))
    .headless_runtime(WINDOW, Env::new(dark, 2.0));
    rt.frame(0.0);
    rt.open_playground("Blocks/Board", Some(variant));
    rt.frame(0.0);
    rt
}

fn rect(rt: &Runtime<()>, key: &str) -> [f32; 4] {
    rt.playground_element(key)
        .unwrap_or_else(|| panic!("no element {key} on the stage"))
        .rect
}

fn descendants(rt: &Runtime<()>, key: &str) -> Vec<ElementInfo> {
    let outer = rt
        .playground_element(key)
        .unwrap_or_else(|| panic!("no element {key} on the stage"));
    let all = rt.elements();
    all.iter()
        .filter(|e| {
            std::iter::successors(e.parent, |&p| all[p].parent).any(|p| all[p].path == outer.path)
        })
        .cloned()
        .collect()
}

#[test]
fn nothing_a_board_draws_runs_past_its_sides_at_the_smallest_window() {
    for dark in [true, false] {
        let rt = story(dark, "Smallest long");
        let board = rect(&rt, "board");
        for e in descendants(&rt, "board") {
            let [x, _, w, _] = e.rect;
            if w <= 0.0 {
                continue;
            }
            assert!(
                x >= board[0] - 0.5 && x + w <= board[0] + board[2] + 0.5,
                "{:?} at {:?} runs past the board at {board:?}",
                e.key,
                e.rect
            );
        }
    }
}
