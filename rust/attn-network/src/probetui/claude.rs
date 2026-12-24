use super::{
    DEVICE_QUERY, ERASE_SCREEN, Style, banner_geometry_row, banner_style_row, csi, fill_row,
    hyperlink, osc, private_mode, sgr, truncate_to_width,
};

const MOUSE_MODES: [&str; 4] = ["1000", "1002", "1003", "1006"];
const SAVE_CURSOR: &str = "\x1b7";
const RESTORE_CURSOR: &str = "\x1b8";

pub(super) fn startup() -> String {
    [
        private_mode(true, &["1049"]),
        private_mode(true, &MOUSE_MODES),
        private_mode(true, &["1004", "2004", "2031"]),
        osc("0", "attn-probe"),
        csi("2 ", 'q'),
        DEVICE_QUERY.into(),
    ]
    .concat()
}

pub(super) fn frame(cols: i32, rows: i32, seq: i32) -> String {
    let mut out = [
        &private_mode(true, &["2026"]),
        &private_mode(false, &["25"]),
        SAVE_CURSOR,
        "\r",
        &csi("1", 'G'),
        &sgr("38;5;4"),
        truncate_to_width(&banner_geometry_row(cols, rows), cols),
        &sgr("0"),
    ]
    .concat();
    for row in 2..=rows {
        out += &csi("1", 'B');
        out.push('\r');
        match row {
            2 => out += truncate_to_width(&banner_style_row(Style::Claude, seq), cols),
            3 => {
                out += &csi("2", 'C');
                let name = truncate_to_width("session.log", cols);
                out += &hyperlink("file:///tmp/attn-probe/session.log", name);
            }
            _ => out += &fill_row(cols, rows, seq, row),
        }
    }
    out += RESTORE_CURSOR;
    out += &private_mode(true, &["25"]);
    out += &private_mode(false, &["2026"]);
    out
}

pub(super) fn on_resize() -> String {
    private_mode(true, &MOUSE_MODES) + ERASE_SCREEN
}

pub(super) fn teardown() -> String {
    [
        private_mode(false, &["2026"]),
        private_mode(false, &MOUSE_MODES),
        private_mode(false, &["1004", "2004", "2031"]),
        private_mode(true, &["25"]),
        private_mode(false, &["1049"]),
    ]
    .concat()
}
