static MONO: &[u8] = include_bytes!("../fonts/IBMPlexMono-Regular.ttf");

pub(crate) fn no_system_fonts() {
    rune::text::without_system_fonts(MONO);
}

mod ui {
    mod board_rules;
    mod chat_rules;
    mod chrome_rules;
    mod components;
    mod desk_rules;
    mod floating;
    mod ownership_rules;
    mod panel_rules;
    mod reading_rules;
    mod rules;
    mod settings_rules;
    mod tile_rules;
}
