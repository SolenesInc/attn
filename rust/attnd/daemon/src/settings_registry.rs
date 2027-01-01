//! What a new value of a setting must be, and what a setting says now.

use std::collections::BTreeMap;
use std::sync::Arc;

use attn_foundation::launchenv::look_path;
use attn_foundation::setting::{Class, Kind, Setting};
use attn_foundation::{colors, config, setting};
use attn_modules::modules::valid_name;
use attn_rt::files;
use attn_rt::files::{Fs, Outside};
use attn_rt::golang::text::{os_error, to_lower};
use attn_rt::golang::url::Url;
use attn_rt::golang::{filepath, quote};
use serde::de::IgnoredAny;
use serde_json::Value;

use crate::prelude::*;
use attnd_base::daemon::settings_registry::{
    CONTEXT_WINDOW_CAPS, check_bounded_int, in_home, lookup_setting, normalize_external_root,
    whole, within,
};
use attnd_base::documents::notebook::expand_notebook_root;
use attnd_base::monitor::calls::{AUTO_SETTLE_ARM_SECONDS, AUTO_SETTLE_COUNTDOWN_SECONDS};
use attnd_base::sessions::harness_executable::why_no_executable;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const DESTINATION_NEW_WORKTREE: &str = "new_worktree";

const DESTINATION_MAIN_REPO: &str = "main_repo";

const DEFAULT_NARROWEST_TILE_COLS: i64 = 66;

const DEFAULT_SIDEBAR_WIDTH_PX: i64 = 240;

const SIDEBAR_WIDTHS_PX: (i64, i64) = (200, 600);
const DOCUMENT_BLOCK_WIDTHS_PT: (i64, i64) = (320, 4000);

const WORKTREE_CLEANUP_IDLE_DAYS: (i64, i64) = (1, 365);
const CONVERSATION_SEARCH_DAYS: (i64, i64) = (1, 365);

/// A check that needs nothing but the value.
pub fn check_text(
    f: &mut Features,
    setting: &'static Setting,
    check: fn(&str) -> Result<(), String>,
) {
    f.setting_check(setting, move |_, _, value| async move { check(&value) });
}

/// A check that looks at the machine's files.
fn check_files(
    f: &mut Features,
    setting: &'static Setting,
    check: fn(&Outside, &str, &str) -> Result<(), String>,
) {
    f.setting_check(setting, move |_, key, value| async move {
        files::outside(move |fs| check(fs, &key, &value)).await
    });
}

