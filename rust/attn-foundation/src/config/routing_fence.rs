use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{filepath, quote};

use super::{
    canonical_runtime_path, config_path, data_dir, data_dir_for_instance, db_path, instance,
    plugin_dir, resolved, socket_path, trimmed_env, ws_port, ws_port_for_instance,
};

pub use attn_protocol::go_values::ROUTING_OVERRIDE_ENV;

const HARNESS_DATA_DIR: &str = "ATTN_HARNESS_DATA_DIR";

struct Route {
    env: &'static str,
    config_key: Option<&'static str>,
    resolved: String,
    expected: String,
}

/// Refuses an environment that names one instance and points at the data of another.
pub fn validate_instance_routing(fs: &Fs) -> Result<(), String> {
    validate_harness_routing(fs)?;
    if !trimmed_env(HARNESS_DATA_DIR).is_empty() {
        return Ok(());
    }
    let instance = instance();
    if instance.is_empty() {
        return Ok(());
    }
    let dir = data_dir_for_instance(&instance);
    let port = ws_port_for_instance(fs, &instance);
    let own = |name: &str| filepath::join(&[&dir, name]);
    let path = |env, config_key, resolved, expected| Route {
        env,
        config_key,
        resolved,
        expected,
    };
    let mut paths = [
        path("ATTN_DATA_DIR", None, data_dir(), dir.clone()),
        path(
            "ATTN_SOCKET_PATH",
            Some("socket_path"),
            socket_path(),
            own("attn.sock"),
        ),
        path("ATTN_DB_PATH", Some("db_path"), db_path(), own("home.db")),
        path("ATTN_CONFIG_PATH", None, config_path(), own("config.json")),
        path("ATTN_PLUGIN_DIR", None, plugin_dir(), own("plugins")),
    ];
    let mut conflicts = Conflicts::default();
    let mut elsewhere = false;
    for route in &mut paths {
        let agree = paths_agree(fs, &route.resolved, &route.expected)
            .map_err(|err| format!("resolve {} for instance {instance}: {err}", route.env))?;
        if agree {
            continue;
        }
        elsewhere |= route.env == "ATTN_DATA_DIR";
        let named = trimmed_env(route.env);
        if !named.is_empty() {
            conflicts.of_env(route.env, &named);
        } else if let Some(key) = route.config_key
            && !elsewhere
        {
            conflicts.of_file(route.env, &route.resolved, key);
        }
    }
    let named = trimmed_env("ATTN_WS_PORT");
    if !named.is_empty() && named != port {
        conflicts.of_env("ATTN_WS_PORT", &named);
    }
    conflicts.refused(&instance, &dir, &port)
}

#[derive(Default)]
struct Conflicts {
    lines: String,
    envs: Vec<&'static str>,
    file: Option<String>,
}

impl Conflicts {
    fn of_env(&mut self, env: &'static str, value: &str) {
        self.lines += &format!("    {env:<16} = {value}\n");
        self.envs.push(env);
    }

    fn of_file(&mut self, env: &'static str, value: &str, key: &str) {
        let file = config_path();
        self.lines += &format!("    {env:<16} = {value} ({key} in {file})\n");
        self.file = Some(file);
    }

    fn refused(self, instance: &str, dir: &str, port: &str) -> Result<(), String> {
        if self.lines.is_empty() {
            return Ok(());
        }
        let mut told = format!(
            "ATTN_INSTANCE={instance} disagrees with the routing this process resolved.\n  instance {instance} is {dir} (port {port}), but:\n{}  An explicit override outranks ATTN_INSTANCE, so this process would act as instance {instance} against another instance's data. Refusing before anything opens it.\n",
            self.lines
        );
        if !self.envs.is_empty() {
            let cleared: String = self.envs.iter().map(|env| format!(" -u {env}")).collect();
            told += &format!(
                "  Fix: env{cleared} ATTN_INSTANCE={instance} <command>\n  Or clear them in your shell: eval \"$(attn instance-env {instance})\"\n"
            );
        }
        if let Some(file) = &self.file {
            told += &format!(
                "  No environment change fixes {file}: edit it, or start the instance over with `attn instance clean {instance}`\n"
            );
        }
        Err(told.trim_end_matches('\n').to_string())
    }
}

