use attn_rt::bus::Event;
use serde_json::json;

use crate::daemon::facts::QUICK_CAPTURE_READ;

/// Tells the app that whoever a capture was sent to has read it.
pub fn quick_capture_read(profile: &str, capture: &str, read_at: &str) -> Event {
    let read = json!({"profile_id": profile, "read_at": read_at});
    Event::with_payload(QUICK_CAPTURE_READ, capture, &read)
}
