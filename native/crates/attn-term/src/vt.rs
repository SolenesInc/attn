use std::ffi::c_int;
use std::ptr::NonNull;

use crate::grid::{
    BOLD, Cell, Cursor, CursorStyle, FAINT, Grid, INVISIBLE, ITALIC, Rgb, STRIKETHROUGH, UNDERLINE,
    Width,
};
use crate::kitty::{self, PLACEHOLDER, Placeholder};
use crate::markdown::Look;
use crate::mouse;
use attn_ui::colors::TerminalColors;

#[repr(C)]
struct AttnTerm {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Default)]
struct Frame {
    dirty: u8,
    fg: Rgb,
    bg: Rgb,
    cursor_color: Rgb,
    has_cursor_color: bool,
    cursor_visible: bool,
    cursor_blinking: bool,
    cursor_style: u8,
    cursor_x: u16,
    cursor_y: u16,
    cols: u16,
    rows: u16,
}

#[repr(C)]
#[derive(Default)]
struct RawCell {
    len: u32,
    flags: u16,
    wide: u8,
    has_fg: bool,
    has_bg: bool,
    fg: Rgb,
    bg: Rgb,
    fg_id: u32,
    underline_id: u32,
}

const SUCCESS: c_int = 0;
const OUT_OF_SPACE: c_int = -3;
const DIRTY_FULL: u8 = 2;
const DIRTY_FALSE: u8 = 0;

/// One screen row as a terminal link reads it ([`Vt::link_row`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkRow {
    pub cells: Vec<String>,
    pub uris: Vec<Option<String>>,
}

#[repr(C)]
struct TrackedRef {
    _private: [u8; 0],
}

const STYLE_BOLD: u16 = 1 << 0;
const STYLE_ITALIC: u16 = 1 << 1;
const STYLE_STRIKETHROUGH: u16 = 1 << 6;
const STYLE_UNDERLINE: u16 = 0x7 << 8;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CellLook {
    flags: u16,
    colored: bool,
    spacer: bool,
}

/// A screen cell the terminal keeps up to date as its history drops old rows and it reflows,
/// so what was marked there stays on its text.
pub struct Mark(NonNull<TrackedRef>);

/// One match of a search: its first and last cells, both included, in screen rows counted from
/// the oldest history row.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub start_row: u32,
    pub end_row: u32,
    pub start_col: u16,
    pub end_col: u16,
}

impl Mark {
    /// The screen row the mark is on now, or None once its row left the history.
    pub fn row(&self) -> Option<u32> {
        self.point().map(|(row, _)| row)
    }

    /// The screen row and column the mark is on now, or None once its row left the history.
    pub fn point(&self) -> Option<(u32, u16)> {
        let (mut row, mut col) = (0, 0);
        unsafe { attn_term_mark_point(self.0.as_ptr(), &mut row, &mut col) }.then_some((row, col))
    }
}

