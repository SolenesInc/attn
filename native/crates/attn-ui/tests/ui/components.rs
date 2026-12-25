use rune::{Env, Runtime};

struct Opening {
    open: bool,
    mark_alone: bool,
}

fn opening_view(state: &Opening, _: &mut rune::Cx<Opening>) -> rune::El {
    let t = attn_ui::colors::scheme_for(None).colors(true).ui;
    let panel = rune::col().token_motion(attn_ui::kit(&t).motion.overlay);
    if state.mark_alone {
        return panel.child(attn_ui::system::opens_in_place(state.open, &t));
    }
    panel
        .child(
            attn_ui::system::expander(
                "expander",
                "Models",
                state.open,
                false,
                &t,
                |_: &mut Opening, _| {},
            )
            .into(),
        )
        .child(
            attn_ui::system::disclosure(
                "disclosure",
                "Agents",
                state.open,
                None,
                &[],
                false,
                false,
                &t,
                |_: &mut Opening, _| {},
            )
            .into(),
        )
        .child(
            attn_ui::blocks::Page::new()
                .push(
                    attn_ui::blocks::Disclosure::new(
                        "block",
                        "Models",
                        state.open,
                        |_: &mut Opening, _| {},
                    )
                    .push(attn_ui::blocks::Prose::lead("block.prose", "Inside").build(&t))
                    .build(&t),
                )
                .build("page", &t),
        )
}

fn opening(mark_alone: bool, reduced_motion: bool) -> Runtime<Opening> {
    crate::no_system_fonts();
    let mut rt = rune::App::new(rune::AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..rune::AppSpec::new(
            "opening",
            (400.0, 200.0),
            || Opening {
                open: false,
                mark_alone: false,
            },
            opening_view,
        )
    })
    .headless_runtime((400.0, 200.0), Env::new(true, 2.0));
    rt.update(move |state, _| state.mark_alone = mark_alone);
    rt.set_system_reduced_motion(reduced_motion);
    while rt.frame(1.0 / 60.0) {}
    rt
}

fn chevrons_pointing_right(rt: &Runtime<Opening>) -> Result<usize, f32> {
    let closed = -std::f32::consts::FRAC_PI_2;
    let mut right = 0;
    for instance in &rt.instances {
        let turn = instance.params[0];
        if instance.kind() != Some(rune::render::Kind::Glyph) || turn == 0.0 {
            continue;
        }
        if turn != closed {
            return Err(turn);
        }
        right += 1;
    }
    Ok(right)
}

#[test]
fn the_opens_in_place_chevron_turns_at_once_and_asks_for_no_further_frame() {
    for reduced_motion in [false, true] {
        let mut controls = opening(false, reduced_motion);
        let mut mark = opening(true, reduced_motion);
        assert_eq!(chevrons_pointing_right(&controls), Ok(3));
        assert_eq!(chevrons_pointing_right(&mark), Ok(1));
        for open in [true, false] {
            let case = format!("open {open}, reduced motion {reduced_motion}");
            controls.update(move |state, _| state.open = open);
            controls.frame(1.0 / 60.0);
            let right = if open { 0 } else { 3 };
            assert_eq!(chevrons_pointing_right(&controls), Ok(right), "{case}");
            mark.update(move |state, _| state.open = open);
            let more = mark.frame(1.0 / 60.0);
            assert_eq!(chevrons_pointing_right(&mark), Ok(right / 3), "{case}");
            assert!(!more, "{case}: the mark repaints after its turn");
        }
    }
}

#[test]
fn a_whole_button_keeps_its_words_where_its_neighbours_give_way() {
    use attn_ui::system::{Button, DotShape, DotSize, Size, dot};
    crate::no_system_fonts();
    let mut rt = rune::App::new(rune::AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..rune::AppSpec::new(
            "whole",
            (240.0, 80.0),
            || (),
            |_: &(), _: &mut rune::Cx<()>| {
                let t = attn_ui::colors::scheme_for(None).colors(true).ui;
                let button = |said: &str| Button::new(said.to_owned()).size(Size::Compact);
                let mark = dot(t.error, DotShape::Filled, DotSize::Small);
                rune::row()
                    .w_full()
                    .child(button("tiles-measure-their-header").build(&t).into())
                    .child(button("#851").leading(mark).whole().build(&t).into())
                    .child(button("Cache store").build(&t).into())
            },
        )
    })
    .headless_runtime((240.0, 80.0), Env::new(true, 2.0));
    rt.frame(0.0);
    let drawn = rt.elements();
    let box_of = |said: &str| {
        (drawn.iter().find(|e| e.text.as_deref() == Some(said)))
            .unwrap_or_else(|| panic!("{said:?} is not drawn"))
            .rect
    };
    let (number, after) = (box_of("#851"), box_of("Cache store"));
    assert!(
        number[0] + number[2] < after[0],
        "the number at {number:?} runs into the next button's words at {after:?}"
    );
}

