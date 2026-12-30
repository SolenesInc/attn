use block2::RcBlock;
use objc2::encode::{Encode, Encoding};
use objc2::rc::{Allocated, Retained, Weak};
use objc2::runtime::{AnyClass, AnyObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, Message, class, msg_send, sel};
use objc2_core_graphics::{CGMutablePath, CGPath};
use objc2_foundation::{
    NSArray, NSError, NSNumber, NSPoint, NSRect, NSSize, NSString, NSURL, ns_string,
};
use objc2_web_kit::{WKContentWorld, WKNavigationAction, WKNavigationType, WKWebView};

use super::super::{Found, Heard, Seek};
use super::{PageClip, PageDialogs, PageView, tell};

/// `_WKFindOptions`.
const CASE_INSENSITIVE: usize = 1 << 0;
const BACKWARDS: usize = 1 << 3;
const WRAP_AROUND: usize = 1 << 4;
const SHOW_FIND_INDICATOR: usize = 1 << 6;
const SHOW_HIGHLIGHT: usize = 1 << 7;
const DETERMINE_MATCH_INDEX: usize = 1 << 9;

/// Drops the selection, so the next search starts at the top of the page, and answers whether it
/// could. WebKit counts up from the first match, so it is right about which match it is on only
/// when it starts there. The selection stays when it is in a frame from another site.
const TO_TOP: &str = r"(() => {
  let view = window;
  try {
    for (let at = view.document.activeElement; at && at.contentWindow; at = view.document.activeElement) {
      if (!at.contentWindow.document) return false;
      view = at.contentWindow;
    }
  } catch { return false; }
  view.getSelection()?.removeAllRanges();
  if (view !== window) window.focus();
  return true;
})()";
/// The current match is the page's selection, which WebKit draws in gray while attn's field has
/// the keyboard. This is the orange that Chromium marks it with.
const CURRENT_MATCH: &str =
    "::selection { background-color: #ff9632 !important; color: #000 !important; }";
const FIND_WORLD: &str = "attn-find";

/// `_WKUserStyleUserLevel`.
const USER_LEVEL: isize = 0;

const MOST_COUNTED: usize = 1000;
/// attn's corner for a control, as the find field's bar has it.
const HOLE_CORNER: f64 = 6.0;
/// Past every edge of a page, so its mask need not follow the page's size.
const FAR: f64 = 1.0e5;

#[repr(transparent)]
struct PathRef(*const CGPath);

// SAFETY: `CGPathRef` is a pointer to the opaque struct `CGPath`.
unsafe impl Encode for PathRef {
    const ENCODING: Encoding = Encoding::Pointer(&Encoding::Struct("CGPath", &[]));
}

pub(super) fn listen(web: &PageView, delegate: &PageDialogs) {
    if web.respondsToSelector(sel!(_setFindDelegate:)) {
        let _: () = unsafe { msg_send![web, _setFindDelegate: delegate] };
    }
}

pub(super) fn find(web: &PageView, query: &str, seek: Seek) {
    if !web.respondsToSelector(sel!(_findString:options:maxCount:)) {
        return;
    }
    web.ivars().sought.replace(query.to_owned());
    if seek == Seek::New {
        to_top(web);
    }
    mark_current(web);
    let toward = if seek == Seek::Previous { BACKWARDS } else { 0 };
    let options = CASE_INSENSITIVE
        | WRAP_AROUND
        | SHOW_FIND_INDICATOR
        | SHOW_HIGHLIGHT
        | DETERMINE_MATCH_INDEX
        | toward;
    let query = NSString::from_str(query);
    let _: () =
        unsafe { msg_send![web, _findString: &*query, options: options, maxCount: MOST_COUNTED] };
}

fn to_top(web: &PageView) {
    hide(web);
    let view = Weak::from_retained(&web.retain());
    let reached = RcBlock::new(move |answer: *mut AnyObject, _: *mut NSError| {
        let answer = unsafe { answer.as_ref() };
        let reached = answer
            .and_then(|answer| answer.downcast_ref::<NSNumber>())
            .is_some_and(NSNumber::as_bool);
        if let Some(view) = view.load() {
            view.ivars().knows_match.set(reached);
        }
    });
    let mtm = MainThreadMarker::from(web);
    unsafe {
        web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(TO_TOP),
            None,
            &WKContentWorld::worldWithName(&NSString::from_str(FIND_WORLD), mtm),
            Some(&reached),
        );
    }
}