fn validate_harness_routing(fs: &Fs) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let raw = trimmed_env(HARNESS_DATA_DIR);
    if raw.is_empty() {
        return Ok(());
    }
    if !filepath::is_abs(&raw) {
        return Err("ATTN_HARNESS_DATA_DIR must be absolute".into());
    }
    let info = fs
        .symlink_metadata(&raw)
        .map_err(|err| PathError::new("lstat", &raw, err))
        .map_err(|err| format!("inspect ATTN_HARNESS_DATA_DIR: {err}"))?;
    if !info.is_dir() || info.permissions().mode() & 0o077 != 0 {
        return Err("ATTN_HARNESS_DATA_DIR must be a direct owner-only directory".into());
    }

    let root = resolved(fs, HARNESS_DATA_DIR, &raw)?;
    let overlaps =
        |other: &str| runtime_path_within(&root, other) || runtime_path_within(other, &root);
    let production = data_dir_for_instance("");
    let production = resolved(fs, "production data directory", &production)?;
    if overlaps(&production) {
        return Err(format!(
            "refusing harness root {} because it overlaps production {}",
            quote(&root),
            quote(&production)
        ));
    }
    let instance = instance();
    if !instance.is_empty() {
        let dir = data_dir_for_instance(&instance);
        let dir = resolved(fs, &format!("instance {instance} data directory"), &dir)?;
        if overlaps(&dir) {
            return Err(format!(
                "refusing harness root {} because it overlaps instance {instance} data directory {}",
                quote(&root),
                quote(&dir)
            ));
        }
    }

    for (label, path) in [
        ("ATTN_DATA_DIR", data_dir()),
        ("ATTN_SOCKET_PATH", socket_path()),
        ("ATTN_DB_PATH", db_path()),
        ("ATTN_CONFIG_PATH", config_path()),
        ("ATTN_PLUGIN_DIR", plugin_dir()),
        ("ATTN_HARNESS_NOTEBOOK_ROOT", harness_notebook_root()),
    ] {
        let path = resolved(fs, &format!("{label} for instance harness"), &path)?;
        check_within(label, &path, &root)?;
    }
    let port = ws_port(fs);
    let taken = ["9849", "29849"].contains(&&port[..])
        || !instance.is_empty() && port == ws_port_for_instance(fs, &instance);
    if taken {
        return Err(format!("refusing instance harness websocket port {port}"));
    }
    Ok(())
}

fn check_within(label: &str, path: &str, root: &str) -> Result<(), String> {
    if runtime_path_within(path, root) {
        return Ok(());
    }
    Err(format!(
        "refusing {label}={} outside instance harness root {}",
        quote(path),
        quote(root)
    ))
}

pub fn data_dir_is_foreign(fs: &Fs) -> Result<bool, PathError> {
    let named = trimmed_env("ATTN_DATA_DIR");
    if named.is_empty() {
        return Ok(false);
    }
    paths_agree(fs, &named, &data_dir_for_instance(&instance())).map(|own| !own)
}

pub fn harness_notebook_root() -> String {
    if trimmed_env(HARNESS_DATA_DIR).is_empty() {
        return String::new();
    }
    filepath::clean(&trimmed_env("ATTN_HARNESS_NOTEBOOK_ROOT"))
}

pub fn require_within_harness(fs: &Fs, label: &str, path: &str) -> Result<(), String> {
    let root = trimmed_env(HARNESS_DATA_DIR);
    if root.is_empty() {
        return Ok(());
    }
    let root = resolved(fs, HARNESS_DATA_DIR, &root)?;
    check_within(label, &resolved(fs, label, path)?, &root)
}

pub(super) fn runtime_path_within(candidate: &str, root: &str) -> bool {
    filepath::rel(root, candidate)
        .is_ok_and(|way| way != ".." && !way.starts_with("../") && !filepath::is_abs(&way))
}

fn paths_agree(fs: &Fs, resolved: &str, expected: &str) -> Result<bool, PathError> {
    Ok(canonical_runtime_path(fs, resolved)? == canonical_runtime_path(fs, expected)?)
}
