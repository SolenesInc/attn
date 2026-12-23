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