/// One step of a command the shell reported with OSC 133, at the cell the cursor was on.
pub struct PromptEvent {
    pub step: PromptStep,
    pub at: Mark,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptStep {
    PromptStart,
    InputStart,
    /// The command is about to run, with its command line when the shell sent one.
    OutputStart(Option<String>),
    CommandEnd(Option<i32>),
}

#[repr(C)]
struct RawPromptEvent {
    at: *mut TrackedRef,
    kind: u8,
    has_exit_code: bool,
    exit_code: i32,
    command_len: u32,
}

impl Drop for Mark {
    fn drop(&mut self) {
        unsafe { attn_term_mark_free(self.0.as_ptr()) }
    }
}

unsafe extern "C" {
    fn attn_term_new(cols: u16, rows: u16, scrollback_bytes: usize) -> *mut AttnTerm;
    fn attn_term_restore(data: *const u8, len: usize, scrollback_bytes: usize) -> *mut AttnTerm;
    fn attn_term_scrollbar(t: *mut AttnTerm, total: *mut u64, offset: *mut u64, len: *mut u64);
    fn attn_term_scroll_to_row(t: *mut AttnTerm, row: usize);
    fn attn_term_row_text(
        t: *mut AttnTerm,
        row: u32,
        start: u16,
        end: u16,
        out: *mut u32,
        cap: usize,
    ) -> usize;
    fn attn_term_row_looks(
        t: *mut AttnTerm,
        row: u32,
        start: u16,
        end: u16,
        out: *mut CellLook,
    ) -> usize;
    fn attn_term_row_continues(t: *mut AttnTerm, row: u32) -> bool;
    fn attn_term_row_links(t: *mut AttnTerm, row: u32) -> bool;
    fn attn_term_screen_row_cells(
        t: *mut AttnTerm,
        row: u32,
        cols: u16,
        out: *mut u32,
        cap: usize,
        lens: *mut u8,
    ) -> usize;
    fn attn_term_cell_uri(t: *mut AttnTerm, row: u32, col: u16, out: *mut u8, cap: usize) -> usize;
    fn attn_term_snapshot(t: *mut AttnTerm, len: *mut usize) -> *mut u8;
    fn attn_term_bytes_free(data: *mut u8);
    fn attn_term_free(t: *mut AttnTerm);
    fn attn_term_write(t: *mut AttnTerm, data: *const u8, len: usize);
    fn attn_term_resize(t: *mut AttnTerm, cols: u16, rows: u16, cw: u32, ch: u32) -> c_int;
    fn attn_term_size(t: *mut AttnTerm, cols: *mut u16, rows: *mut u16);
    fn attn_term_cursor(t: *mut AttnTerm, col: *mut u16, row: *mut u16);
    fn attn_term_mode(t: *mut AttnTerm, value: u16, ansi: bool) -> bool;
    fn attn_term_mouse_tracking(t: *mut AttnTerm) -> bool;
    fn attn_term_alternate_screen(t: *mut AttnTerm) -> bool;
    fn attn_term_responses(t: *mut AttnTerm, len: *mut usize) -> *const u8;
    fn attn_term_clear_responses(t: *mut AttnTerm);
    fn attn_term_mark(t: *mut AttnTerm, row: u32, col: u16) -> *mut TrackedRef;
    fn attn_term_mark_point(mark: *mut TrackedRef, row: *mut u32, col: *mut u16) -> bool;
    fn attn_term_prompts(t: *mut AttnTerm, len: *mut usize) -> *const u8;
    fn attn_term_clear_prompts(t: *mut AttnTerm);
    fn attn_term_mark_free(mark: *mut TrackedRef);
    fn attn_term_find(t: *mut AttnTerm, needle: *const u8, len: usize) -> c_int;
    fn attn_term_find_matches(
        t: *mut AttnTerm,
        out: *mut Found,
        cap: usize,
        len: *mut usize,
    ) -> c_int;
    fn attn_term_clipboard(t: *mut AttnTerm, len: *mut usize) -> *const u8;
    fn attn_term_clear_clipboard(t: *mut AttnTerm);
    fn attn_term_frame(t: *mut AttnTerm, frame: *mut Frame) -> c_int;
    fn attn_term_next_row(t: *mut AttnTerm, dirty: *mut bool) -> bool;
    fn attn_term_row_cells(t: *mut AttnTerm) -> c_int;
    fn attn_term_next_cell(
        t: *mut AttnTerm,
        cell: *mut RawCell,
        codepoints: *mut u32,
        cap: usize,
    ) -> bool;
    fn attn_term_frame_done(t: *mut AttnTerm) -> c_int;
    fn attn_term_set_theme(
        t: *mut AttnTerm,
        fg: *const u8,
        bg: *const u8,
        cursor: *const u8,
        ansi: *const u8,
    ) -> c_int;
    fn attn_term_encode_key(
        t: *mut AttnTerm,
        action: u8,
        key: u32,
        mods: u16,
        consumed: u16,
        utf8: *const u8,
        utf8_len: usize,
        unshifted: u32,
        option_as_alt: u8,
        out: *mut u8,
        cap: usize,
        written: *mut usize,
    ) -> c_int;
}

pub const SNAPSHOT_FORMAT: &str = env!("ATTN_SNAPSHOT_FORMAT");

const BRACKETED_PASTE: u16 = 2004;
/// How much history a terminal keeps above its screen.
const SCROLLBACK_BYTES: usize = 8 * 1024 * 1024;

/// A key as libghostty-vt's encoder takes it: a physical key, its modifiers, the text it typed
/// and the code point it types without Shift.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyInput {
    pub key: u32,
    pub mods: u16,
    pub consumed: u16,
    pub text: String,
    pub unshifted: u32,
    pub option_as_alt: OptionAsAlt,
    pub repeat: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OptionAsAlt {
    #[default]
    Off = 0,
    Both = 1,
    Left = 2,
    Right = 3,
}

pub mod mods {
    pub const SHIFT: u16 = 1;
    pub const CTRL: u16 = 1 << 1;
    pub const ALT: u16 = 1 << 2;
    pub const SUPER: u16 = 1 << 3;
    pub const ALT_RIGHT: u16 = 1 << 8;
}

/// One terminal's emulator: the daemon's screen restored from a snapshot, then fed its output.
pub struct Vt {
    raw: NonNull<AttnTerm>,
    /// The last write ended on an ESC, which a reset (`ESC c`) in the next write completes.
    split_escape: bool,
}

const WRAPAROUND: u16 = 7;
const SYNCHRONIZED_OUTPUT: u16 = 2026;
const GRAPHEME_CLUSTERING_MODE: u16 = 2027;
const GRAPHEME_CLUSTERING: &[u8] = b"\x1b[?2027h";
const ESC: u8 = 0x1b;
const RESET_FINAL: u8 = b'c';
const KEY_PRESS: u8 = 1;
const KEY_REPEAT: u8 = 2;

// The handles own their allocations alone and are used from one thread at a time, a mark with
// its terminal.
unsafe impl Send for Vt {}
unsafe impl Send for Mark {}

impl Vt {
    pub fn new(cols: u16, rows: u16) -> Vt {
        let raw = unsafe { attn_term_new(cols.max(1), rows.max(1), SCROLLBACK_BYTES) };
        Vt::clustering(NonNull::new(raw).expect("libghostty-vt made a terminal"))
    }

