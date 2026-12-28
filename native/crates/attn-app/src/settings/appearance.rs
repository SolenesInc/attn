use std::collections::BTreeMap;

use attn_protocol::SetSettingMessage;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Choices, Inline, SettingGroup, SettingItem, swatches};
use attn_ui::colors::{SCHEMES, has_overrides};
use attn_ui::system::{Button, Choice, Look, stepper};
use rune::{El, Tx};

use super::autosave::Codec;
use super::controls::{NumberRow, segmented, setting_switch};
use crate::State;
use crate::action::Action;
use crate::block_width;
use crate::desktop::{HOLD_OPENS_OVERVIEW, TileLook};
use crate::hints;
use crate::sidebar::width;

pub(super) const NARROWEST_TILE_COLS: &str = "narrowest_tile_cols";
const THEME: &str = "theme";
const ID_LABELS: &[(&str, &str)] = &[
    (hints::LANTERN, "Lantern"),
    (hints::NAME_IN_PLACE, "Name in place"),
];
const COLOR_SCHEME: &str = "color_scheme";
const COLOR_OVERRIDES: &str = "color_overrides";
const UI_SCALE: &str = "uiScale";
const GARDEN_SCALE: &str = "gardenScale";
const MIN_SCALE: f32 = 0.7;
pub(crate) const MAX_SCALE: f32 = 1.5;
const SCALE_STEP: f32 = 0.1;

fn stored_scale(settings: &BTreeMap<String, String>, key: &str) -> Option<f32> {
    settings
        .get(key)?
        .parse::<f32>()
        .ok()
        .filter(|s| (MIN_SCALE..=MAX_SCALE).contains(s))
}

pub(crate) fn text_scale(settings: &BTreeMap<String, String>) -> f32 {
    stored_scale(settings, UI_SCALE).unwrap_or(1.0)
}

pub(crate) fn garden_scale(settings: &BTreeMap<String, String>) -> f32 {
    stored_scale(settings, GARDEN_SCALE).unwrap_or_else(|| text_scale(settings))
}

fn tenths(scale: f32) -> f32 {
    (scale * 10.0).round() / 10.0
}

fn clamp(scale: f32) -> f32 {
    tenths(scale).clamp(MIN_SCALE, MAX_SCALE)
}

fn store(state: &State, key: &str, value: String) {
    let _ = state.daemon.send(&SetSettingMessage {
        key: key.into(),
        value,
        ..SetSettingMessage::new()
    });
}

pub(crate) fn choose_color_scheme(state: &State, id: &str) {
    store(state, COLOR_SCHEME, id.to_owned());
}

pub(super) fn step_ui_scale(state: &mut State, action: &Action, _: &mut Tx) {
    if let Some(message) = ui_scale_step(&state.facts.settings, action) {
        let _ = state.daemon.send(&message);
    }
}

pub(crate) fn ui_scale_step(
    settings: &BTreeMap<String, String>,
    action: &Action,
) -> Option<SetSettingMessage> {
    let scale = text_scale(settings);
    let next = match action {
        Action::UiIncreaseFontSize => clamp(scale + SCALE_STEP),
        Action::UiDecreaseFontSize => clamp(scale - SCALE_STEP),
        _ => 1.0,
    };
    (next != scale).then(|| SetSettingMessage {
        key: UI_SCALE.into(),
        value: format_scale(next),
        ..SetSettingMessage::new()
    })
}

fn format_scale(scale: f32) -> String {
    let rounded = tenths(scale);
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded}")
    }
}

fn garden_step(state: &mut State, by: f32) {
    let from = garden_scale(&state.facts.settings);
    store(state, GARDEN_SCALE, format_scale(clamp(from + by)));
}

fn percent(scale: f32) -> String {
    format!("{}%", (scale * 100.0).round() as i64)
}

fn choose_theme(state: &mut State, theme: &'static str, _: &mut Tx) {
    store(state, THEME, theme.into());
}

fn scheme_colors(t: &Tokens) -> [rune::Color; 7] {
    [
        t.bg_app,
        t.bg_panel,
        t.text_primary,
        t.accent,
        t.brand,
        t.state_working,
        t.state_waiting,
    ]
}

