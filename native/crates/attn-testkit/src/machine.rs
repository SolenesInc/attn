//! The machine a wire test runs on, the same everywhere: a Mac unless `RUNE_PLATFORM=linux`
//! asks for Linux, measuring text with the repository's fonts and no installed one. attn reads
//! the platform once per process, so the daemon and the world settle it first, and a test asks
//! [`platform`], never `KeyPlatform::current()` straight.

use rune::KeyPlatform;

/// IBM Plex Mono, named as the first family attn asks for: with no system font, Rune gives
/// `ui-monospace` the proportional sans face, and every column would measure by it.
const MONO: &[u8] = include_bytes!("../fonts/IBMPlexMono-as-Iosevka.ttf");

pub(crate) fn settle() {
    static SETTLED: std::sync::Once = std::sync::Once::new();
    SETTLED.call_once(|| {
        attn_ui::act_as(match std::env::var("RUNE_PLATFORM").as_deref() {
            Ok("linux") => KeyPlatform::Linux,
            _ => KeyPlatform::Mac,
        });
        rune::text::set_system_fonts(false);
        rune::text::add_static_font(MONO);
    });
}

/// The platform the test acts as.
pub fn platform() -> KeyPlatform {
    settle();
    attn_ui::platform()
}

/// Whether the test acts as a Mac.
pub fn mac() -> bool {
    platform() == KeyPlatform::Mac
}

/// Where a Mac's window has its traffic lights end, in points from the window's left edge.
const TRAFFIC_LIGHTS_END: f32 = 74.0;

/// Gives a window that has no screen the controls this machine's windows have over their title
/// bar: a Mac's traffic lights, and nothing on Linux, whose window manager frames it.
pub(crate) fn frame_window<S: 'static>(runtime: &mut rune::Runtime<S>) {
    if mac() {
        let mut insets = runtime.chrome_insets();
        insets.leading = TRAFFIC_LIGHTS_END;
        runtime.set_chrome_insets(insets);
    }
}