    /// An emoji sequence draws as one glyph only while grapheme clustering (DECSET 2027) holds it
    /// in one cell, so every terminal keeps the mode on: a program's reset or DECRST turns it off
    /// only until the end of the write.
    fn clustering(raw: NonNull<AttnTerm>) -> Vt {
        let mut vt = Vt {
            raw,
            split_escape: false,
        };
        vt.feed(GRAPHEME_CLUSTERING);
        vt
    }

    /// The terminal a snapshot describes, or None when its bytes do not decode.
    pub fn restore(snapshot: &[u8]) -> Option<Vt> {
        let raw = unsafe { attn_term_restore(snapshot.as_ptr(), snapshot.len(), SCROLLBACK_BYTES) };
        NonNull::new(raw).map(Vt::clustering)
    }

    /// The screen as a snapshot, or None while the parser is partway through a sequence.
    pub fn snapshot(&mut self) -> Option<Vec<u8>> {
        let mut len = 0;
        unsafe {
            let raw = attn_term_snapshot(self.raw.as_ptr(), &mut len);
            if raw.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(raw, len).to_vec();
            attn_term_bytes_free(raw);
            Some(bytes)
        }
    }

    /// The colors the terminal draws with until its program sets its own.
    pub fn set_theme(&mut self, theme: &TerminalColors) {
        let ansi = theme.ansi.as_flattened();
        let rc = unsafe {
            attn_term_set_theme(
                self.raw.as_ptr(),
                theme.fg.as_ptr(),
                theme.bg.as_ptr(),
                theme.cursor.as_ptr(),
                ansi.as_ptr(),
            )
        };
        assert_eq!(rc, SUCCESS, "libghostty-vt took the theme");
    }