pub fn register(f: &mut Features) {
    super::desktop_audio_settings::register(f);
    check_text(f, &setting::AUTO_SETTLE_ARM_SECONDS, |value| {
        check_auto_settle_seconds("auto-settle delay", value, AUTO_SETTLE_ARM_SECONDS)
    });
    check_text(f, &setting::AUTO_SETTLE_COUNTDOWN_SECONDS, |value| {
        check_auto_settle_seconds(
            "auto-settle countdown",
            value,
            AUTO_SETTLE_COUNTDOWN_SECONDS,
        )
    });
    check_text(f, &setting::BROWSER_FAVORITES, check_browser_favorites);
    check_text(f, &setting::COLOR_OVERRIDES, |value| {
        keyed(&setting::COLOR_OVERRIDES, colors::check_overrides(value))
    });
    check_text(f, &setting::COLOR_SCHEME, |value| {
        keyed(&setting::COLOR_SCHEME, colors::check_scheme(value))
    });
    check_text(
        f,
        &setting::DEFAULT_TERMINAL_CONTEXT_CAP,
        check_context_window_cap,
    );
    check_files(f, &setting::EDITOR_EXECUTABLE, |fs, _, value| {
        check_editor(fs, value)
    });
    check_text(f, &setting::GARDEN_SCALE, |value| match value.trim() {
        "" => Ok(()),
        _ => check_scale(value),
    });
    check_text(
        f,
        &setting::HEADLESS_CONTEXT_WINDOW_CAP,
        check_context_window_cap,
    );
    check_text(
        f,
        &setting::DOCUMENT_BLOCK_WIDTH,
        check_document_block_width,
    );
    check_text(f, &setting::ID_LABELS, |value| match value {
        "lantern" | "name" => Ok(()),
        _ => Err(format!(
            "invalid id labels: {value} (must be lantern or name)"
        )),
    });
    check_text(f, &setting::KEYBINDINGS_CONFIG, check_keybindings);
    check_text(f, &setting::MODULE_KEYS, check_module_keys);
    check_text(f, &setting::NARROWEST_TILE_COLS, check_narrowest_tile_cols);
    f.setting_check(&setting::NEW_SESSION_AGENT, |d, _, value| async move {
        let agent = to_lower(&value).trim().to_string();
        match agent.is_empty() || d.knows_harness(&agent) {
            true => Ok(()),
            false => Err(format!("unknown agent: {value}")),
        }
    });
    check_text(
        f,
        &setting::NEW_SESSION_DESTINATION,
        check_new_session_destination,
    );
    check_files(f, &setting::NOTEBOOK_ROOT, |fs, key, value| {
        check_notebook_root(fs, key, value)
    });
    check_files(f, &setting::PROJECTS_DIRECTORY, |fs, _, value| {
        check_projects_directory(fs, value)
    });
    check_text(f, &setting::SIDEBAR_WIDTH, check_sidebar_width);
    check_text(f, &setting::THEME, |value| match value {
        "dark" | "light" | "system" => Ok(()),
        _ => Err(format!(
            "invalid theme: {value} (must be dark, light, or system)"
        )),
    });
    check_text(f, &setting::UI_SCALE, check_scale);
    check_text(f, &setting::WORKTREE_CLEANUP_IDLE_DAYS, |value| {
        check_bounded_int(
            "worktree cleanup idle days",
            value,
            WORKTREE_CLEANUP_IDLE_DAYS,
        )
    });
    check_text(f, &setting::CONVERSATION_SEARCH_DAYS, |value| {
        check_bounded_int("conversation search days", value, CONVERSATION_SEARCH_DAYS)
    });
    for executable in [
        &setting::CHAT_EXECUTABLE,
        &setting::CLAUDE_TERMINAL_EXECUTABLE,
        &setting::CODEX_TERMINAL_EXECUTABLE,
        &setting::TERMINAL_EXECUTABLE,
    ] {
        f.setting_check(executable, |d, _, value| async move {
            if value.trim().is_empty() {
                return Ok(());
            }
            let found = d.machine_executable(&value).await;
            found
                .map(|_| ())
                .map_err(|err| format!("executable not found: {err}"))
        });
    }
}

fn keyed(setting: &Setting, checked: Result<(), String>) -> Result<(), String> {
    checked.map_err(|err| format!("{setting}: {err}"))
}

pub fn writable_setting(key: &str) -> Result<&'static Setting, String> {
    let spec = lookup_setting(key).ok_or_else(|| format!("unknown setting: {key}"))?;
    if spec.is_family() && spec.key == key {
        return Err(format!(
            "setting {key} requires a concrete key; replace its placeholders"
        ));
    }
    if !spec.set_by.is_empty() {
        return Err(format!("setting {key} is set with {}", spec.set_by));
    }
    if spec.read_only() {
        return Err(format!("setting {key} is read-only"));
    }
    Ok(spec)
}

fn check_boolean(value: &str) -> Result<(), String> {
    match to_lower(value).trim() {
        "true" | "false" => Ok(()),
        _ => Err(format!("invalid boolean value: {value}")),
    }
}

fn bounded_int(value: &str, fallback: i64, bounds: (i64, i64)) -> i64 {
    whole(value)
        .filter(|number| within(*number, bounds))
        .unwrap_or(fallback)
}

fn check_narrowest_tile_cols(value: &str) -> Result<(), String> {
    if value.trim().is_empty() || whole(value).is_some_and(|cols| cols >= 1) {
        return Ok(());
    }
    Err(format!(
        "{} must be a positive whole number, got {}",
        setting::NARROWEST_TILE_COLS,
        quote(value)
    ))
}

pub fn narrowest_tile_cols(value: &str) -> i64 {
    bounded_int(value, DEFAULT_NARROWEST_TILE_COLS, (1, i64::MAX))
}

