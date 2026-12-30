//! attn's text fields: Rune's editor with a key of its own, in the box the kit's fields draw.
#![expect(
    clippy::disallowed_methods,
    reason = "attn's text fields: their box, padding and type are what the kit's fields draw"
)]

use std::cell::Cell;
use std::rc::Rc;

use rune::{
    ClipboardContent, Color, Drag, El, Key, KeyEvent, KeyPlatform, Mods, Phase, Span, TextEdit,
    TextStyle, Tx, col, el, row,
};
use rune_kit::headless::{self, EditActs};
use rune_kit::{FieldMetrics, Kit, TextAreaMetrics};

use super::LongText;

/// How wide a field is that neither says its width nor fills its column.
const DEFAULT_WIDTH: f32 = 280.0;
/// How short an area stands that says nothing about its height.
const LEAST_AREA: f32 = 80.0;

fn field_metrics(k: &Kit) -> FieldMetrics {
    k.metrics.field.unwrap_or_else(|| FieldMetrics::kit(k))
}

macro_rules! editor_builders {
    () => {
        /// The key of the editor inside: what `Tx::focused` reports while it has focus and what
        /// `Tx::focus` takes.
        pub fn key(mut self, key: impl Into<String>) -> Self {
            self.editor.key = key.into();
            self
        }

        /// What assistive technology calls it; its placeholder names it otherwise.
        pub fn label(mut self, label: impl Into<String>) -> Self {
            self.editor.label = Some(label.into());
            self
        }

        pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
            self.editor.placeholder = placeholder.into();
            self
        }

        /// `None` fills its column.
        pub fn width(mut self, width: Option<f32>) -> Self {
            self.editor.width = width;
            self
        }

        pub fn disabled(mut self, disabled: bool) -> Self {
            self.editor.disabled = disabled;
            self
        }

        /// Leaves the dimming of an unavailable field to the box round it.
        pub(crate) fn dimmed_by_its_box(mut self) -> Self {
            self.editor.dims = false;
            self
        }

        pub fn invalid(mut self, invalid: bool) -> Self {
            self.editor.invalid = invalid;
            self
        }

        pub fn spellcheck(mut self, on: bool) -> Self {
            self.editor.edits.visual(move |e| e.spellcheck(on));
            self
        }

        pub fn on_edit<S: 'static>(
            mut self,
            edit: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + 'static,
        ) -> Self {
            self.editor.edits.edit(edit);
            self.editor.after_keys = Some(Box::new(|e| e.chain_on_input_key(submits::<S>)));
            self
        }

        /// [`Self::on_edit`] for text that can be gone before the field is: a press outside drops
        /// the text, and then takes the focus from the field that still shows it.
        pub fn on_edit_opt<S: 'static>(
            mut self,
            edit: impl for<'a> Fn(&'a mut S) -> Option<&'a mut TextEdit> + 'static,
        ) -> Self {
            self.editor.edits.edit_opt(edit);
            self.editor.after_keys = Some(Box::new(|e| e.chain_on_input_key(submits::<S>)));
            self
        }

        pub fn on_change<S: 'static>(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
            self.editor.edits.change(f);
            self
        }

        pub fn on_submit<S: 'static>(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
            self.editor.edits.submit(f);
            self
        }

        pub fn on_key<S: 'static>(
            mut self,
            f: impl Fn(&mut S, &KeyEvent, &mut Tx) -> bool + 'static,
        ) -> Self {
            self.editor.edits.key(f);
            self
        }

        pub fn on_input_paste<S: 'static>(
            mut self,
            f: impl Fn(&mut S, &ClipboardContent, &mut Tx) -> bool + 'static,
        ) -> Self {
            self.editor.edits.paste(f);
            self
        }

        pub fn on_focus_change<S: 'static>(
            mut self,
            f: impl Fn(&mut S, bool, &mut Tx) + 'static,
        ) -> Self {
            self.editor
                .edits
                .handler(move |e| e.chain_on_focus_change(f));
            self
        }

        /// Runs as the person leaves the field: focus moves on, the window goes inactive, or the
        /// view stops drawing the field while it has focus.
        pub fn on_blur<S: 'static>(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
            self.editor.leave_with(f);
            self
        }
    };
}

/// A text field of one line.
pub struct TextInput {
    editor: Editor,
    height: Option<f32>,
    trailing: Option<El>,
    secure: bool,
    active: Option<String>,
}

/// A text field of several lines, where Return adds a line.
pub struct TextArea {
    editor: Editor,
    padding: Option<(f32, f32)>,
    rows: usize,
    grow: Option<(usize, usize)>,
    min_height: Option<f32>,
    max_height: Option<f32>,
    resize: Option<Resize>,
}

