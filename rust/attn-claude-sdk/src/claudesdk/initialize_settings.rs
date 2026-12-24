use std::collections::HashSet;

use super::opt::{Obj, Raw, Record, parse, to_raw};
use super::{
    DELIVERY_ARGV, DELIVERY_INITIALIZE, Error, Options, Skills, json_stringify, optional,
    plugins_by_initialize, skills_of,
};

pub(super) fn init_agents(o: &Options) -> Option<Raw> {
    optional(&o.agents)
}

pub(super) fn init_plugins(o: &Options) -> Option<Raw> {
    plugins_by_initialize(o).then(|| to_raw(&o.plugins))
}

pub(super) fn init_settings(o: &Options) -> Option<Raw> {
    if !settings_by_initialize(o) {
        return None;
    }
    optional(&flag_settings(o).inline)
}

pub(super) fn init_skills(o: &Options) -> Option<Raw> {
    match skills_of(o) {
        Some(Skills::Named(names)) => Some(to_raw(&names)),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct SettingsLayer {
    pub path: String,
    pub inline: Option<Record<Raw>>,
    pub text: String,
}

pub(super) fn settings_applied(answer: Option<&Raw>) -> bool {
    answer
        .and_then(|a| Obj::read(a.get()))
        .and_then(|a| a.checked::<bool>("settings_applied"))
        == Some(true)
}

pub(super) fn settings_by_initialize(o: &Options) -> bool {
    o.settings_delivery.as_deref().unwrap_or(DELIVERY_ARGV) == DELIVERY_INITIALIZE
        && flag_settings(o).inline.is_some()
}

pub(super) fn flag_settings(o: &Options) -> SettingsLayer {
    read_flag_settings(o).unwrap_or_default()
}

pub(super) fn refuse_flag_settings(o: &Options) -> Result<(), Error> {
    read_flag_settings(o).map(|_| ())
}

fn refused(option: &str, reason: String) -> Error {
    Error::Option {
        option: option.into(),
        reason,
    }
}

fn path_with_sandbox() -> Error {
    refused(
        "sandbox",
        "a settings file path cannot be combined with the sandbox option".into(),
    )
}

fn read_flag_settings(o: &Options) -> Result<SettingsLayer, Error> {
    let folded = extra_args_settings(o).map(|text| to_raw(&text));
    let settings = folded.as_ref().or(o.settings.as_ref());
    let sandbox = o.sandbox.as_ref();
    let mut layer = SettingsLayer::default();
    if let Some(raw) = settings {
        let mut text = String::new();
        if let Ok(word) = parse::<Option<String>>(raw.get()) {
            text = word.unwrap_or_default();
            if !inline_json(&text) {
                if sandbox.is_some() {
                    return Err(path_with_sandbox());
                }
                layer.path = text;
                return Ok(layer);
            }
        }
        let object = if text.is_empty() {
            raw.get()
        } else {
            text.as_str()
        };
        match parse::<Record<Raw>>(object) {
            Ok(inline) => layer.inline = Some(inline),
            Err(e) if text.is_empty() => {
                return Err(refused(
                    "settings",
                    format!("settings do not parse as a JSON object: {e}"),
                ));
            }
            Err(_) => {
                if sandbox.is_some() {
                    return Err(path_with_sandbox());
                }
                layer.path = text;
                return Ok(layer);
            }
        }
        layer.text = json_stringify(object);
        if !text.is_empty() && sandbox.is_none() {
            layer.text = text;
        }
    }
    if let Some(sandbox) = sandbox {
        let option: Record<Raw> = parse(sandbox.get())
            .map_err(|e| refused("sandbox", format!("sandbox is not a JSON object: {e}")))?;
        let mut inline = layer.inline.take().unwrap_or_default();
        let base = sandbox_object(inline.get("sandbox")).unwrap_or_default();
        let merged = merge_sandbox(
            base.clone(),
            with_fail_if_unavailable(option.clone(), &base),
            "",
        );
        inline.set("sandbox", to_raw(&sandbox_exceptions(merged, &option)));
        layer.text = json_stringify(to_raw(&inline).get());
        layer.inline = Some(inline);
    }
    Ok(layer)
}

/// An extraArgs settings object that the sandbox option merges into, so that the CLI gets one --settings
/// (settings/sandbox-merge-drops).
pub(super) fn extra_args_settings(o: &Options) -> Option<String> {
    if o.settings.is_some() || o.sandbox.is_none() {
        return None;
    }
    let text = o.extra_args.as_ref()?.get("settings")?.get()?;
    let object = parse::<Record<Raw>>(text).is_ok();
    (inline_json(text) && object).then(|| text.clone())
}

fn inline_json(s: &str) -> bool {
    let s = s.trim();
    s.starts_with('{') && s.ends_with('}')
}

fn is_true(value: Option<&Raw>) -> bool {
    value.is_some_and(|v| v.get() == "true")
}

fn with_fail_if_unavailable(mut option: Record<Raw>, base: &Record<Raw>) -> Record<Raw> {
    if is_true(option.get("enabled"))
        && !option.contains("failIfUnavailable")
        && !base.contains("failIfUnavailable")
    {
        option.push("failIfUnavailable", to_raw(&true));
    }
    option
}

const SANDBOX_COMBINED_LISTS: [&str; 9] = [
    "filesystem.ask",
    "filesystem.deny",
    "filesystem.denyRead",
    "filesystem.denyWrite",
    "network.deniedDomains",
    "network.ask",
    "network.deny",
    "credentials.files",
    "credentials.envVars",
];

const SANDBOX_REPLACED_WHOLE: [&str; 2] = ["ripgrep", "network.tlsTerminate"];

fn merge_sandbox(base: Record<Raw>, option: Record<Raw>, path: &str) -> Record<Raw> {
    let mut merged = base;
    for (key, mut value) in option.0 {
        let at = if path.is_empty() {
            key.clone()
        } else {
            format!("{path}.{key}")
        };
        if let Some(old) = merged.get(&key) {
            if SANDBOX_COMBINED_LISTS.contains(&at.as_str())
                && sandbox_is_list(old)
                && sandbox_is_list(&value)
            {
                value = sandbox_combine(old, &value);
            } else if !SANDBOX_REPLACED_WHOLE.contains(&at.as_str())
                && let Some(old) = sandbox_object(Some(old))
                && let Some(new) = sandbox_object(Some(&value))
            {
                value = to_raw(&merge_sandbox(old, new, &at));
            }
        }
        merged.set(&key, value);
    }
    merged
}

/// Drops the settings values that would undo a restriction the option sets (settings/sandbox-merge-exceptions,
/// settings/sandbox-merge-drops). A value the option sets itself stays.
fn sandbox_exceptions(mut merged: Record<Raw>, option: &Record<Raw>) -> Record<Raw> {
    let option_fs = sandbox_object(option.get("filesystem")).unwrap_or_default();
    let option_net = sandbox_object(option.get("network")).unwrap_or_default();
    let credentials = sandbox_object(option.get("credentials")).unwrap_or_default();
    let confines = option.contains("filesystem")
        || !sandbox_entries(credentials.get("files")).is_empty()
        || credentials
            .get("preset")
            .is_some_and(|p| p.get() == r#""standard""#);
    if confines {
        sandbox_drop(&mut merged, option, &["limits"]);
    }
    sandbox_edit(&mut merged, "filesystem", |fs| {
        if confines {
            sandbox_drop(fs, &option_fs, &["disabled"]);
        }
        if sandbox_sets_any(&option_fs, &["allow", "allowWrite"]) {
            sandbox_drop(fs, &option_fs, &["allow", "allowWrite"]);
        }
        if !option_fs.contains("allowRead") {
            sandbox_allow_read(fs, &option_fs);
        }
    });
    sandbox_edit(&mut merged, "network", |network| {
        if sandbox_sets_any(&option_net, &["allow", "allowedDomains"]) {
            sandbox_drop(network, &option_net, &["allow", "allowedDomains"]);
        }
        if sandbox_sets_any(&option_net, &["allow", "allowedDomains", "deniedDomains"])
            || is_true(option_net.get("strictAllowlist"))
        {
            sandbox_drop(
                network,
                &option_net,
                &["httpProxyPort", "socksProxyPort", "trustGitOverSsh"],
            );
        }
    });
    merged
}

/// Drops, when the option closes a path to reads, each settings allowRead entry at or inside such a path, an entry whose
/// wildcard's folder holds one, and each relative entry (settings/sandbox-merge-ask).
fn sandbox_allow_read(fs: &mut Record<Raw>, option_fs: &Record<Raw>) {
    let mut closed = sandbox_strings(option_fs.get("denyRead"));
    for list in ["deny", "ask"] {
        closed.extend(sandbox_closed_to_reads(option_fs.get(list)));
    }
    let Some(allow) = fs.get("allowRead") else {
        return;
    };
    if closed.is_empty() {
        return;
    }
    let kept: Vec<Raw> = sandbox_entries(Some(allow))
        .into_iter()
        .filter(|entry| {
            parse::<Option<String>>(entry.get()).map_or(true, |p| {
                !allow_read_closed(&p.unwrap_or_default(), &closed)
            })
        })
        .collect();
    fs.set("allowRead", to_raw(&kept));
}

/// The paths of a deny or ask list. An entry is a path or an object whose path is one or a list, and one with access
/// write leaves reads alone.
fn sandbox_closed_to_reads(raw: Option<&Raw>) -> Vec<String> {
    let mut paths = Vec::new();
    for entry in sandbox_entries(raw) {
        let object = sandbox_object(Some(&entry));
        let (path, access) = match &object {
            Some(object) => (
                object.get("path").unwrap_or(&entry),
                object
                    .get("access")
                    .and_then(|a| parse::<String>(a.get()).ok())
                    .unwrap_or_default(),
            ),
            None => (&entry, String::new()),
        };
        if access == "write" {
            continue;
        }
        match parse::<Option<String>>(path.get()) {
            Ok(one) => paths.push(one.unwrap_or_default()),
            Err(_) => paths.extend(sandbox_strings(Some(path))),
        }
    }
    paths
}

fn allow_read_closed(entry: &str, closed: &[String]) -> bool {
    if !entry.starts_with('/') && !entry.starts_with('~') {
        return true;
    }
    let mut folder = clean(entry);
    let wildcard = folder.find(['*', '?', '[']);
    if let Some(wildcard) = wildcard {
        let parent = folder.get(..wildcard).and_then(|head| head.rfind('/'));
        folder.truncate(parent.unwrap_or(0));
    }
    closed.iter().any(|c| {
        let c = match c.strip_suffix("/**") {
            Some(tree) => format!("{tree}/"),
            None => c.clone(),
        };
        let c = clean(&c);
        path_within(&folder, &c) || wildcard.is_some() && path_within(&c, &folder)
    })
}

/// Go's path.Clean.
pub(crate) fn clean(path: &str) -> String {
    let rooted = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            ".." if rooted => {}
            part => parts.push(part),
        }
    }
    let joined = parts.join("/");
    if rooted {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

fn path_within(p: &str, dir: &str) -> bool {
    let tree = format!("{}/", dir.strip_suffix('/').unwrap_or(dir));
    p == dir || p.starts_with(&tree)
}

fn sandbox_edit(r: &mut Record<Raw>, key: &str, edit: impl FnOnce(&mut Record<Raw>)) {
    let Some(mut sub) = sandbox_object(r.get(key)) else {
        return;
    };
    edit(&mut sub);
    r.set(key, to_raw(&sub));
}

fn sandbox_sets_any(option: &Record<Raw>, keys: &[&str]) -> bool {
    keys.iter().any(|key| option.contains(key))
}

fn sandbox_drop(r: &mut Record<Raw>, option: &Record<Raw>, keys: &[&str]) {
    r.0.retain(|(key, _)| option.contains(key) || !keys.contains(&key.as_str()));
}

fn sandbox_entries(raw: Option<&Raw>) -> Vec<Raw> {
    raw.and_then(|raw| parse::<Vec<Raw>>(raw.get()).ok())
        .unwrap_or_default()
}

fn sandbox_strings(raw: Option<&Raw>) -> Vec<String> {
    sandbox_entries(raw)
        .iter()
        .map(|entry| parse::<String>(entry.get()).unwrap_or_default())
        .collect()
}

fn sandbox_object(raw: Option<&Raw>) -> Option<Record<Raw>> {
    raw.and_then(|raw| parse(raw.get()).ok())
}

fn sandbox_is_list(raw: &Raw) -> bool {
    raw.get().starts_with('[')
}

/// Puts b's entries after a's and keeps the first of equal strings; equal objects all stay (settings/sandbox-merge-ask).
fn sandbox_combine(a: &Raw, b: &Raw) -> Raw {
    let mut seen = HashSet::new();
    let mut entries = sandbox_entries(Some(a));
    entries.extend(sandbox_entries(Some(b)));
    entries.retain(|entry| match parse::<Option<String>>(entry.get()) {
        Ok(text) => seen.insert(text.unwrap_or_default()),
        Err(_) => true,
    });
    to_raw(&entries)
}
