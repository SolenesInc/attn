use rune::{Color, Cycle, El, LoopSpec, row};

use super::{Type, words};

/// Seconds between one pass of the light and the next.
const PASS: f32 = 2.2;
const FPS: f32 = 30.0;
const DIM: f32 = 0.5;
const STRIPS: usize = 24;
/// Rune steps a cycle without painting the window again only while each stop is over 0.001.
const LIT: f32 = 0.002;
const VEIL: [(f32, f32); 4] = [(0.0, LIT), (0.25, 1.0), (0.75, 1.0), (1.0, LIT)];

/// One line of `said` set as `kind` in `ink`, with a light running through it from its start to
/// its end over and over. Strips of `behind`, the fill it stands on, dim what the light is not on,
/// and go while its hover group is hovered, as the fill they match does.
pub fn shimmer_words(
    key: impl Into<String>,
    said: String,
    kind: Type,
    ink: Color,
    behind: Color,
) -> El {
    let veil = behind.alpha(behind.a * DIM);
    let strip = |k: usize| {
        let along = (k as f32 + 0.5) / STRIPS as f32;
        row()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .fill(veil)
            .a11y_hidden()
            .looping(LoopSpec::cycle(Cycle {
                period: PASS,
                phase: (along + 0.5) / 2.0,
                stops: &VEIL,
                still: 1.0,
                fps: FPS,
            }))
    };
    row().child(
        row()
            .shrink()
            .min_w(0.0)
            .child(
                words(said.clone(), kind, ink)
                    .single_line()
                    .truncate()
                    .min_w(0.0)
                    .key(key.into())
                    .label(said),
            )
            .child(
                row()
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .group_opacity(1.0, 0.0)
                    .children((0..STRIPS).map(strip)),
            ),
    )
}