struct Resize {
    dragged: Option<f32>,
    drag: Box<dyn FnOnce(El, Option<f32>, f32) -> El>,
}

struct Editor {
    input: El,
    key: String,
    focused: bool,
    style: Option<TextStyle>,
    label: Option<String>,
    placeholder: String,
    placeholder_ink: Option<Color>,
    width: Option<f32>,
    plain: bool,
    disabled: bool,
    dims: bool,
    invalid: bool,
    read_only: bool,
    edits: EditActs,
    after_keys: Option<Box<dyn FnOnce(El) -> El>>,
}

/// ⌘Return and ⌃Return both submit a field of several lines on every platform, whatever else is
/// held, once the field's own keys passed on them: one that Rune ignores is sent as the one it takes.
fn submits<S>(_: &mut S, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let submit = Mods {
        cmd: true,
        ctrl: tx.key_platform() != KeyPlatform::Mac,
        ..Mods::default()
    };
    if ev.key != Key::Enter || !(ev.mods.cmd || ev.mods.ctrl) || ev.mods == submit {
        return false;
    }
    if !tx.key_repeat() {
        tx.send_key(KeyEvent {
            key: Key::Enter,
            mods: submit,
        });
    }
    true
}

impl Editor {
    fn new(edit: &TextEdit) -> Editor {
        Editor {
            input: rune::text_input(edit, TextStyle::new(13.0, 400.0)),
            key: "input".into(),
            focused: edit.focused,
            style: None,
            label: None,
            placeholder: String::new(),
            placeholder_ink: None,
            width: Some(DEFAULT_WIDTH),
            plain: false,
            disabled: false,
            dims: true,
            invalid: false,
            read_only: false,
            edits: EditActs::default(),
            after_keys: None,
        }
    }

    /// Rune says a field lost focus when focus moves or the window goes inactive, and that focus
    /// changed when focus moves or the field is gone. When focus moves it says both, in that
    /// order. `f` runs once for each way out.
    fn leave_with<S: 'static>(&mut self, f: impl Fn(&mut S, &mut Tx) + 'static) {
        let left = Rc::new(f);
        let told = Rc::new(Cell::new(false));
        let (lost, already) = (left.clone(), told.clone());
        self.edits.blur(move |state: &mut S, tx: &mut Tx| {
            told.set(true);
            lost(state, tx);
        });
        self.edits.handler(move |e| {
            e.chain_on_focus_change(move |state: &mut S, focused, tx: &mut Tx| {
                if !already.take() && !focused {
                    left(state, tx);
                }
            })
        });
    }

    fn inks(&self, k: &Kit) -> (Color, Color) {
        if self.invalid && !self.disabled && (k.invalid_text || self.plain) {
            return (k.c.danger.fg, k.c.danger.fg);
        }
        (
            k.c.text_base,
            self.placeholder_ink.unwrap_or(k.c.text_faint),
        )
    }

    fn field(
        &mut self,
        k: &Kit,
        style: TextStyle,
        shape: impl FnOnce(El) -> El,
    ) -> headless::TextField {
        let (ink, hint) = self.inks(k);
        let input = std::mem::replace(&mut self.input, el())
            .font(style)
            .key(std::mem::take(&mut self.key))
            .color(ink)
            .placeholder(self.placeholder.clone(), hint)
            .caret(ink, k.selection());
        headless::TextField::wrap(shape(input))
            .label_opt(self.label.take())
            .placeholder_text(std::mem::take(&mut self.placeholder))
            .disabled(self.disabled)
            .invalid(self.invalid)
            .read_only(self.read_only)
            .with_edits(std::mem::take(&mut self.edits))
    }

    /// `e` as wide as the field says, in the kit's field box unless it is plain.
    fn boxed(&self, k: &Kit, e: El) -> El {
        let e = match self.width {
            Some(width) => e.w(width),
            None => e.w_full(),
        };
        let e = k.disabled_dim(e, self.disabled && self.dims);
        if self.plain {
            return e;
        }
        let stands = match (self.disabled, self.invalid, self.focused) {
            (true, ..) => Stands::Disabled,
            (false, true, _) => Stands::Invalid,
            (false, false, true) => Stands::Focused,
            (false, false, false) => Stands::Ready,
        };
        kit_box(k, e, stands)
    }
}

pub(super) enum Stands {
    Ready,
    Focused,
    Invalid,
    Disabled,
}

