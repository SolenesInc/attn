static MONO: &[u8] = include_bytes!("../fonts/IBMPlexMono-Regular.ttf");

pub(crate) fn no_system_fonts() {
    rune::text::without_system_fonts(MONO);
}

mod ui {
    mod chrome_rules;
    mod components;
    mod floating;
    mod ownership_rules;
    mod panel_rules;
    mod rules;
    mod settings_rules;
}
