//! A GIF held as its file's bytes and decoded a frame at a time. Every `stride` frames decoded,
//! the canvas is kept, so showing a frame behind the furthest decoded one decodes at most
//! `stride` frames, and the kept canvases stay within [`HELD`]. A frame past it decodes every
//! frame on the way: 127 ms for all 809 frames of a 1208x720 recording (seed s-c0sh66,
//! c3-linux-measurements.md).

use std::io::Cursor;
use std::sync::Arc;

use gif::{ColorOutput, DecodeOptions, Decoder, DisposalMethod};

/// Bytes the kept canvases of one clip may hold. A 1208x720 GIF of 809 frames, kept every 64
/// frames, held 47 MiB and stepped back in 1 ms on average, 12 ms at worst (seed s-7qqgjf,
/// c2-app-measurements.md, section 3).
const HELD: usize = 48 << 20;

/// How a frame leaves the canvas for the frame after it.
#[derive(Clone)]
struct Leaving {
    dispose: DisposalMethod,
    rect: [usize; 4],
    before: Option<Vec<u8>>,
}

struct Kept {
    canvas: Vec<u8>,
    leaving: Option<Leaving>,
}

pub(crate) struct Reel {
    bytes: Arc<[u8]>,
    size: [u32; 2],
    /// Seconds from the start of a play to the end of each frame.
    ends: Vec<f64>,
    stride: usize,
    decoder: Decoder<Cursor<Arc<[u8]>>>,
    /// The frames the decoder has read the headers of.
    read: usize,
    canvas: Vec<u8>,
    shown: Option<usize>,
    leaving: Option<Leaving>,
    kept: Vec<Option<Kept>>,
    indexed: Vec<u8>,
}

fn decoder(bytes: &Arc<[u8]>) -> Option<Decoder<Cursor<Arc<[u8]>>>> {
    let mut options = DecodeOptions::new();
    options.set_color_output(ColorOutput::Indexed);
    options.read_info(Cursor::new(bytes.clone())).ok()
}

/// How long a frame shows, as browsers play it: a delay of 10 ms or less plays as 100 ms.
fn seconds(delay_cs: u16) -> f64 {
    if delay_cs <= 1 {
        0.1
    } else {
        f64::from(delay_cs) / 100.0
    }
}

impl Reel {
    /// The GIF in `bytes`, or `None` when they hold no GIF of two frames or more.
    pub(crate) fn open(bytes: Arc<[u8]>) -> Option<Reel> {
        Reel::holding(bytes, HELD)
    }

    /// As `open`, its kept canvases within `held` bytes.
    fn holding(bytes: Arc<[u8]>, held: usize) -> Option<Reel> {
        if !bytes.starts_with(b"GIF8") {
            return None;
        }
        let mut scan = decoder(&bytes)?;
        let mut ends = Vec::new();
        let mut elapsed = 0.0;
        while let Ok(Some(frame)) = scan.next_frame_info() {
            elapsed += seconds(frame.delay);
            ends.push(elapsed);
        }
        if ends.len() < 2 {
            return None;
        }
        let decoder = decoder(&bytes)?;
        let size = [u32::from(decoder.width()), u32::from(decoder.height())];
        let canvas = size[0] as usize * size[1] as usize * 4;
        if canvas > held {
            return None;
        }
        let canvas = vec![0; canvas];
        let stride = (canvas.len() * ends.len()).div_ceil(held).max(1);
        let kept = (0..ends.len().div_ceil(stride)).map(|_| None).collect();
        Some(Reel {
            bytes,
            size,
            ends,
            stride,
            decoder,
            read: 0,
            canvas,
            shown: None,
            leaving: None,
            kept,
            indexed: Vec::new(),
        })
    }

    pub(crate) fn size(&self) -> [u32; 2] {
        self.size
    }

    pub(crate) fn frames(&self) -> usize {
        self.ends.len()
    }

    pub(crate) fn duration(&self) -> f64 {
        self.ends[self.ends.len() - 1]
    }

    /// The frame showing `time` seconds into a play that loops.
    pub(crate) fn frame_at(&self, time: f64) -> usize {
        let within = time.rem_euclid(self.duration());
        self.ends
            .partition_point(|end| *end <= within)
            .min(self.frames() - 1)
    }