/// `e` in the kit's field box.
pub(super) fn kit_box(k: &Kit, e: El, stands: Stands) -> El {
    let m = field_metrics(k);
    let e = k.hover_surface(
        e.radius(m.radius).token_motion(k.motion.control),
        k.c.bg_base,
        k.c.hover,
        false,
        matches!(stands, Stands::Ready),
    );
    match stands {
        Stands::Invalid => e.outline(m.focus_width, m.focus_offset, k.c.danger.fg),
        Stands::Focused => e.outline(m.focus_width, m.focus_offset, k.c.border_focus),
        Stands::Ready | Stands::Disabled => k.elevate(e, k.elevation.input()),
    }
}

pub(super) fn least_area(k: &Kit) -> f32 {
    k.metrics.text_area_min_height.unwrap_or(LEAST_AREA)
}

impl TextInput {
    pub fn new(edit: &TextEdit) -> TextInput {
        TextInput {
            editor: Editor::new(edit),
            height: None,
            trailing: None,
            secure: false,
            active: None,
        }
    }

    editor_builders!();

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.editor.read_only = read_only;
        self
    }

    pub fn trailing(mut self, trailing: El) -> Self {
        self.trailing = Some(trailing);
        self
    }

    /// With no box of its own, for a surface that is the field's box.
    pub fn plain(mut self) -> Self {
        self.editor.plain = true;
        self
    }

    pub(crate) fn text_style(mut self, style: TextStyle) -> Self {
        self.editor.style = Some(style);
        self
    }

    pub fn height(mut self, points: f32) -> Self {
        self.height = Some(points);
        self
    }

    /// A password: its text is drawn as dots and never copied.
    pub fn secure(mut self) -> Self {
        self.secure = true;
        self
    }

    /// The key of the option the arrow keys are on while the caret stays here.
    pub fn active_descendant(mut self, key: Option<String>) -> Self {
        self.active = key;
        self
    }

    /// Styles for ranges of the text, such as a prefix in the accent colour.
    pub fn spans(mut self, spans: Vec<Span>) -> Self {
        self.editor.input = self.editor.input.spans(spans);
        self
    }

    pub fn build(mut self, k: &Kit) -> El {
        /// How far a plain field's words start from its edge.
        const PLAIN_START: f32 = 2.0;
        const GAP_AFTER_START: f32 = 6.0;
        let style = self.editor.style.unwrap_or(k.ty.ui_compact);
        let m = field_metrics(k);
        let height = match self.height {
            Some(height) => height.max(style.line_px()),
            None => m.height.max(style.line_px() + 12.0),
        };
        let field = self
            .editor
            .field(k, style, |input| input.grow(1.0).shrink().min_w(0.0))
            .single_line()
            .secure(self.secure)
            .active_descendant(self.active.take())
            .build();
        let value = row()
            .key("value")
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(GAP_AFTER_START)
            .center_y()
            .clip_rounded(0.0);
        let value = if self.editor.plain {
            value.pl(PLAIN_START)
        } else {
            value.child(el().w((m.padding_x - GAP_AFTER_START).max(0.0)))
        };
        let trailing = self.trailing.take().map(|trailing| {
            row()
                .key("trailing")
                .self_center()
                .center_y()
                .child(trailing)
        });
        let e = headless::TextField::textbox_container(row())
            .h(height)
            .pr(m.padding_x)
            .gap(8.0)
            .child(value.child(field))
            .children(trailing);
        self.editor.boxed(k, e)
    }
}

impl TextArea {
    pub(crate) fn new(edit: &TextEdit) -> TextArea {
        TextArea {
            editor: Editor::new(edit),
            padding: None,
            rows: 3,
            grow: None,
            min_height: None,
            max_height: None,
            resize: None,
        }
    }