fn mark_current(web: &PageView) {
    let scripts = unsafe { web.configuration().userContentController() };
    let Some(class) = AnyClass::get(c"_WKUserStyleSheet") else {
        return;
    };
    if web.ivars().current_match.borrow().is_some()
        || !scripts.respondsToSelector(sel!(_addUserStyleSheet:))
        || !scripts.respondsToSelector(sel!(_removeUserStyleSheet:))
        || class.instance_method(sel!(
            initWithSource:forWKWebView:forMainFrameOnly:includeMatchPatternStrings:excludeMatchPatternStrings:baseURL:level:contentWorld:
        )).is_none()
    {
        return;
    }
    let sheet: Retained<AnyObject> = unsafe {
        let sheet: Allocated<AnyObject> = msg_send![class, alloc];
        msg_send![
            sheet,
            initWithSource: &*NSString::from_str(CURRENT_MATCH),
            forWKWebView: web,
            forMainFrameOnly: false,
            includeMatchPatternStrings: None::<&NSArray<NSString>>,
            excludeMatchPatternStrings: None::<&NSArray<NSString>>,
            baseURL: None::<&NSURL>,
            level: USER_LEVEL,
            contentWorld: None::<&WKContentWorld>,
        ]
    };
    let _: () = unsafe { msg_send![&scripts, _addUserStyleSheet: &*sheet] };
    web.ivars().current_match.replace(Some(sheet));
}

fn unmark_current(web: &PageView) {
    if let Some(sheet) = web.ivars().current_match.take() {
        let scripts = unsafe { web.configuration().userContentController() };
        let _: () = unsafe { msg_send![&scripts, _removeUserStyleSheet: &*sheet] };
    }
}

fn hide(web: &PageView) {
    if web.respondsToSelector(sel!(_hideFindUI)) {
        let _: () = unsafe { msg_send![web, _hideFindUI] };
    }
}

pub(super) fn stop(web: &PageView) {
    web.ivars().sought.borrow_mut().clear();
    hide(web);
    unmark_current(web);
}

pub(super) fn found(web: &WKWebView, sought: &NSString, count: usize, index: isize) {
    let Some(view) = web.downcast_ref::<PageView>() else {
        return;
    };
    if *view.ivars().sought.borrow() != sought.to_string() {
        return;
    }
    let more = count > MOST_COUNTED;
    let known = view.ivars().knows_match.get() && !more;
    tell(Heard::Found {
        page: view.ivars().page.clone(),
        tab: view.ivars().id.clone(),
        found: Found {
            count: count.min(MOST_COUNTED) as u32,
            more,
            current: u32::try_from(index)
                .ok()
                .filter(|_| known)
                .map(|index| index + 1),
        },
    });
}

pub(super) fn note_navigation(web: &WKWebView, action: &WKNavigationAction) {
    let main = unsafe { action.targetFrame() }.is_some_and(|frame| unsafe { frame.isMainFrame() });
    if let Some(view) = web.downcast_ref::<PageView>().filter(|_| main) {
        let reloads = unsafe { action.navigationType() } == WKNavigationType::Reload;
        view.ivars().reloading.set(reloads);
    }
}

pub(super) fn committed(web: &WKWebView) {
    if let Some(view) = web.downcast_ref::<PageView>() {
        tell(Heard::NewDocument {
            page: view.ivars().page.clone(),
            tab: view.ivars().id.clone(),
            reload: view.ivars().reloading.take(),
        });
    }
}

pub(super) fn loaded(web: &WKWebView) {
    if let Some(view) = web.downcast_ref::<PageView>() {
        tell(Heard::DocumentLoaded {
            page: view.ivars().page.clone(),
            tab: view.ivars().id.clone(),
        });
    }
}

pub(super) fn mask(clip: &PageClip, holes: &[NSRect]) {
    let Some(layer): Option<Retained<AnyObject>> = (unsafe { msg_send![clip, layer] }) else {
        return;
    };
    let mask = (!holes.is_empty()).then(|| {
        let shape: &AnyClass = class!(CAShapeLayer);
        let mask: Retained<AnyObject> = unsafe { msg_send![shape, layer] };
        let path = CGMutablePath::new();
        let everywhere = NSRect::new(NSPoint::new(-FAR, -FAR), NSSize::new(2.0 * FAR, 2.0 * FAR));
        unsafe {
            CGMutablePath::add_rect(Some(&path), std::ptr::null(), everywhere);
            for hole in holes {
                CGMutablePath::add_rounded_rect(
                    Some(&path),
                    std::ptr::null(),
                    *hole,
                    HOLE_CORNER.min(hole.size.width / 2.0),
                    HOLE_CORNER.min(hole.size.height / 2.0),
                );
            }
            let _: () = msg_send![&*mask, setFillRule: ns_string!("even-odd")];
            let _: () = msg_send![&*mask, setPath: PathRef(&raw const **path)];
        }
        mask
    });
    let _: () = unsafe { msg_send![&*layer, setMask: mask.as_deref()] };
}