    pub fn write(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        if self.split_escape && rest.first() == Some(&RESET_FINAL) {
            self.feed(&rest[..1]);
            self.feed(GRAPHEME_CLUSTERING);
            rest = &rest[1..];
        }
        while let Some(at) = rest.windows(2).position(|w| w == [ESC, RESET_FINAL]) {
            self.feed(&rest[..at + 2]);
            self.feed(GRAPHEME_CLUSTERING);
            rest = &rest[at + 2..];
        }
        self.feed(rest);
        if !bytes.is_empty() {
            self.split_escape = bytes.last() == Some(&ESC);
        }
        if !self.dec_mode(GRAPHEME_CLUSTERING_MODE) {
            self.feed(GRAPHEME_CLUSTERING);
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        unsafe { attn_term_write(self.raw.as_ptr(), bytes.as_ptr(), bytes.len()) }
    }

    pub fn size(&mut self) -> (u16, u16) {
        let (mut cols, mut rows) = (0, 0);
        unsafe { attn_term_size(self.raw.as_ptr(), &mut cols, &mut rows) };
        (cols, rows)
    }

    /// The cell text goes to next, whether or not the program shows its cursor there.
    pub fn cursor(&mut self) -> (u16, u16) {
        let (mut col, mut row) = (0, 0);
        unsafe { attn_term_cursor(self.raw.as_ptr(), &mut col, &mut row) };
        (col, row)
    }

    /// Resizes without reflowing history, as the daemon's own terminal does: the daemon's rows
    /// are the ones its output addresses. Ghostty reflows only under wraparound (DECAWM), so it
    /// is off for the resize.
    pub fn resize(&mut self, cols: u16, rows: u16, cell_px: (u32, u32)) {
        if (cols, rows) == self.size() || cols == 0 || rows == 0 {
            return;
        }
        let wraparound = self.dec_mode(WRAPAROUND);
        if wraparound {
            self.feed(b"\x1b[?7l");
        }
        let rc = unsafe { attn_term_resize(self.raw.as_ptr(), cols, rows, cell_px.0, cell_px.1) };
        assert_eq!(rc, SUCCESS, "libghostty-vt resized to {cols}x{rows}");
        if wraparound {
            self.feed(b"\x1b[?7h");
        }
    }

    /// What the terminal wrote back to the program since the last call: replies to queries.
    pub fn take_responses(&mut self) -> Vec<u8> {
        let mut len = 0;
        unsafe {
            let raw = attn_term_responses(self.raw.as_ptr(), &mut len);
            if len == 0 {
                return Vec::new();
            }
            let bytes = std::slice::from_raw_parts(raw, len).to_vec();
            attn_term_clear_responses(self.raw.as_ptr());
            bytes
        }
    }

    /// A mark on screen row `row` at column `col`, which stays on that cell's text.
    pub fn mark(&mut self, row: u32, col: u16) -> Option<Mark> {
        NonNull::new(unsafe { attn_term_mark(self.raw.as_ptr(), row, col) }).map(Mark)
    }

    /// Searches the history and screen for `needle` from now on; an empty needle stops. Letters
    /// match whatever their ASCII case, and a match runs on across a wrapped row.
    pub fn find(&mut self, needle: &str) {
        unsafe { attn_term_find(self.raw.as_ptr(), needle.as_ptr(), needle.len()) };
    }

    /// Where the needle `find` set is now, newest first: each match's first and last cells, as
    /// screen rows counted from the oldest history row.
    pub fn found(&mut self) -> Vec<Found> {
        let mut found = Vec::new();
        loop {
            let mut len = 0;
            let rc = unsafe {
                attn_term_find_matches(
                    self.raw.as_ptr(),
                    found.as_mut_ptr(),
                    found.capacity(),
                    &mut len,
                )
            };
            if rc == OUT_OF_SPACE {
                found.reserve(len);
                continue;
            }
            if rc == SUCCESS {
                unsafe { found.set_len(len) };
            }
            return found;
        }
    }

    /// The command steps the shell reported since the last call, in order.
    pub fn take_prompt_events(&mut self) -> Vec<PromptEvent> {
        let mut len = 0;
        let mut events = Vec::new();
        unsafe {
            let raw = attn_term_prompts(self.raw.as_ptr(), &mut len);
            let mut bytes = if len == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(raw, len)
            };
            let head = std::mem::size_of::<RawPromptEvent>();
            while bytes.len() >= head {
                let event: RawPromptEvent = std::ptr::read_unaligned(bytes.as_ptr().cast());
                let (command, rest) = bytes[head..].split_at(event.command_len as usize);
                bytes = rest;
                let Some(at) = NonNull::new(event.at).map(Mark) else {
                    continue;
                };
                let step = match event.kind {
                    1 => PromptStep::PromptStart,
                    2 => PromptStep::InputStart,
                    3 => PromptStep::OutputStart(
                        (!command.is_empty())
                            .then(|| String::from_utf8_lossy(command).into_owned()),
                    ),
                    4 => PromptStep::CommandEnd(event.has_exit_code.then_some(event.exit_code)),
                    _ => continue,
                };
                events.push(PromptEvent { step, at });
            }
            attn_term_clear_prompts(self.raw.as_ptr());
        }
        events
    }

