use super::{
    CURSOR_QUERY, DEVICE_QUERY, ERASE_LINE, ERASE_SCREEN, Style, banner_geometry_row,
    banner_style_row, csi, cup, fill_row, hyperlink, osc, private_mode, sgr, truncate_to_width,
};

pub(super) fn startup(rows: i32) -> String {
    [
        &private_mode(true, &["1004", "2004"]),
        DEVICE_QUERY,
        CURSOR_QUERY,
        &osc("10", "?"),
        &osc("11", "?"),
        &csi(&format!("1;{rows}"), 'r'),
    ]
    .concat()
}

pub(super) fn frame(cols: i32, rows: i32, seq: i32) -> String {
    let mut out = private_mode(true, &["2026"]) + &private_mode(false, &["25"]);
    for row in 1..=rows {
        out += &cup(row, 1);
        out += ERASE_LINE;
        match row {
            1 => out += truncate_to_width(&banner_geometry_row(cols, rows), cols),
            2 => out += truncate_to_width(&banner_style_row(Style::Codex, seq), cols),
            3 => {
                let name = truncate_to_width("session.log", cols);
                out += &sgr("38;5;2");
                out += &hyperlink("file:///tmp/attn-probe/session.log", name);
                out += &sgr("0");
            }
            _ => out += &fill_row(cols, rows, seq, row),
        }
    }
    out += &private_mode(true, &["25"]);
    out += &private_mode(false, &["2026"]);
    out
}

pub(super) fn on_resize() -> String {
    [CURSOR_QUERY, ERASE_SCREEN].concat()
}

pub(super) fn teardown() -> String {
    [
        private_mode(false, &["2026"]),
        private_mode(true, &["25"]),
        private_mode(false, &["2004", "1004"]),
        csi("", 'r'),
    ]
    .concat()
}
