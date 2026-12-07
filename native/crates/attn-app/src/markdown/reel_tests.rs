use std::sync::Arc;

use gif::{DisposalMethod, Encoder, Frame, Repeat};

use super::Reel;

/// GIF delays in hundredths and how long a browser shows each, in seconds.
const BROWSER: [(u16, f64); 6] = [
    (0, 0.1),
    (1, 0.1),
    (2, 0.02),
    (7, 0.07),
    (10, 0.1),
    (250, 2.5),
];

/// A small, seeded generator, so a failing case can be run again.
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// A GIF of `frames` frames on a `width` x `height` canvas, each a random rectangle with a
/// random way of leaving, some with their own palette and some with a transparent colour.
fn clip(draw: &mut Draw, width: u16, height: u16, frames: usize) -> Vec<u8> {
    let palette: Vec<u8> = (0..16 * 3).map(|_| draw.below(256) as u8).collect();
    let mut bytes = Vec::new();
    {
        let mut encoder = Encoder::new(&mut bytes, width, height, &palette).unwrap();
        encoder.set_repeat(Repeat::Infinite).unwrap();
        for index in 0..frames {
            let (w, h) = if index == 0 {
                (width, height)
            } else {
                (
                    1 + draw.below(width as usize) as u16,
                    1 + draw.below(height as usize) as u16,
                )
            };
            let left = draw.below((width - w) as usize + 1) as u16;
            let top = draw.below((height - h) as usize + 1) as u16;
            let mut frame = Frame {
                left,
                top,
                width: w,
                height: h,
                delay: BROWSER[draw.below(BROWSER.len())].0,
                dispose: [
                    DisposalMethod::Any,
                    DisposalMethod::Keep,
                    DisposalMethod::Background,
                    DisposalMethod::Previous,
                ][draw.below(4)],
                transparent: (draw.below(3) == 0).then_some(draw.below(16) as u8),
                buffer: (0..usize::from(w) * usize::from(h))
                    .map(|_| draw.below(16) as u8)
                    .collect::<Vec<u8>>()
                    .into(),
                ..Frame::default()
            };
            if draw.below(4) == 0 {
                frame.palette = Some((0..16 * 3).map(|_| draw.below(256) as u8).collect());
            }
            encoder.write_frame(&frame).unwrap();
        }
    }
    bytes
}

/// Every frame of `bytes` as a browser composes it, through the `image` crate's decoder.
fn composed(bytes: &[u8]) -> Vec<Vec<u8>> {
    use image::AnimationDecoder;
    image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
        .unwrap()
        .into_frames()
        .map(|frame| frame.unwrap().into_buffer().into_raw())
        .collect()
}

fn delays(bytes: &[u8]) -> Vec<u16> {
    let mut decoder = gif::DecodeOptions::new()
        .read_info(std::io::Cursor::new(bytes))
        .unwrap();
    let mut delays = Vec::new();
    while let Ok(Some(frame)) = decoder.next_frame_info() {
        delays.push(frame.delay);
    }
    delays
}

#[test]
fn any_frame_shown_in_any_order_is_the_frame_a_play_from_the_start_composes() {
    for seed in 1..=60u64 {
        let mut draw = Draw(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let (width, height) = (4 + draw.below(28) as u16, 4 + draw.below(28) as u16);
        let frames = 2 + draw.below(40);
        let bytes = clip(&mut draw, width, height, frames);
        let expected = composed(&bytes);
        let seconds: Vec<f64> = delays(&bytes)
            .into_iter()
            .map(|delay| BROWSER.iter().find(|(d, _)| *d == delay).unwrap().1)
            .collect();
        let canvas = usize::from(width) * usize::from(height) * 4;
        let mut reel = Reel::holding(Arc::from(bytes), canvas * (1 + draw.below(8))).unwrap();
        assert_eq!(reel.frames(), frames);
        assert!(
            (reel.duration() - seconds.iter().sum::<f64>()).abs() < 1e-9,
            "seed {seed}"
        );
        for (frame, shows) in seconds.iter().enumerate() {
            let middle = reel.starts(frame) + shows / 2.0;
            assert_eq!(reel.frame_at(middle), frame, "seed {seed}");
            assert_eq!(
                reel.frame_at(reel.duration() + middle),
                frame,
                "seed {seed}: the play loops"
            );
        }
        for step in 0..3 * frames {
            let frame = draw.below(frames);
            assert!(
                reel.show(frame) == expected[frame].as_slice(),
                "seed {seed}, step {step}: frame {frame} of {frames} on {width}x{height}"
            );
        }
    }
}

#[test]
fn a_canvas_larger_than_the_reel_may_hold_is_no_reel() {
    let mut draw = Draw(3);
    assert!(
        Reel::holding(Arc::from(clip(&mut draw, 8, 8, 2)), 8 * 8 * 4 - 1).is_none(),
        "a canvas larger than the reel may hold"
    );
}