    /// The text each clipboard write the program asked for since the last call puts on the
    /// clipboard: OSC 52 to any target, OSC 1337 Copy and OSC 5522, without a gesture. A query
    /// reads nothing.
    pub fn take_clipboard_writes(&mut self) -> Vec<String> {
        let mut len = 0;
        let mut writes = Vec::new();
        unsafe {
            let raw = attn_term_clipboard(self.raw.as_ptr(), &mut len);
            let mut bytes = if len == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(raw, len)
            };
            while let Some((n, rest)) = bytes.split_first_chunk::<4>() {
                let (text, rest) = rest.split_at(u32::from_ne_bytes(*n) as usize);
                writes.push(String::from_utf8_lossy(text).into_owned());
                bytes = rest;
            }
            attn_term_clear_clipboard(self.raw.as_ptr());
        }
        writes
    }

    /// Rows of history above the screen. A row counted from the top of the history is a
    /// screen row: the history's rows, then the screen's.
    pub fn history(&mut self) -> u32 {
        let (total, _, len) = self.scrollbar();
        u32::try_from(total.saturating_sub(len)).unwrap_or(u32::MAX)
    }

    /// How many rows the view is scrolled back from the screen.
    pub fn scrolled_back(&mut self) -> u32 {
        let (total, offset, len) = self.scrollbar();
        u32::try_from(total.saturating_sub(offset + len)).unwrap_or(u32::MAX)
    }

    /// Scrolls the view to `rows` back from the screen, as far as the history goes. A view
    /// scrolled back keeps showing the same rows while output arrives; one at the screen
    /// follows it.
    pub fn scroll_back_to(&mut self, rows: u32) {
        let (total, _, len) = self.scrollbar();
        let top = total.saturating_sub(len).saturating_sub(u64::from(rows));
        unsafe { attn_term_scroll_to_row(self.raw.as_ptr(), top as usize) };
    }

    /// The screen row the view shows at its top.
    pub fn view_top(&mut self) -> u32 {
        let (_, offset, _) = self.scrollbar();
        u32::try_from(offset).unwrap_or(u32::MAX)
    }

    fn scrollbar(&mut self) -> (u64, u64, u64) {
        let (mut total, mut offset, mut len) = (0, 0, 0);
        unsafe { attn_term_scrollbar(self.raw.as_ptr(), &mut total, &mut offset, &mut len) };
        (total, offset, len)
    }

