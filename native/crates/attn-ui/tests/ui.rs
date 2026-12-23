pub(crate) fn no_system_fonts() {
    rune::text::set_system_fonts(false);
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
