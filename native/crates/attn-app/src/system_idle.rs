//! How long since the person's last keyboard or pointer input to any app on this computer, and
//! whether its screen is locked, as the system counts them. macOS reads both with no permission;
//! X11 reads the idle time through the screen saver extension and has no lock to read.

use attn_client::{SystemPresence, SystemProbe};

pub(crate) fn probe() -> SystemProbe {
    imp::probe()
}

#[cfg(target_os = "macos")]
mod imp {
    use std::time::Duration;

    use objc2_core_foundation::{CFBoolean, CFString};
    use objc2_core_graphics::{
        CGEventSource, CGEventSourceStateID, CGEventType, CGSessionCopyCurrentDictionary,
    };

    use super::{SystemPresence, SystemProbe};

    const ANY_INPUT: CGEventType = CGEventType(u32::MAX);

    pub(super) fn probe() -> SystemProbe {
        SystemProbe::new(|| SystemPresence {
            idle: idle(),
            locked: locked(),
        })
    }

    fn idle() -> Option<Duration> {
        let seconds = CGEventSource::seconds_since_last_event_type(
            CGEventSourceStateID::CombinedSessionState,
            ANY_INPUT,
        );
        Duration::try_from_secs_f64(seconds).ok()
    }

    fn locked() -> bool {
        let Some(session) = CGSessionCopyCurrentDictionary() else {
            return false;
        };
        let key = CFString::from_static_str("CGSSessionScreenIsLocked");
        let value = unsafe { session.value((&*key as *const CFString).cast()) };
        let value = value.cast::<objc2_core_foundation::CFType>();
        unsafe { value.as_ref() }
            .and_then(|value| value.downcast_ref::<CFBoolean>())
            .is_some_and(CFBoolean::value)
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::OnceLock;
    use std::time::Duration;

    use x11rb::connection::Connection as _;
    use x11rb::protocol::screensaver::ConnectionExt as _;
    use x11rb::protocol::xproto::Window;
    use x11rb::rust_connection::RustConnection;

    use super::{SystemPresence, SystemProbe};

    pub(super) fn probe() -> SystemProbe {
        let display: OnceLock<Option<(RustConnection, Window)>> = OnceLock::new();
        SystemProbe::new(move || SystemPresence {
            idle: display.get_or_init(connect).as_ref().and_then(idle),
            locked: false,
        })
    }

    fn connect() -> Option<(RustConnection, Window)> {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        Some((connection, root))
    }

    fn idle((connection, root): &(RustConnection, Window)) -> Option<Duration> {
        let info = connection
            .screensaver_query_info(*root)
            .ok()?
            .reply()
            .ok()?;
        Some(Duration::from_millis(info.ms_since_user_input.into()))
    }
}
