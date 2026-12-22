//! WebKit gives frames only to a web view that is not hidden, in a window macOS counts as
//! visible. For an agent's capture, a page the person cannot see moves to a window of its own
//! that they cannot see either, and that stays when attn hides or its window is minimised.

use std::cell::OnceCell;

use objc2_app_kit::{
    NSBackingStoreType, NSNormalWindowLevel, NSWindowAnimationBehavior, NSWindowCollectionBehavior,
    NSWindowOcclusionState, NSWindowOrderingMode, NSWindowStyleMask,
};

use super::*;

thread_local! {
    static STAGE: OnceCell<Retained<NSWindow>> = const { OnceCell::new() };
}

/// Where a staged page goes back to.
pub(super) struct Home {
    clip: Retained<PageClip>,
    hidden: bool,
    held_keys: bool,
    watches_occlusion: bool,
}

/// Keeps a page on the stage until dropped, unless the page went home first.
pub(super) struct Staged(Retained<PageView>);

impl Staged {
    pub(super) fn new(web: Retained<PageView>, clip: Retained<PageClip>, unoccluded: bool) -> Self {
        let tab = web.ivars();
        tab.captures.set(tab.captures.get() + 1);
        if tab.home.borrow().is_none() {
            let home = Home {
                clip,
                hidden: web.isHidden(),
                held_keys: web.holds_first_responder(),
                watches_occlusion: !unoccluded,
            };
            go_on(&web, &home);
            *tab.home.borrow_mut() = Some(home);
        }
        Staged(web)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let tab = self.0.ivars();
        tab.captures.set(tab.captures.get() - 1);
        if tab.captures.get() == 0 {
            go_home(&self.0);
        }
    }
}

fn go_on(web: &PageView, home: &Home) {
    let mtm = MainThreadMarker::from(web);
    let from = home.clip.window();
    let stage = STAGE.with(|stage| stage.get_or_init(|| window(mtm)).clone());
    if let Some(from) = &from {
        stage.setFrameOrigin(from.frame().origin);
        let size = web.frame().size;
        if (size.width < 1.0 || size.height < 1.0)
            && let Some(content) = from.contentView()
        {
            web.setFrame(content.bounds());
        }
    }
    if let Some(on) = stage.contentView() {
        HANDING.set(true);
        on.addSubview(web);
        HANDING.set(false);
    }
    watch_occlusion(web, false);
    web.setHidden(false);
    stage.orderWindow_relativeTo(NSWindowOrderingMode::Below, 0);
}

/// Puts a staged page back in its tile, as it was; nothing when the page is not staged.
pub(super) fn go_home(web: &PageView) {
    let Some(home) = web.ivars().home.take() else {
        return;
    };
    let stage = web.window();
    web.setHidden(home.hidden);
    HANDING.set(true);
    home.clip.addSubview(web);
    if home.held_keys
        && let Some(window) = home.clip.window()
        && (window.firstResponder()).is_some_and(|responder| same(&responder, &*window))
    {
        window.makeFirstResponder(Some(web));
    }
    HANDING.set(false);
    watch_occlusion(web, home.watches_occlusion);
    if let Some(stage) = stage
        && (stage.contentView()).is_some_and(|on| on.subviews().is_empty())
    {
        stage.orderOut(None);
    }
}

/// Whether WebKit gives the page frames in its tile. A page on the stage may not have settled.
pub(super) fn draws(web: &PageView, unoccluded: bool) -> bool {
    let size = web.frame().size;
    web.ivars().home.borrow().is_none()
        && size.width >= 1.0
        && size.height >= 1.0
        && !web.isHiddenOrHasHiddenAncestor()
        && web
            .window()
            .is_some_and(|window| window_draws(&window, unoccluded))
}

pub(super) fn window_draws(window: &NSWindow, unoccluded: bool) -> bool {
    window.isVisible()
        && (unoccluded
            || window
                .occlusionState()
                .contains(NSWindowOcclusionState::Visible))
}

pub(super) fn watch_occlusion(web: &WKWebView, watch: bool) {
    if web.respondsToSelector(objc2::sel!(_setWindowOcclusionDetectionEnabled:)) {
        let _: () = unsafe { msg_send![web, _setWindowOcclusionDetectionEnabled: watch] };
    }
}

fn window(mtm: MainThreadMarker) -> Retained<NSWindow> {
    let dot = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
    let window = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            dot,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window
    };
    window.setCanHide(false);
    window.setLevel(NSNormalWindowLevel - 1);
    window.setAnimationBehavior(NSWindowAnimationBehavior::None);
    window.setAlphaValue(0.0);
    window.setIgnoresMouseEvents(true);
    window.setExcludedFromWindowsMenu(true);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window
}