fn color_schemes(state: &State, t: &Tokens) -> Block {
    let chosen = crate::color_scheme(&state.facts.settings).id;
    let n = SCHEMES.len();
    Choices::new("settings.color-schemes", "Color scheme")
        .options(SCHEMES.iter().enumerate().map(|(i, scheme)| {
            let id = scheme.id;
            Choice::new(format!("settings.color-scheme.{id}"), scheme.name.clone())
                .leading(swatches(scheme_colors(&scheme.colors(t.dark).ui), t))
                .chosen(id == chosen)
                .build((i, n), t, move |state: &mut State, _: &mut Tx| {
                    choose_color_scheme(state, id)
                })
        }))
        .build()
}

fn custom_colors(state: &State, t: &Tokens) -> Option<SettingItem> {
    let overrides = state
        .facts
        .settings
        .get(COLOR_OVERRIDES)
        .map_or("", String::as_str);
    has_overrides(overrides).then(|| {
        SettingItem::new(
            "settings.color-overrides",
            "Custom colors",
            Button::new("Reset")
                .on_press(|state: &mut State, _: &mut Tx| {
                    store(state, COLOR_OVERRIDES, String::new())
                })
                .build(t)
                .key("settings.color-overrides.reset")
                .label("Reset"),
        )
    })
}

