use std::os::raw::c_int;

use cef::*;
use objc2_app_kit::NSEvent;
use serde_json::json;

use super::super::mac::key_event;
use super::super::{Found, Seek, finds};
use super::agent::{self, Tools};
use super::pages::Owner;

/// Scrolls the page to the match at `at`. CEF 158's `find` does not
/// (https://github.com/chromiumembedded/cef/issues/4372). CEF 159 does, and needs none of this.
const SHOW_MATCH: &str = include_str!("find.js");

/// Searches the page. Chromium starts over by itself when `query` changes, and CEF's `find_next`
/// says whether to go to a match at all.
pub(super) fn find(browser: &Browser, query: &str, seek: Seek) {
    if let Some(host) = browser.host() {
        host.find(
            Some(&CefString::from(query)),
            c_int::from(seek != Seek::Previous),
            0,
            1,
        );
    }
}

pub(super) fn show(tools: &Tools, browser: &Browser, query: &str, at: &Rect, zoom: f64) {
    let css = |points: c_int| f64::from(points) / zoom;
    let at = json!([query, css(at.x), css(at.y), css(at.width), css(at.height)]);
    agent::evaluate(
        tools,
        browser,
        format!("({SHOW_MATCH})(...{at})"),
        false,
        |_| {},
    );
}

pub(super) fn stop(browser: &Browser) {
    if let Some(host) = browser.host() {
        host.stop_finding(0);
    }
}

pub(super) fn reloads(transition: &TransitionType) -> bool {
    let source = TransitionType::SOURCE_MASK.get_raw();
    transition.get_raw() & source == TransitionType::RELOAD.get_raw()
}

/// Whether attn takes the find key the page was offered and left. An agent's key stays with the
/// page it drives.
pub(super) fn left_by_page(browser: &Browser, owner: &Owner, event: &NSEvent) -> bool {
    let taken = key_event(event).is_some_and(|key| finds(&key))
        && owner.holds_keys()
        && !agent::acts_on(browser);
    if taken {
        owner.leaves_find_key();
    }
    taken
}

pub(super) fn handler(owner: Owner) -> FindHandler {
    TabFind::new(owner)
}

handler! { wrap_find_handler!
    struct TabFind {
        owner: Owner,
    }

    impl FindHandler {
        fn on_find_result(
            &self,
            _browser: Option<&mut Browser>,
            _identifier: c_int,
            count: c_int,
            selection_rect: Option<&Rect>,
            active_match_ordinal: c_int,
            final_update: c_int,
        ) {
            if let (Ok(count), Ok(current)) = (count.try_into(), u32::try_from(active_match_ordinal)) {
                self.owner.found(Found {
                    count,
                    more: false,
                    current: (current > 0).then_some(current),
                });
                if let Some(at) = selection_rect.filter(|_| final_update == 1 && current > 0) {
                    self.owner.show_match(at);
                }
            }
        }
    }
}