    /// The text of columns `cols` of screen row `row`, an empty cell as a space and a wide
    /// character once.
    pub fn row_text(&mut self, row: u32, cols: std::ops::Range<u16>) -> String {
        let mut buf = vec![0u32; usize::from(cols.end.saturating_sub(cols.start)) * 2];
        loop {
            let needed = unsafe {
                attn_term_row_text(
                    self.raw.as_ptr(),
                    row,
                    cols.start,
                    cols.end,
                    buf.as_mut_ptr(),
                    buf.len(),
                )
            };
            if needed <= buf.len() {
                return buf[..needed]
                    .iter()
                    .filter_map(|&cp| char::from_u32(cp))
                    .collect();
            }
            buf.resize(needed, 0);
        }
    }

    /// Screen row `row` as a terminal link reads it: each cell's text, a wide character's
    /// spacer as empty, and each cell's OSC 8 hyperlink.
    pub fn link_row(&mut self, row: u32) -> LinkRow {
        let cols = self.size().0;
        let cells = self.row_cells(row);
        let mut uris = vec![None; usize::from(cols)];
        for (run, uri) in self.row_links(row) {
            uris[usize::from(run.start)..usize::from(run.end)].fill(Some(uri));
        }
        LinkRow { cells, uris }
    }

    /// The OSC 8 hyperlinks of screen row `row`: each run of columns that links to one URI.
    pub fn row_links(&mut self, row: u32) -> Vec<(std::ops::Range<u16>, String)> {
        let mut runs: Vec<(std::ops::Range<u16>, String)> = Vec::new();
        if !unsafe { attn_term_row_links(self.raw.as_ptr(), row) } {
            return runs;
        }
        let mut buf = vec![0u8; 256];
        for col in 0..self.size().0 {
            let uri = self.cell_uri(row, col, &mut buf);
            match runs.last_mut() {
                Some((run, last)) if run.end == col && last.as_bytes() == uri => run.end += 1,
                _ if uri.is_empty() => {}
                _ => runs.push((col..col + 1, String::from_utf8_lossy(uri).into_owned())),
            }
        }
        runs
    }

    /// Each cell of screen row `row`: its text, an empty cell as a space and a wide character's
    /// spacer as nothing.
    pub fn row_cells(&mut self, row: u32) -> Vec<String> {
        let cols = self.size().0;
        let mut lens = vec![0u8; usize::from(cols)];
        let mut buf = vec![0u32; usize::from(cols) * 2];
        loop {
            let needed = unsafe {
                attn_term_screen_row_cells(
                    self.raw.as_ptr(),
                    row,
                    cols,
                    buf.as_mut_ptr(),
                    buf.len(),
                    lens.as_mut_ptr(),
                )
            };
            if needed <= buf.len() {
                break;
            }
            buf.resize(needed, 0);
        }
        let mut points = buf.into_iter();
        lens.into_iter()
            .map(|len| {
                points
                    .by_ref()
                    .take(usize::from(len))
                    .filter_map(char::from_u32)
                    .collect()
            })
            .collect()
    }

    /// Columns `cols` of screen row `row` as Markdown reads them: each cell's text and look, a
    /// wide character once.
    pub fn row_looks(&mut self, row: u32, cols: std::ops::Range<u16>) -> Vec<(String, Look)> {
        let mut looks = vec![CellLook::default(); usize::from(cols.end.saturating_sub(cols.start))];
        let n = unsafe {
            attn_term_row_looks(
                self.raw.as_ptr(),
                row,
                cols.start,
                cols.end,
                looks.as_mut_ptr(),
            )
        };
        looks.truncate(n);
        cols.zip(looks)
            .filter(|(_, look)| !look.spacer)
            .map(|(col, look)| {
                let has = |mask: u16| look.flags & mask != 0;
                let text = self.row_text(row, col..col + 1);
                (
                    text,
                    Look {
                        bold: has(STYLE_BOLD),
                        italic: has(STYLE_ITALIC),
                        strikethrough: has(STYLE_STRIKETHROUGH),
                        underline: has(STYLE_UNDERLINE),
                        colored: look.colored,
                    },
                )
            })
            .collect()
    }