fn scale_control(
    key: &str,
    what: &str,
    value: String,
    t: &Tokens,
    down: fn(&mut State, &mut Tx),
    up: fn(&mut State, &mut Tx),
    reset: Option<(&'static str, Press)>,
) -> El {
    Inline::loose()
        .child(El::from(stepper(
            &format!("settings.scale.{key}"),
            &format!("{what} font size"),
            value,
            false,
            t,
            down,
            up,
        )))
        .children(reset.map(|(label, press)| {
            El::from(
                Button::new(label)
                    .look(Look::Quiet)
                    .on_press(press)
                    .build(t)
                    .key(format!("settings.scale.{key}.reset"))
                    .label(label),
            )
        }))
}

type Press = fn(&mut State, &mut Tx);

const THEMES: &[(&str, &str)] = &[("dark", "Dark"), ("light", "Light"), ("system", "System")];
const TILE_LOOKS: &[(&str, &str)] = &[("islands", "Islands"), ("flush", "Flush")];

fn reset_ui_scale(state: &mut State, tx: &mut Tx) {
    run(state, Action::UiResetFontSize, tx);
}

fn match_app(state: &mut State, _: &mut Tx) {
    store(state, GARDEN_SCALE, String::new());
}

fn run(state: &mut State, action: Action, tx: &mut Tx) {
    crate::dispatch(state, action, tx);
}

fn theme(state: &State, t: &Tokens) -> Block {
    let theme = match state.facts.settings.get(THEME).map(String::as_str) {
        Some("light") => "light",
        Some("system") => "system",
        _ => "dark",
    };
    SettingGroup::new("settings.block.theme", "Theme")
        .row(SettingItem::new(
            "settings.row.theme",
            "Appearance",
            segmented(THEME, "Theme preference", THEMES, theme, t, choose_theme),
        ))
        .row(SettingItem::stacked(
            "settings.row.color-schemes",
            "Color scheme",
            color_schemes(state, t),
        ))
        .rows(custom_colors(state, t))
        .build(t)
}

fn font_size(state: &State, t: &Tokens) -> Block {
    let settings = &state.facts.settings;
    let scale = text_scale(settings);
    let garden = stored_scale(settings, GARDEN_SCALE);
    let keys = |action: &Action| {
        state
            .keymap
            .binding(action)
            .map(|b| state.keymap.label(b))
            .unwrap_or_default()
    };
    let (inc, dec) = (
        keys(&Action::UiIncreaseFontSize),
        keys(&Action::UiDecreaseFontSize),
    );
    let app_copy = if !inc.is_empty() && !dec.is_empty() {
        format!("{inc} / {dec}")
    } else {
        String::new()
    };
    SettingGroup::new("settings.block.font-size", "Text size")
        .row(
            SettingItem::new(
                "settings.row.scale.app",
                "App",
                scale_control(
                    "app",
                    "app",
                    percent(scale),
                    t,
                    |s, tx| run(s, Action::UiDecreaseFontSize, tx),
                    |s, tx| run(s, Action::UiIncreaseFontSize, tx),
                    (scale != 1.0).then_some(("Reset", reset_ui_scale as Press)),
                ),
            )
            .copy(app_copy),
        )
        .row(SettingItem::new(
            "settings.row.scale.garden",
            "The garden",
            scale_control(
                "garden",
                "garden",
                garden.map_or_else(|| "Match app".to_owned(), percent),
                t,
                |s, _| garden_step(s, -SCALE_STEP),
                |s, _| garden_step(s, SCALE_STEP),
                garden
                    .is_some()
                    .then_some(("Match app", match_app as Press)),
            ),
        ))
        .build(t)
}

fn choose_id_labels(state: &mut State, drawing: &'static str, _: &mut Tx) {
    store(state, hints::DRAWING, drawing.into());
}

fn choose_tile_look(state: &mut State, name: &'static str, tx: &mut Tx) {
    if let Some(look) = TileLook::ALL.into_iter().find(|look| look.name() == name) {
        run(state, Action::SetTileLook { look }, tx);
    }
}

fn tile_look(state: &State, t: &Tokens) -> Option<SettingItem> {
    crate::home::desktop_enabled(&state.facts.settings).then(|| {
        SettingItem::new(
            "settings.row.tile-look",
            "Tile look",
            segmented(
                "tile-look",
                "Tile look",
                TILE_LOOKS,
                TileLook::chosen().name(),
                t,
                choose_tile_look,
            ),
        )
        .copy("Home always uses islands.")
    })
}

fn layout(state: &State, t: &Tokens) -> Block {
    let draft = state.window.settings.autosave.draft(width::SETTING);
    let default_width = (width::DEFAULT as i64).to_string();
    let use_default = (!draft.is_empty() && draft != default_width).then(|| {
        El::from(
            Button::new("Use default")
                .look(Look::Quiet)
                .on_press(|state: &mut State, tx: &mut Tx| {
                    super::autosave::apply(state, width::SETTING, "", tx)
                })
                .build(t)
                .key("settings.sidebar-width.default")
                .label("Use default"),
        )
    });
    SettingGroup::new("settings.block.layout", "Layout")
        .rows(tile_look(state, t))
        .row(
            NumberRow::new(NARROWEST_TILE_COLS, "Narrowest tile", 1.0)
                .unit("cols")
                .build(state, t),
        )
        .row(
            NumberRow::new(width::SETTING, "Sidebar width", 1.0)
                .placeholder(&default_width)
                .unit("px")
                .action(use_default)
                .build(state, t),
        )
        .build(t)
}

pub(super) const BLOCK_WIDTH: Codec = Codec {
    actual: |settings, _| block_width::typed(settings),
    serialize: |_, draft| Ok(draft.trim().to_owned()),
};

fn documents(state: &State, t: &Tokens) -> Block {
    SettingGroup::new("settings.block.documents", "Documents")
        .row(
            SettingItem::new(
                "settings.row.document-block-width",
                "Wide blocks",
                segmented(
                    block_width::SETTING,
                    "Wide blocks",
                    block_width::STEPS,
                    block_width::step(&state.facts.settings),
                    t,
                    |state, step, _| store(state, block_width::SETTING, step.to_owned()),
                ),
            )
            .copy("Tables, diagrams, pictures, and code."),
        )
        .row(
            NumberRow::new(block_width::SETTING, "Custom width", 20.0)
                .placeholder("Full")
                .unit("pt")
                .build(state, t),
        )
        .build(t)
}

fn navigation(state: &State, t: &Tokens) -> Block {
    const OVERVIEW_TITLE: &str = "Hold tile-move keys to open desktop overview";
    const VIM_TITLE: &str = "Read documents with vim keys";
    let id_keys = state
        .keymap
        .binding(&Action::TerminalLabelIds)
        .map(|b| format!("Labels show while you hold {}.", state.keymap.label(b)))
        .unwrap_or_default();
    SettingGroup::new("settings.block.navigation", "Navigation")
        .row(
            SettingItem::new(
                "settings.row.id-labels",
                "ID labels",
                segmented(
                    hints::DRAWING,
                    "Label style",
                    ID_LABELS,
                    hints::drawing(&state.facts.settings),
                    t,
                    choose_id_labels,
                ),
            )
            .copy(id_keys),
        )
        .row(
            SettingItem::new(
                "settings.row.hold-opens-overview",
                OVERVIEW_TITLE,
                setting_switch(state, HOLD_OPENS_OVERVIEW, OVERVIEW_TITLE, t),
            )
            .copy("Opens the overview when stepping off screen; release to go there."),
        )
        .row(
            SettingItem::new(
                "settings.row.vim-mode",
                VIM_TITLE,
                setting_switch(state, crate::vim::SETTING, VIM_TITLE, t),
            )
            .copy("Scroll and move lists with hjkl. Press / to search."),
        )
        .build(t)
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    vec![
        theme(state, t),
        font_size(state, t),
        documents(state, t),
        layout(state, t),
        navigation(state, t),
    ]
}