fn check_document_block_width(value: &str) -> Result<(), String> {
    let named = matches!(value.trim(), "" | "narrow" | "medium" | "wide" | "full");
    if named || whole(value).is_some_and(|points| within(points, DOCUMENT_BLOCK_WIDTHS_PT)) {
        return Ok(());
    }
    Err(format!(
        "{} must be narrow, medium, wide, full or a whole number from {} to {}, got {}",
        setting::DOCUMENT_BLOCK_WIDTH,
        DOCUMENT_BLOCK_WIDTHS_PT.0,
        DOCUMENT_BLOCK_WIDTHS_PT.1,
        quote(value)
    ))
}

fn check_sidebar_width(value: &str) -> Result<(), String> {
    if value.trim().is_empty() || whole(value).is_some_and(|px| within(px, SIDEBAR_WIDTHS_PX)) {
        return Ok(());
    }
    Err(format!(
        "{} must be a whole number from {} to {}, got {}",
        setting::SIDEBAR_WIDTH,
        SIDEBAR_WIDTHS_PX.0,
        SIDEBAR_WIDTHS_PX.1,
        quote(value)
    ))
}

pub fn sidebar_width(value: &str) -> i64 {
    bounded_int(value, DEFAULT_SIDEBAR_WIDTH_PX, SIDEBAR_WIDTHS_PX)
}

fn check_auto_settle_seconds(label: &str, value: &str, bounds: (i64, i64)) -> Result<(), String> {
    if value.trim().is_empty() {
        return Ok(());
    }
    let seconds = whole(value)
        .ok_or_else(|| format!("{label} must be a whole number of seconds: {value}"))?;
    match within(seconds, bounds) {
        true => Ok(()),
        false => Err(format!(
            "{label} must be between {} and {} seconds",
            bounds.0, bounds.1
        )),
    }
}

fn check_context_window_cap(value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Ok(());
    }
    let tokens = whole(value)
        .ok_or_else(|| format!("context window cap must be a whole number of tokens: {value}"))?;
    match within(tokens, CONTEXT_WINDOW_CAPS) {
        true => Ok(()),
        false => Err(format!(
            "context window cap must be between {} and {} tokens",
            CONTEXT_WINDOW_CAPS.0, CONTEXT_WINDOW_CAPS.1
        )),
    }
}

fn check_new_session_destination(value: &str) -> Result<(), String> {
    match value.trim() {
        "" | DESTINATION_NEW_WORKTREE | DESTINATION_MAIN_REPO => Ok(()),
        _ => Err(format!(
            "new session destination must be {} or {}: {value}",
            quote(DESTINATION_NEW_WORKTREE),
            quote(DESTINATION_MAIN_REPO)
        )),
    }
}

fn check_scale(value: &str) -> Result<(), String> {
    let scale: f64 = value
        .parse()
        .map_err(|_| format!("invalid scale value: {value}"))?;
    if scale < 0.5 || scale > 2.0 {
        return Err("scale must be between 0.5 and 2.0".into());
    }
    Ok(())
}

pub fn check_choice(name: &str, value: &str, choices: &[&str]) -> Result<(), String> {
    if choices.contains(&value) {
        return Ok(());
    }
    Err(format!(
        "invalid {name}: {value} (must be {})",
        choices.join(", ")
    ))
}

fn check_keybindings(value: &str) -> Result<(), String> {
    if value.trim().is_empty() || serde_json::from_str::<IgnoredAny>(value).is_ok() {
        return Ok(());
    }
    Err("keybindings config must be valid JSON".into())
}

fn check_module_keys(value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Ok(());
    }
    type Keys = BTreeMap<String, Option<BTreeMap<String, Value>>>;
    let keys: Option<Keys> = serde_json::from_str(value).map_err(|err| {
        format!(
            r#"{} is JSON from <module>/<command> to a shortcut, such as {{"tables/export": {{"key": "e", "meta": true}}}}: {err}"#,
            setting::MODULE_KEYS
        )
    })?;
    for named in keys.unwrap_or_default().keys() {
        let (module, command) = named.split_once('/').unwrap_or((named, ""));
        if !valid_name(module) || !valid_name(command) {
            return Err(format!(
                "a module command is <module>/<command>, such as tables/export, not {}",
                quote(named)
            ));
        }
    }
    Ok(())
}

attn_rt::gojson::from_json! {
    struct Favorite {
        url: String,
        name: String,
    }
}