#[test]
fn a_call_card_draws_the_whole_command_above_its_output() {
    use attn_ui::blocks::{Kept, call_shell_card};
    crate::no_system_fonts();
    const COMMAND: &str = "cargo test -p parser\n  -- --nocapture";
    let mut rt = rune::App::new(rune::AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..rune::AppSpec::new(
            "call",
            (400.0, 300.0),
            || (),
            |_: &(), _: &mut rune::Cx<()>| {
                let t = attn_ui::colors::scheme_for(None).colors(true).ui;
                let output = Some(("1 failed".to_owned(), Kept::Whole));
                let command = (COMMAND.to_owned(), Kept::Whole);
                rune::col()
                    .w_full()
                    .child(call_shell_card(command, output, false, None, &t))
            },
        )
    })
    .headless_runtime((400.0, 300.0), Env::new(true, 2.0));
    rt.frame(0.0);
    let drawn = rt.elements();
    let command = drawn
        .iter()
        .find(|e| e.text.as_deref() == Some(COMMAND))
        .expect("the card holds its command");
    assert!(command.rect[3] > 0.0);
    assert_eq!(command.visible, command.rect, "the command is cut");
}

struct Reading {
    dark: bool,
}

fn code_view(state: &Reading, _: &mut rune::Cx<Reading>) -> rune::El {
    let t = attn_ui::colors::scheme_for(None).colors(state.dark).ui;
    let kit = attn_ui::kit(&t);
    rune_kit::Markdown::new("```sh\nmake check\n```")
        .style(attn_ui::system::document_style(&t))
        .build(kit)
}

/// The least a code block's edge must weigh to be seen: its width in device pixels times its
/// opacity. The edge attn drew before Rune fixed the width at half a point, two pixels at 30%,
/// was visible; one pixel at 30% was not.
const VISIBLE_EDGE: f32 = 0.59;

#[test]
fn the_edge_of_a_code_block_can_be_seen() {
    crate::no_system_fonts();
    for dark in [true, false] {
        let mut rt = Runtime::new(
            Reading { dark },
            code_view,
            (400.0, 200.0),
            Env::new(dark, 2.0),
        );
        while rt.frame(1.0 / 60.0) {}
        let edge = (rt.instances().iter())
            .map(|i| i.params[0] * i.border[3])
            .fold(0.0, f32::max);
        assert!(edge >= VISIBLE_EDGE, "dark {dark}: {edge}");
    }
}

const RIVER: [f32; 2] = [700.0, 160.0];
const RIVER_WHOLE: f32 = 10.0;
/// How far soft edges and the lines between streams put a stream's height off: 2.6 px at most,
/// where a fill that spilled over its neighbours was 28 px off.
const SOFT_EDGES: f32 = 4.0;

fn river_channel() -> attn_ui::blocks::Channel {
    let stream = |key: &str, ink, points: [f32; 14]| attn_ui::blocks::Stream {
        key: key.into(),
        name: key.into(),
        ink,
        value: None,
        quiet: false,
        picked: false,
        faded: false,
        points: points.into(),
    };
    let [red, blue] =
        [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]].map(|[r, g, b]| rune::Color { r, g, b, a: 1.0 });
    attn_ui::blocks::Channel {
        key: "river".into(),
        label: "What each agent used".into(),
        whole: RIVER_WHOLE,
        span: 130.0,
        ago: (0..14).rev().map(|i| i as f32 * 10.0).collect(),
        gap: 25.0,
        streams: vec![
            stream(
                "builds",
                red,
                [0., 3., 2., 0., 0., 3., 0., 1., 3., 0., 0., 0., 2., 3.],
            ),
            stream(
                "checks",
                blue,
                [4., 0., 1., 5., 2., 0., 4., 0., 0., 5., 1., 4., 0., 2.],
            ),
        ],
        bank: rune::Color::WHITE,
        cursor: None,
        dry: None,
        before: None,
    }
}

fn river_view(state: &Reading, _: &mut rune::Cx<Reading>) -> rune::El {
    let t = attn_ui::colors::scheme_for(None).colors(state.dark).ui;
    attn_ui::blocks::River::<Reading>::new(river_channel(), RIVER[1]).build(&t)
}

#[test]
fn a_stream_that_stops_and_starts_again_covers_only_what_it_measured() {
    crate::no_system_fonts();
    let mut rt = Runtime::new(
        Reading { dark: true },
        river_view,
        (RIVER[0], RIVER[1]),
        Env::new(true, 1.0),
    );
    while rt.frame(1.0 / 60.0) {}
    let water = (rt.elements().into_iter())
        .find(|e| e.key.as_deref() == Some("river.water"))
        .expect("the river has water");
    let (width, high) = (water.rect[2], water.rect[3]);
    let (across, _, pixels) = rt
        .capture_subtree_pixels("river.water")
        .and_then(|pixels| pixels.to_rgba().ok_or("no pixels".to_owned()))
        .unwrap();
    let channel = river_channel();
    for x in (0..width as usize).step_by(3) {
        let ago = (1.0 - (x as f32 + 0.5) / width) * channel.span;
        for (stream, (ink, other)) in channel.streams.iter().zip([(0, 2), (2, 0)]) {
            let covered = (pixels
                .as_chunks::<4>()
                .0
                .iter()
                .skip(x)
                .step_by(across as usize))
            .filter(|p| p[ink] > 60 && p[ink] > p[other].saturating_mul(2))
            .count() as f32;
            let measured = channel.measure(stream, ago) / channel.whole * high;
            assert!(
                (covered - measured).abs() <= SOFT_EDGES,
                "{} covers {covered} px at {ago:.0} s, and measured {measured:.0}",
                stream.key
            );
        }
    }
}
