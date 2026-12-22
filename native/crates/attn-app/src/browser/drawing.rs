//! A page the person cannot see gets no frames, so whatever needs frames stays where it was: a
//! viewer that fades in is in the page, and its text reads back, but no picture shows it. An
//! agent's capture of such a page first lets it draw, unseen, until it settles.

/// The verbs that picture the page.
pub(super) fn captures(action: &str) -> bool {
    matches!(action, "screenshot" | "element_screenshot" | "print_page")
}

/// Two frames, so a page shown for a verb has drawn before the verb.
pub(super) const TWO_FRAMES: &str =
    "new Promise(drew => requestAnimationFrame(() => requestAnimationFrame(() => drew(true))))";

/// Settles once the page has drawn for 0.5 s, which outlasts a fade its script runs, and its CSS
/// transitions and finite animations have ended, or have run for 2 s.
pub(super) const SETTLED: &str = "(async () => {
    const frame = () => new Promise(drew => requestAnimationFrame(drew));
    const moving = () => document.getAnimations().some(animation => animation.playState === 'running'
        && Number.isFinite(animation.effect?.getComputedTiming().endTime));
    const began = performance.now();
    const drawnFor = () => performance.now() - began;
    do await frame(); while (drawnFor() < 500 || (drawnFor() < 2000 && moving()));
    return true;
})()";

/// How long a page may take over [`TWO_FRAMES`], and then over [`SETTLED`]. A Chromium page never
/// on screen drew two frames, and its screenshot, in 0.37 s; one in a window macOS hides, in
/// 1.0 s, because Chromium waits 1 s before it draws there.
pub(super) const DRAW_WITHIN_SECONDS: f64 = 3.0;

pub(super) const NOT_DRAWN: &str =
    "the page drew no frame within 3 s: its script keeps it too busy to draw or take input";