    /// Screen row `row` continues the row above it, which wrapped into it.
    pub fn row_continues(&mut self, row: u32) -> bool {
        unsafe { attn_term_row_continues(self.raw.as_ptr(), row) }
    }

    fn cell_uri<'a>(&mut self, row: u32, col: u16, buf: &'a mut Vec<u8>) -> &'a [u8] {
        loop {
            let needed = unsafe {
                attn_term_cell_uri(self.raw.as_ptr(), row, col, buf.as_mut_ptr(), buf.len())
            };
            if needed <= buf.len() {
                return &buf[..needed];
            }
            buf.resize(needed, 0);
        }
    }

    pub fn dec_mode(&mut self, mode: u16) -> bool {
        unsafe { attn_term_mode(self.raw.as_ptr(), mode, false) }
    }

    /// The program is drawing a frame it wants shown whole (synchronized output, DEC mode 2026).
    pub fn synchronizing(&mut self) -> bool {
        self.dec_mode(SYNCHRONIZED_OUTPUT)
    }

    /// Ends the program's synchronized update for it, as a terminal does once it lasts too long.
    pub fn end_synchronized_update(&mut self) {
        self.write(b"\x1b[?2026l");
    }

    pub fn mouse_modes(&mut self) -> mouse::Modes {
        let t = self.raw.as_ptr();
        mouse::Modes {
            tracking: unsafe { attn_term_mouse_tracking(t) },
            any_event: self.dec_mode(1003),
            drag: self.dec_mode(1002),
            sgr: self.dec_mode(1006),
            alternate_screen: unsafe { attn_term_alternate_screen(t) },
        }
    }

    /// Brings `grid` up to date with the screen, reading only rows that changed, and
    /// stamps them anew. True when anything changed.
    pub fn sync(&mut self, grid: &mut Grid) -> bool {
        let t = self.raw.as_ptr();
        let mut frame = Frame::default();
        let rc = unsafe { attn_term_frame(t, &mut frame) };
        assert_eq!(rc, SUCCESS, "libghostty-vt updated its render state");
        let reshaped = (grid.cols, grid.rows) != (frame.cols, frame.rows);
        let recolored = (grid.fg, grid.bg) != (frame.fg, frame.bg);
        let cursor = frame.cursor_visible.then_some(Cursor {
            col: frame.cursor_x,
            row: frame.cursor_y,
            style: match frame.cursor_style {
                0 => CursorStyle::Bar,
                2 => CursorStyle::Underline,
                3 => CursorStyle::BlockHollow,
                _ => CursorStyle::Block,
            },
            color: frame.has_cursor_color.then_some(frame.cursor_color),
        });
        let cursor_moved = cursor != grid.cursor;
        if frame.dirty == DIRTY_FALSE && !reshaped && !cursor_moved {
            return false;
        }
        if reshaped {
            grid.reshape(frame.cols, frame.rows);
        }
        grid.fg = frame.fg;
        grid.bg = frame.bg;
        let full = frame.dirty == DIRTY_FULL || reshaped || recolored;
        let cols = usize::from(frame.cols);
        let mut codepoints = [0u32; 32];
        let mut y = 0usize;
        let mut row_dirty = false;
        while y < usize::from(frame.rows) && unsafe { attn_term_next_row(t, &mut row_dirty) } {
            if row_dirty || full {
                assert_eq!(unsafe { attn_term_row_cells(t) }, SUCCESS);
                let mut x = 0;
                let mut raw = RawCell::default();
                let mut placeholders = Vec::new();
                while x < cols
                    && unsafe {
                        attn_term_next_cell(t, &mut raw, codepoints.as_mut_ptr(), codepoints.len())
                    }
                {
                    let text = match &codepoints[..raw.len as usize] {
                        [PLACEHOLDER, marks @ ..] => {
                            let read = Placeholder::read(raw.fg_id, raw.underline_id, marks);
                            placeholders.push((x as u16, read));
                            &[][..]
                        }
                        text => text,
                    };
                    let grapheme = grid.intern(text);
                    grid.cells[y * cols + x] = cell(&raw, grapheme, frame.fg, frame.bg);
                    x += 1;
                }
                grid.set_placeholders(y, kitty::runs(placeholders));
                for rest in x..cols {
                    grid.cells[y * cols + rest] = Cell {
                        fg: frame.fg,
                        ..Cell::default()
                    };
                }
                grid.mark(y as u16);
            }
            y += 1;
        }
        if cursor_moved {
            for row in [grid.cursor, cursor].into_iter().flatten().map(|c| c.row) {
                grid.mark(row);
            }
            grid.cursor = cursor;
        }
        unsafe { attn_term_frame_done(t) };
        true
    }

    /// The bytes the program reads for `input`, in the modes the program set.
    pub fn encode_key(&mut self, input: &KeyInput) -> Vec<u8> {
        let mut out = vec![0u8; 64];
        loop {
            let mut written = 0;
            let rc = unsafe {
                attn_term_encode_key(
                    self.raw.as_ptr(),
                    if input.repeat { KEY_REPEAT } else { KEY_PRESS },
                    input.key,
                    input.mods,
                    input.consumed,
                    input.text.as_ptr(),
                    input.text.len(),
                    input.unshifted,
                    input.option_as_alt as u8,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut written,
                )
            };
            match rc {
                SUCCESS => {
                    out.truncate(written);
                    return out;
                }
                OUT_OF_SPACE => out.resize(written, 0),
                other => panic!("libghostty-vt failed to encode {input:?}: {other}"),
            }
        }
    }

    /// `text` as a paste reaches the program: `without_control_characters`, its line breaks
    /// carriage returns, wrapped in bracketed-paste marks when the program asked for them.
    pub fn encode_paste(&mut self, text: &str) -> Vec<u8> {
        let body = without_control_characters(text)
            .replace("\r\n", "\r")
            .replace('\n', "\r");
        if self.dec_mode(BRACKETED_PASTE) {
            format!("\x1b[200~{body}\x1b[201~").into_bytes()
        } else {
            body.into_bytes()
        }
    }
}