    /// When `frame` starts, in seconds from the start of a play.
    pub(crate) fn starts(&self, frame: usize) -> f64 {
        frame.checked_sub(1).map_or(0.0, |before| self.ends[before])
    }

    /// Seconds from `time` to the next frame's start.
    pub(crate) fn until_next(&self, time: f64) -> f64 {
        let within = time.rem_euclid(self.duration());
        self.ends[self.frame_at(time)] - within
    }

    /// The canvas, straight-alpha RGBA, showing `frame`: decoded on from the frame shown when
    /// that is on the way, else from the nearest kept canvas before it.
    pub(crate) fn show(&mut self, frame: usize) -> &[u8] {
        let frame = frame.min(self.frames() - 1);
        let nearest = (0..=frame / self.stride)
            .rev()
            .find(|slot| self.kept[*slot].is_some())
            .map(|slot| slot * self.stride);
        let on_the_way = self
            .shown
            .is_some_and(|shown| shown <= frame && nearest.is_none_or(|kept| shown >= kept));
        if !on_the_way {
            self.restart(nearest);
        }
        while self.shown.is_none_or(|shown| shown < frame) {
            if !self.advance() {
                break;
            }
        }
        &self.canvas
    }

    fn restart(&mut self, from: Option<usize>) {
        let Some(decoder) = decoder(&self.bytes) else {
            return;
        };
        self.decoder = decoder;
        self.read = 0;
        self.canvas.fill(0);
        self.leaving = None;
        self.shown = None;
        let Some(frame) = from else {
            return;
        };
        let kept = self.kept[frame / self.stride]
            .as_ref()
            .expect("a kept canvas");
        self.canvas.copy_from_slice(&kept.canvas);
        self.leaving = kept.leaving.clone();
        while self.read <= frame && matches!(self.decoder.next_frame_info(), Ok(Some(_))) {
            self.read += 1;
        }
        self.shown = Some(frame);
    }

    fn advance(&mut self) -> bool {
        let Ok(Some(info)) = self.decoder.next_frame_info() else {
            return false;
        };
        let rect = [info.left, info.top, info.width, info.height].map(usize::from);
        let (dispose, transparent) = (info.dispose, info.transparent);
        let palette = info.palette.clone();
        self.read += 1;
        let [width, height] = self.size.map(|side| side as usize);
        if let Some(leaving) = self.leaving.take() {
            match leaving.dispose {
                DisposalMethod::Background => {
                    let [x, y, w, h] = leaving.rect;
                    let (x0, x1) = (x.min(width), (x + w).min(width));
                    for row in y.min(height)..(y + h).min(height) {
                        self.canvas[(row * width + x0) * 4..(row * width + x1) * 4].fill(0);
                    }
                }
                DisposalMethod::Previous => {
                    if let Some(before) = leaving.before {
                        self.canvas = before;
                    }
                }
                _ => {}
            }
        }
        let before = (dispose == DisposalMethod::Previous).then(|| self.canvas.clone());
        self.indexed.resize(self.decoder.buffer_size(), 0);
        if self.decoder.read_into_buffer(&mut self.indexed).is_err() {
            return false;
        }
        let palette = palette
            .or_else(|| self.decoder.global_palette().map(<[u8]>::to_vec))
            .unwrap_or_default();
        let [x, y, w, h] = rect;
        for row in 0..h.min(height.saturating_sub(y)) {
            let line = &self.indexed[row * w..(row + 1) * w];
            for (column, index) in line.iter().enumerate().take(width.saturating_sub(x)) {
                if Some(*index) == transparent {
                    continue;
                }
                let color = usize::from(*index) * 3;
                if let Some(rgb) = palette.get(color..color + 3) {
                    let pixel = ((y + row) * width + x + column) * 4;
                    self.canvas[pixel..pixel + 3].copy_from_slice(rgb);
                    self.canvas[pixel + 3] = 255;
                }
            }
        }
        self.leaving = Some(Leaving {
            dispose,
            rect,
            before,
        });
        let frame = self.shown.map_or(0, |shown| shown + 1);
        self.shown = Some(frame);
        let slot = frame / self.stride;
        if frame.is_multiple_of(self.stride) && self.kept[slot].is_none() {
            self.kept[slot] = Some(Kept {
                canvas: self.canvas.clone(),
                leaving: self.leaving.clone(),
            });
        }
        true
    }
}

#[cfg(test)]
#[path = "reel_tests.rs"]
mod tests;
