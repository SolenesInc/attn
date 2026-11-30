//! The machine a wire test runs on, the same everywhere: a Mac unless `RUNE_PLATFORM=linux`
//! asks for Linux, measuring text with the repository's fonts and no installed one. Rune reads
//! the platform once per process, so the daemon, the world and [`key_event`](crate::key_event)
//! settle it first, and a test asks [`platform`], never `KeyPlatform::current()` straight.

use rune::KeyPlatform;

const MONO: &[u8] = include_bytes!("../fonts/IBMPlexMono-Regular.ttf");

pub(crate) fn settle() {
    KeyPlatform::set_default(KeyPlatform::Mac);
    rune::text::without_system_fonts(MONO);
}

/// The platform the test acts as.
pub fn platform() -> KeyPlatform {
    settle();
    KeyPlatform::current()
}

/// Whether the test acts as a Mac.
pub fn mac() -> bool {
    platform() == KeyPlatform::Mac
}
