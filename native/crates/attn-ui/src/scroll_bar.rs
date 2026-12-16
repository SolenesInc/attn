//! attn's scroll bars. A bar never overlays its content, so it shows whenever the content
//! overflows, whatever the system "Show scroll bars" setting, and takes its width from the box
//! while it does; the Markdown reader's thin bar is the system's own, and follows that setting.

use rune_kit::ScrollBarStyle;

use crate::Tokens;

/// How much width the bar of [`scroll_bar`] takes from the box it scrolls.
pub(crate) const BAR: f32 = 8.0;

pub fn scroll_bar(t: &Tokens) -> ScrollBarStyle {
    ScrollBarStyle::native(t.scrollbar_thumb, t.scrollbar_hover)
        .webkit_parts(BAR, 0.0, 0.0)
        .always_visible()
        .room()
}

/// A page's bar: the 8 point bar drawn over the page's side inset rather than in room taken
/// from it, so the page keeps its width as its content starts or stops overflowing and nothing
/// on it moves sideways when a part opens.
pub fn page_scroll_bar(t: &Tokens) -> ScrollBarStyle {
    ScrollBarStyle::native(t.scrollbar_thumb, t.scrollbar_hover)
        .webkit_parts(BAR, 0.0, 0.0)
        .always_visible()
}

pub fn dialog_scroll_bar(t: &Tokens) -> ScrollBarStyle {
    ScrollBarStyle::native(t.border, t.border_hover)
        .webkit_parts(8.0, 2.0, 0.0)
        .always_visible()
        .room()
}

pub fn asks_scroll_bar(t: &Tokens) -> ScrollBarStyle {
    ScrollBarStyle::native(t.border, t.border_hover)
        .webkit_parts(6.0, 0.0, 0.0)
        .always_visible()
        .room()
}

pub fn thin_scroll_bar(t: &Tokens) -> ScrollBarStyle {
    ScrollBarStyle::from_kit(crate::kit(t))
        .width(7.0)
        .hover_width(7.0)
}

pub fn document_scroll_bar(t: &Tokens) -> ScrollBarStyle {
    thin_scroll_bar(t)
        .thumb(t.border)
        .thumb_hover(t.border_hover)
}

/// Measured 2026-11 on macOS: regular system scroller is 8 pt at rest and 12 pt hovered.
pub fn code_scroll_bar(t: &Tokens) -> ScrollBarStyle {
    ScrollBarStyle::from_kit(crate::kit(t))
        .thumb(t.border)
        .thumb_hover(t.border_hover)
        .width(8.0)
        .hover_width(12.0)
}