fn check_browser_favorites(value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Ok(());
    }
    let favorites: Option<Vec<Option<Favorite>>> = serde_json::from_str(value).map_err(|err| {
        format!(
            r#"{} is a JSON list of favorites, such as [{{"url": "https://example.com/", "name": "Example"}}]: {err}"#,
            setting::BROWSER_FAVORITES
        )
    })?;
    for favorite in favorites.unwrap_or_default() {
        let Favorite { url, name } = favorite.unwrap_or_default();
        let is_web =
            |page: &Url| !page.host.is_empty() && matches!(page.scheme.as_str(), "http" | "https");
        if !Url::parse(&url).is_ok_and(|page| is_web(&page)) {
            return Err(format!(
                "a favorite's url is an http or https address, not {}",
                quote(&url)
            ));
        }
        if name.trim().is_empty() {
            return Err(format!("the favorite {url} has no name"));
        }
    }
    Ok(())
}

fn check_projects_directory(fs: &Fs, path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("projects directory cannot be empty".into());
    }
    let path = in_home(path)?;
    if !filepath::is_abs(&path) {
        return Err("projects directory must be an absolute path".into());
    }
    match fs.metadata(&path) {
        Ok(info) if info.is_dir() => Ok(()),
        Ok(_) => Err("path exists but is not a directory".into()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            filepath::mkdir_all(fs, &path, 0o755)
                .map_err(|err| format!("cannot create directory: {err}"))
        }
        Err(err) => Err(format!(
            "cannot access directory: stat {path}: {}",
            os_error(&err)
        )),
    }
}

/// The program that a command line begins with, or empty when its quote does not end.
fn command_binary(command: &str) -> &str {
    let Some(quote) = command.chars().next().filter(|c| ['"', '\''].contains(c)) else {
        return command.split_whitespace().next().unwrap_or_default();
    };
    let quoted = command[1..].split_once(quote);
    quoted.map_or("", |(binary, _)| binary)
}

fn check_editor(fs: &Outside, value: &str) -> Result<(), String> {
    let editor = value.trim();
    if editor.is_empty() {
        return Ok(());
    }
    let binary = command_binary(editor);
    if binary.is_empty() {
        return Err("invalid editor command".into());
    }
    match look_path(fs, binary) {
        Some(_) => Ok(()),
        None => Err(format!(
            "executable not found: {}",
            why_no_executable(fs, binary)
        )),
    }
}

fn check_notebook_root(fs: &Fs, key: &str, value: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(());
    }
    let root = expand_notebook_root(value).map_err(|err| format!("{key} {err}"))?;
    if config::harness_notebook_root().is_empty() {
        let root = normalize_external_root(fs, value);
        return root.map(drop).map_err(|err| format!("{key} {err}"));
    }
    if !filepath::is_abs(&root) {
        return Err(format!("{key} must be an absolute path"));
    }
    config::require_within_harness(fs, key, &root)
}

#[methods]
impl Daemon {
    pub async fn check_setting(
        self: &Arc<Self>,
        spec: &'static Setting,
        key: &str,
        value: &str,
    ) -> Result<(), String> {
        let may_be_empty = spec.kind == Kind::Bool || !spec.default.is_empty();
        if value.trim().is_empty() && may_be_empty {
            return Ok(());
        }
        match spec.kind {
            Kind::Bool => check_boolean(value),
            Kind::Checked => self.features.check_setting(self, spec, key, value).await,
            _ => Ok(()),
        }
    }

    pub fn setting_values(&self) -> BTreeMap<String, String> {
        let mut values = self.stored_setting_values();
        setting::fill_defaults(&mut values);
        values
    }

    pub fn stored_setting_values(&self) -> BTreeMap<String, String> {
        let as_shown = |(key, value): (String, String)| (self.wire_setting_key(&key), value);
        let mut values: BTreeMap<String, String> = self
            .store
            .all_settings()
            .into_iter()
            .map(as_shown)
            .collect();
        let status = self.enrollment_status();
        if !status.is_home() {
            values.retain(|key, _| setting::class_of(key) != Class::Home);
            let copied = self.store.copied_settings(status.copied_from());
            values.extend(copied.into_iter().map(as_shown));
        }
        values
    }
}
