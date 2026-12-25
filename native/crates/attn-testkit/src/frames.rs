use attn_app::State;
use rune::Runtime;
use rune::render::{Instance, Kind};

/// Wakes `rt` as the app wakes its window, and tells whether a frame follows. A window at rest
/// polls first, and draws only when the poll changed the view or asked for the next frame.
pub(crate) fn woken<S: 'static>(rt: &mut Runtime<S>) -> bool {
    let draws = rt.resting_wake();
    if let Some(draws) = draws {
        rt.resting_wake_frame(draws);
    }
    draws.unwrap_or(true)
}

/// Whether `rt` has work only another frame does: input it took, a view out of date, or a
/// module screen's items, of which a frame places what fits in a few milliseconds, so a busy
/// machine takes more frames. A timer that is due wakes `rt` first.
pub(crate) fn owed(rt: &mut Runtime<State>) -> bool {
    rt.has_pending_input()
        || rt.needs_commit()
        || rt.state.module_screens_placing()
        || (rt.core().has_immediate_wake_pending() && woken(rt))
}

/// The pictures a window asked its GPU for. As a GPU does, it hands each over at the first frame
/// the window draws after the one it was taken of, and a window that draws none gets none.
#[derive(Default)]
pub(crate) struct Readbacks(Vec<(u64, Result<rune::Pixels, String>)>);

impl Readbacks {
    pub(crate) fn of<S: 'static>(rt: &mut Runtime<S>) -> Readbacks {
        rt.core_mut().set_subtree_capture_hosted(true);
        Readbacks::default()
    }

    /// [`draw`] with the pictures taken of earlier frames handed over first.
    pub(crate) fn draw<S: 'static>(&mut self, rt: &mut Runtime<S>, dt: f64) -> bool {
        rt.core_mut().resolve_subtree_captures(self.0.drain(..));
        let awake = draw(rt, dt);
        for (id, key, _) in rt.core_mut().take_subtree_captures() {
            self.0.push((id, rt.capture_subtree_pixels(&key)));
        }
        awake
    }
}

/// Draws a frame of `rt`, `dt` seconds on, as a window does, and fails the test when a backdrop
/// blur in it blurs only the layer it sits in: an ancestor that fades or draws as one layer
/// leaves it no window to blur, so the person sees a dim backdrop with no blur until the layer
/// goes.
pub(crate) fn draw<S: 'static>(rt: &mut Runtime<S>, dt: f64) -> bool {
    let awake = rt.frame(dt);
    let layered = layered_backdrop_blurs(rt);
    assert!(
        layered.is_empty(),
        "a backdrop blur sits inside a layer or under a fading ancestor, so it blurs nothing behind it: {layered:?}. Draw the blurred element as a layer of its own, as attn_ui::Dialog draws its backdrop"
    );
    awake
}

/// The places, as `[x, y, width, height]` in device pixels, of the backdrop blurs the last
/// frame drew inside a layer, and in points of those under an ancestor that fades.
fn layered_backdrop_blurs<S: 'static>(rt: &Runtime<S>) -> Vec<[f32; 4]> {
    let mut layers = 0usize;
    let mut found: Vec<[f32; 4]> = Vec::new();
    for instance in rt.instances() {
        match instance.kind() {
            Some(Kind::Layer) => layers += 1,
            Some(Kind::LayerEnd) => layers = layers.saturating_sub(1),
            Some(Kind::BackdropBlur) if layers > 0 => found.push(instance.rect),
            _ => {}
        }
    }
    if !rt
        .instances()
        .iter()
        .any(|i| i.kind() == Some(Kind::BackdropBlur))
    {
        return found;
    }
    let elements = rt.elements();
    let under_a_fade = |e: &&rune::ElementInfo| {
        e.backdrop_blur > 0.0
            && e.parent.is_some_and(|p| {
                let parent = &elements[p];
                parent.opacity * parent.layer_opacity < 1.0
            })
    };
    found.extend(elements.iter().filter(under_a_fade).map(|e| e.rect));
    found
}

/// What the last frame of `rt` drew, in device pixels of the window: Rune keeps the parts of a
/// scrolled area where they stand in its content.
pub fn drawn<S: 'static>(rt: &Runtime<S>) -> Vec<Instance> {
    (rt.instances().iter())
        .map(|instance| {
            let mut placed = *instance;
            if let Some(area) = rt.spatial_nodes().get(usize::from(instance.spatial_id())) {
                placed.rect[0] += area.offset[0];
                placed.rect[1] += area.offset[1];
            }
            placed
        })
        .collect()
}