    /// An area whose text is `text`, reached from the state by `lens`, that the person can drag
    /// taller by its corner.
    pub(crate) fn resizable<S: 'static>(
        text: &LongText,
        lens: impl for<'a> Fn(&'a mut S) -> &'a mut LongText + 'static,
    ) -> TextArea {
        let lens = std::rc::Rc::new(lens);
        let edit = lens.clone();
        let mut area = TextArea::new(text).on_edit(move |state: &mut S| &mut **edit(state));
        area.resize = Some(Resize {
            dragged: text.dragged_height(),
            drag: Box::new(move |grip, shown, least| {
                grip.on_drag(move |state: &mut S, d: &mut Drag, _: &mut Tx| {
                    let text = lens(state);
                    match d.phase {
                        Phase::Down => d.data = text.dragged_height().or(shown).unwrap_or(least),
                        Phase::Move => {
                            text.set_dragged_height(Some((d.data + d.dy).max(least).round()))
                        }
                        Phase::Up if d.cancelled() => text.set_dragged_height(Some(d.data)),
                        Phase::Up => {}
                    }
                })
            }),
        });
        area
    }

    editor_builders!();

    pub(crate) fn font(mut self, style: TextStyle) -> Self {
        self.editor.style = Some(style);
        self
    }

    pub(crate) fn padding(mut self, x: f32, y: f32) -> Self {
        self.padding = Some((x, y));
        self
    }

    pub(crate) fn placeholder_ink(mut self, ink: Color) -> Self {
        self.editor.placeholder_ink = Some(ink);
        self
    }

    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows;
        self
    }

    /// As tall as its text from `min` to `max` lines, then it scrolls.
    pub fn auto_grow(mut self, min: usize, max: usize) -> Self {
        self.grow = Some((min.max(1), max.max(min.max(1))));
        self
    }

    /// Text to select and copy, which no key changes.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.editor.read_only = read_only;
        self
    }

    /// Brings the caret into view when the field takes focus.
    pub fn reveal_caret_on_focus(mut self, on: bool) -> Self {
        self.editor.input = self.editor.input.reveal_caret_on_focus(on);
        self
    }

    pub fn min_height(mut self, points: f32) -> Self {
        self.min_height = Some(points);
        self
    }

    pub fn max_height(mut self, points: f32) -> Self {
        self.max_height = Some(points);
        self
    }

    pub fn build(mut self, k: &Kit) -> El {
        let metrics = k
            .metrics
            .text_area
            .unwrap_or_else(|| TextAreaMetrics::kit(k));
        let style = self.editor.style.unwrap_or(metrics.style);
        let line = style.line_px();
        let (x, y) = self.padding.unwrap_or((metrics.padding, metrics.padding));
        let min_height = self.min_height.unwrap_or_else(|| least_area(k));
        let least = self.least_height(line, y, min_height);
        let key = self.editor.key.clone();
        if let Some(after_keys) = self.editor.after_keys.take() {
            self.editor.edits.handler(after_keys);
        }
        let field = self
            .editor
            .field(k, style, |input| input.w_full().wrap_anywhere())
            .return_inserts_newline(true)
            .build();
        let scrolled = |field: El| {
            col()
                .key("scroll")
                .w_full()
                .shrink()
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(field.animate_edit_layout())
        };
        let dragged = self.resize.as_ref().and_then(|resize| resize.dragged);
        let content = match (dragged, self.grow, self.max_height) {
            (Some(_), _, _) => scrolled(field).grow(1.0).min_h(0.0),
            (None, Some((min, max)), None) => rune::auto_grow(field, min, max),
            (None, Some((min, max)), Some(h)) => {
                rune::auto_grow(field, min, max).max_h(h.min(max as f32 * line).max(line))
            }
            (None, None, Some(h)) => {
                let most = (h - 2.0 * y).max(line);
                let fewest = (self.rows as f32 * line).max(min_height - 2.0 * y);
                scrolled(field).min_h(fewest.min(most)).max_h(most)
            }
            (None, None, None) => field,
        };
        let mut e = headless::TextField::textbox_container(col())
            .px(x)
            .py(y)
            .min_h(least)
            .child(content);
        if let Some(height) = dragged {
            e = e.h(height.max(least));
        }
        if let Some(resize) = self.resize.take().filter(|_| !self.editor.disabled) {
            let box_key = format!("{key}-resizable");
            let shown = match dragged {
                Some(_) => None,
                None => rune::memo::layout_size(&box_key).map(|[_, h]| h),
            };
            let grip = grip(&key, k.c.icon_muted);
            e = e.key(box_key).child((resize.drag)(grip, shown, least));
        }
        self.editor.boxed(k, e)
    }

    /// The box's height with no text, which a drag never goes below.
    fn least_height(&self, line: f32, pad_y: f32, min_height: f32) -> f32 {
        let inset = 2.0 * pad_y;
        let rows = self.rows as f32 * line;
        match (self.grow, self.max_height) {
            (Some((min, _)), _) => (min as f32 * line + inset).max(self.min_height.unwrap_or(0.0)),
            (None, Some(h)) => rows.max(min_height - inset).min((h - inset).max(line)) + inset,
            (None, None) => (rows + inset).max(min_height),
        }
    }
}

fn grip(field: &str, ink: Color) -> El {
    el().key(format!("{field}-grip"))
        .size(12.0, 12.0)
        .pin(None, None, Some(2.0), Some(2.0))
        .center()
        .cursor(rune::Cursor::ResizeRow)
        .child(rune::icon(&crate::icon::RESIZE_GRIP, 10.0).color(ink))
}
