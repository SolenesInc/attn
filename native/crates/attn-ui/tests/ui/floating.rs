//! The rules the dialog block and the controls and blocks it carries hold, read from the
//! floating gallery's stories.

use rune::{App, AppSpec, Cx, El, ElementInfo, Env, Runtime, el};

fn bottom(e: &ElementInfo) -> f32 {
    e.rect[1] + e.rect[3]
}

/// The smallest window at 150% text: 800 by 600 points shown at 1.5.
const SMALLEST_LARGE_TEXT: (f32, f32) = (800.0 / 1.5, 600.0 / 1.5);

/// A dialog of each size, and how many lines its body says, from one to ten windows' worth.
#[derive(Clone, Copy)]
struct Asking {
    size: attn_ui::blocks::DialogSize,
    lines: usize,
}

thread_local! {
    static ASKED: std::cell::Cell<Option<Asking>> = const { std::cell::Cell::new(None) };
}

fn asking(asking: &Asking, _: &mut Cx<Asking>) -> El {
    use attn_ui::blocks::{Actions, Dialog, Prose};
    use attn_ui::system::Button;
    let t = attn_ui::colors::scheme_for(None).colors(true).ui;
    let mut layer = Vec::new();
    Dialog::new("rule", "Restart shared Codex now?")
        .size(asking.size)
        .on_close(|_: &mut Asking| {})
        .push_all((0..asking.lines).map(|i| {
            Prose::lead(
                format!("rule.line.{i}"),
                "Every Codex tile in this profile goes offline.",
            )
            .build(&t)
        }))
        .actions(
            Actions::new("rule.actions")
                .then_end()
                .push(Button::new("Restart now").build(&t).key("rule.confirm")),
        )
        .build(&t, &mut layer);
    rune::col().w_full().h_full().children(layer)
}

fn asked(case: Asking) -> Runtime<Asking> {
    ASKED.with(|a| a.set(Some(case)));
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new(
            "floating",
            SMALLEST_LARGE_TEXT,
            || ASKED.with(|a| a.get()).expect("a case"),
            asking,
        )
    })
    .headless_runtime(SMALLEST_LARGE_TEXT, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(1.0);
    rt
}

#[test]
fn a_dialogs_actions_stay_whole_in_the_window_and_its_body_scrolls_however_long() {
    use attn_ui::blocks::DialogSize;
    let (w, h) = SMALLEST_LARGE_TEXT;
    for size in [
        DialogSize::Prompt,
        DialogSize::Form,
        DialogSize::Sheet,
        DialogSize::Tour,
    ] {
        for lines in [1, 4, 12, 24, 120] {
            let rt = asked(Asking { size, lines });
            let all = rt.elements();
            let find = |key: &str| {
                all.iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("no {key}"))
                    .clone()
            };
            let confirm = find("rule.confirm");
            let [x, y, cw, ch] = confirm.rect;
            assert!(
                x >= 0.0 && y >= 0.0 && x + cw <= w && y + ch <= h,
                "{size:?}, {lines} lines: the action at {:?} is not whole in the {w}x{h} window",
                confirm.rect
            );
            assert_eq!(
                confirm.visible, confirm.rect,
                "{size:?}, {lines} lines: the action is cut"
            );
            let body = find("rule.body");
            let last = find(&format!("rule.line.{}", lines - 1));
            let shown = last.visible[3] >= last.rect[3] - 0.5;
            let fits = bottom(&last) <= bottom(&body) + 0.5;
            assert_eq!(
                shown, fits,
                "{size:?}, {lines} lines: the last line is shown {shown} though it fits {fits}"
            );
            assert!(
                bottom(&body) <= y,
                "{size:?}, {lines} lines: the body ends at {} below the action at {y}",
                bottom(&body)
            );
            if lines == 120 {
                let header = find("header");
                assert!(
                    body.visible[1] + 0.5 >= bottom(&header) + 16.0 - attn_ui::system::RING_REACH,
                    "{size:?}, {lines} lines: rows scroll up to {} under a head that ends at {}",
                    body.visible[1],
                    bottom(&header)
                );
            }
        }
    }
}

#[test]
fn a_shown_refusal_leaves_a_horizontal_viewport_without_the_focus_where_it_was() {
    fn view(refused: &bool, _: &mut Cx<bool>) -> El {
        rune::col()
            .key("body")
            .size(320.0, 240.0)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(
                rune::row()
                    .key("strip")
                    .size(320.0, 100.0)
                    .scroll_x()
                    .children((0..20).map(|i| el().key(format!("cell{i}")).size(80.0, 100.0))),
            )
            .child(el().key("field").w_full().h(30.0).focusable(true))
            .child(el().w_full().h(100.0))
            .children(refused.then(|| el().key("refusal").w_full().h(20.0)))
    }
    let mut rt = Runtime::new(false, view, (320.0, 240.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt.update(|_, tx| tx.focus("field", true));
    rt.settle_all();
    rt.frame(0.0);
    rt.wheel_xy(100.0, 50.0, -580.0, 0.0);
    rt.settle_all();
    rt.frame(0.0);
    let strip_offset = |rt: &Runtime<bool>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("cell0"))
            .expect("the strip's first cell")
            .scrolled[0]
    };
    let wheeled = strip_offset(&rt);
    assert!(wheeled > 0.0, "the wheel moved the strip");

    rt.update(|refused, tx| {
        *refused = true;
        attn_ui::blocks::show_refusal(tx, "body", "refusal", Some("field"));
    });
    rt.frame(0.0);

    let refusal = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("refusal"))
        .expect("the refusal");
    assert_eq!(
        refusal.visible[3], refusal.rect[3],
        "the refusal shows whole"
    );
    assert_eq!(
        strip_offset(&rt),
        wheeled,
        "the strip stays where the wheel put it"
    );
}
