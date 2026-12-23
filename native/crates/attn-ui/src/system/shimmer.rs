use rune::{Color, Easing, El, LoopSpec, row};

use super::{Type, width_of, words};

/// Seconds between one pass of the light and the next.
const PASS: f64 = 2.2;
const DIM: f32 = 0.5;

/// One line of `said` set as `kind`, dimmed, with a light in `ink` running through it from its
/// start to its end over and over.
pub fn shimmer_words(key: impl Into<String>, said: String, kind: Type, ink: Color) -> El {
    let line = |ink| {
        words(said.clone(), kind, ink)
            .single_line()
            .truncate()
            .min_w(0.0)
    };
    let fade = width_of(said.clone(), kind) / 2.0;
    let sweep =
        |from: f32, to: f32| LoopSpec::slide(PASS, [from, 0.0], [to, 0.0]).easing(Easing::LINEAR);
    let over = |layer: El| layer.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    let light = over(row())
        .clip_fade(fade, 0.0, fade, 0.0)
        .looping(sweep(-1.0, 1.0))
        .a11y_hidden()
        .child(over(row()).looping(sweep(1.0, -1.0)).child(line(ink)));
    row().child(
        row()
            .shrink()
            .min_w(0.0)
            .child(
                line(ink.alpha(ink.a * DIM))
                    .key(key.into())
                    .label(said.clone()),
            )
            .child(light),
    )
}