impl Drop for Vt {
    fn drop(&mut self) {
        unsafe { attn_term_free(self.raw.as_ptr()) }
    }
}

/// `text` with tabs and line breaks as its only control characters, so nothing in it presses a key
/// or ends a bracketed paste.
pub fn without_control_characters(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
        .collect()
}

fn cell(raw: &RawCell, grapheme: crate::grid::Grapheme, fg: Rgb, bg: Rgb) -> Cell {
    let style = raw.flags;
    let mut flags = 0;
    for (bit, flag) in [
        (1, BOLD),
        (2, ITALIC),
        (4, FAINT),
        (32, INVISIBLE),
        (64, STRIKETHROUGH),
    ] {
        if style & bit != 0 {
            flags |= flag;
        }
    }
    if (style >> 8) & 7 != 0 {
        flags |= UNDERLINE;
    }
    let mut cell_fg = if raw.has_fg { raw.fg } else { fg };
    let mut cell_bg = raw.has_bg.then_some(raw.bg);
    if style & 16 != 0 {
        let under = cell_bg.unwrap_or(bg);
        cell_bg = Some(cell_fg);
        cell_fg = under;
    }
    Cell {
        grapheme,
        fg: cell_fg,
        bg: cell_bg,
        flags,
        width: match raw.wide {
            1 => Width::Wide,
            2 | 3 => Width::Spacer,
            _ => Width::Narrow,
        },
    }
}
