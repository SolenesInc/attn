use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{FileType, OpenOptions};
use std::io::{Error as IoError, ErrorKind, Read as _};
use std::os::unix::fs::PermissionsExt;
use std::sync::LazyLock;

use attn_rt::files::Fs;
use attn_rt::golang::filepath::{self, Walk};
use attn_rt::golang::quote;
use attn_rt::golang::text::PathError;
use attn_rt::golang::url::Url;
use attn_transcript::prompts::workflow_skills;
use regex::Regex;
use serde::Serialize;

use super::{Error, Manifest, is_install_name, path_within_dir};
use crate::modules::{self, Executables, Files, PluginModule};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ModuleDeclaration {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct McpServerDeclaration {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundledSkill {
    pub plugin: String,
    pub name: String,
    pub dir: String,
}

fn pattern(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern of a declaration")
}

static MCP_SERVER_NAME: LazyLock<Regex> =
    LazyLock::new(|| pattern("^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$"));
static ENV_VAR_NAME: LazyLock<Regex> = LazyLock::new(|| pattern("^[A-Za-z_][A-Za-z0-9_]*$"));
static HTTP_HEADER: LazyLock<Regex> = LazyLock::new(|| pattern("^[!#$%&'*+\\-.^_`|~0-9A-Za-z]+$"));
static RESERVED_SKILL_NAMES: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    let mut names = HashSet::from(["attn"]);
    names.extend(workflow_skills().iter().map(|skill| skill.name));
    names
});

const LINE_BREAKS_AND_NUL: [char; 3] = ['\r', '\n', '\0'];

impl Manifest {
    pub fn has_process(&self) -> bool {
        !self.plugin.kind.is_empty() && !self.plugin.path.is_empty()
    }

    pub fn declared_surfaces(&self) -> Vec<&'static str> {
        let surfaces = [
            ("mcp", self.mcp_servers.is_empty()),
            ("skills", self.skills.is_empty()),
            ("modules", self.modules.is_empty()),
        ];
        let declared = surfaces.into_iter().filter(|(_, none)| !none);
        declared.map(|(surface, _)| surface).collect()
    }

    pub fn module_source(&self, fs: &Fs, name: &str) -> Result<PluginModule, modules::Error> {
        let Some(declaration) = self.modules.iter().find(|module| module.name == name) else {
            return Err(modules::Error::Other(format!(
                "plugin {} declares no module {}",
                quote(&self.name),
                quote(name)
            )));
        };
        let (files, executables) = read_declared_module_files(fs, &self.dir, declaration)?;
        Ok(PluginModule {
            plugin: self.name.clone(),
            files,
            executables,
        })
    }

    pub fn bundled_skills(&self, fs: &Fs) -> Result<Vec<BundledSkill>, Error> {
        collect_manifest_skills(fs, &self.dir, &self.name, &self.skills)
    }

    pub fn resolved_mcp_command(&self, declaration: &McpServerDeclaration) -> String {
        let command = declaration.command.trim();
        if command.is_empty() || filepath::is_abs(command) || !contains_path_separator(command) {
            return command.to_owned();
        }
        filepath::join(&[&self.dir, command])
    }
}

pub(super) fn validate_declarative(fs: &Fs, manifest: &mut Manifest) -> Result<(), Error> {
    validate_declared_modules(fs, manifest)?;
    validate_declared_skills(fs, manifest)?;
    validate_declared_mcp_servers(fs, manifest)
}

fn validate_declared_modules(fs: &Fs, manifest: &mut Manifest) -> Result<(), Error> {
    let mut seen = HashSet::new();
    for (i, module) in manifest.modules.iter_mut().enumerate() {
        module.name = module.name.trim().to_owned();
        module.path = module.path.trim().to_owned();
        let refused = |why: &str| {
            let name = quote(&module.name);
            Err(Error::new(format!("modules[{i}].name {name} {why}")))
        };
        if !modules::valid_name(&module.name) {
            return refused("is not a valid module name");
        }
        if module.name == modules::RESERVED_NAME {
            return refused("is reserved");
        }
        if !seen.insert(module.name.clone()) {
            return refused("is duplicated");
        }
        if module.path.is_empty() {
            return Err(Error::new(format!("modules[{i}].path is required")));
        }
        read_declared_module_files(fs, &manifest.dir, module)
            .map_err(|err| Error::new(format!("modules[{i}] ({}): {err}", module.name)))?;
    }
    Ok(())
}

fn read_declared_module_files(
    fs: &Fs,
    plugin_dir: &str,
    declaration: &ModuleDeclaration,
) -> Result<(Files, Executables), modules::Error> {
    let refused = |why: String| {
        let path = quote(&declaration.path);
        modules::Error::Other(format!("path {path}{why}"))
    };
    let (target, root_real) = resolve_within_plugin_dir(fs, plugin_dir, &declaration.path)
        .map_err(|err| refused(format!(": {err}")))?;
    let info = stat(fs, &target).map_err(|err| refused(format!(": {err}")))?;
    if !info.is_dir() {
        let manifest = modules::MANIFEST_NAME;
        return Err(refused(format!(
            " must be a directory containing {manifest}"
        )));
    }
    let manifest_file = filepath::join(&[&target, modules::MANIFEST_NAME]);
    let in_manifest = |err: PathError| refused(format!(": {}: {err}", modules::MANIFEST_NAME));
    let manifest_real =
        ensure_resolved_within(fs, &root_real, &manifest_file).map_err(in_manifest)?;
    let manifest_info = stat(fs, &manifest_real).map_err(in_manifest)?;
    if !manifest_info.is_file() {
        let manifest = modules::MANIFEST_NAME;
        return Err(refused(format!(": {manifest} must be a regular file")));
    }
    let mut files = Files::new();
    let mut executables = BTreeSet::new();
    let mut total_bytes = 0_u64;
    filepath::walk_dir(
        fs,
        &target,
        &mut |current, entry: Result<FileType, PathError>| {
            let kind = entry.map_err(|err| err.to_string())?;
            let rel = filepath::rel(&target, current)?;
            if rel == "." {
                return Ok(Walk::On);
            }
            if !modules::part_of_module(&rel) {
                return Ok(if kind.is_dir() {
                    Walk::PastDir
                } else {
                    Walk::On
                });
            }
            let in_file = |err: PathError| format!("{rel}: {err}");
            let resolved = ensure_resolved_within(fs, &root_real, current).map_err(in_file)?;
            if kind.is_symlink() && stat(fs, &resolved).map_err(in_file)?.is_dir() {
                return Err(format!(
                    "{rel}: symlinked directories are not supported inside plugin modules"
                ));
            }
            if kind.is_dir() {
                return Ok(Walk::On);
            }
            let info = stat(fs, &resolved).map_err(in_file)?;
            if !info.is_file() {
                return Err(format!("{rel}: unsupported file type"));
            }
            let data = read_file_bounded(fs, &resolved, modules::MAX_COPY_BYTES - total_bytes)
                .map_err(in_file)?;
            total_bytes += data.len() as u64;
            if total_bytes > modules::MAX_COPY_BYTES {
                return Err(format!(
                    "module files exceed {} bytes",
                    modules::MAX_COPY_BYTES
                ));
            }
            if info.permissions().mode() & 0o111 != 0 {
                executables.insert(rel.clone());
            }
            files.insert(rel, data);
            Ok(Walk::On)
        },
    )
    .map_err(modules::Error::Other)?;
    modules::parse_manifest(&declaration.name, &files)?;
    Ok((files, executables))
}

fn validate_declared_skills(fs: &Fs, manifest: &mut Manifest) -> Result<(), Error> {
    let mut seen_dirs = HashSet::new();
    for (i, skill) in manifest.skills.iter_mut().enumerate() {
        *skill = skill.trim().to_owned();
        if skill.is_empty() {
            return Err(Error::new(format!("skills[{i}] must not be empty")));
        }
        if !seen_dirs.insert(filepath::clean(skill)) {
            let skill = quote(skill);
            return Err(Error::new(format!("skills[{i}] {skill} is duplicated")));
        }
    }
    collect_manifest_skills(fs, &manifest.dir, &manifest.name, &manifest.skills).map(|_| ())
}

fn collect_manifest_skills(
    fs: &Fs,
    plugin_dir: &str,
    plugin_name: &str,
    skill_dirs: &[String],
) -> Result<Vec<BundledSkill>, Error> {
    let mut seen_skills = HashSet::new();
    let mut collected = Vec::new();
    for (i, rel) in skill_dirs.iter().enumerate() {
        let shown = quote(rel);
        let in_dir = |err: PathError| Error::new(format!("skills[{i}] {shown}: {err}"));
        let (target, root_real) = resolve_within_plugin_dir(fs, plugin_dir, rel).map_err(in_dir)?;
        if !stat(fs, &target).map_err(in_dir)?.is_dir() {
            return Err(Error::new(format!(
                "skills[{i}] {shown} must be a directory"
            )));
        }
        let entries = fs
            .read_dir(&target)
            .map_err(|err| in_dir(PathError::new("open", &target, err)))?;
        let mut found_in_dir = 0;
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let skill_dir = filepath::join(&[&target, &name]);
            let in_skill =
                |err: PathError| Error::new(format!("skills[{i}] {shown}/{name}: {err}"));
            let resolved_dir =
                ensure_resolved_within(fs, &root_real, &skill_dir).map_err(in_skill)?;
            if !stat(fs, &resolved_dir).map_err(in_skill)?.is_dir() {
                continue;
            }
            let skill_file = filepath::join(&[&skill_dir, "SKILL.md"]);
            let resolved_skill_file = match ensure_resolved_within(fs, &root_real, &skill_file) {
                Ok(resolved) => resolved,
                Err(err) if err.err.kind() == ErrorKind::NotFound => continue,
                Err(err) => {
                    return Err(Error::new(format!(
                        "skills[{i}] {shown}/{name}/SKILL.md: {err}"
                    )));
                }
            };
            if !stat(fs, &resolved_skill_file).is_ok_and(|info| info.is_file()) {
                return Err(Error::new(format!(
                    "skills[{i}] {shown}/{name}/SKILL.md must be a regular file"
                )));
            }
            let refused = |why: String| Err(Error::new(format!("skills[{i}] {why}")));
            if !is_install_name(&name) {
                return refused(format!("skill name {} is invalid", quote(&name)));
            }
            if RESERVED_SKILL_NAMES.contains(name.as_str()) {
                return refused(format!("skill name {} is reserved by attn", quote(&name)));
            }
            if !seen_skills.insert(name.clone()) {
                return refused(format!("skill {} is duplicated", quote(&name)));
            }
            validate_skill_tree_within(fs, &root_real, &skill_dir)
                .map_err(|err| Error::new(format!("skills[{i}] {shown}/{name}: {err}")))?;
            found_in_dir += 1;
            collected.push(BundledSkill {
                plugin: plugin_name.to_owned(),
                name,
                dir: skill_dir,
            });
        }
        if found_in_dir == 0 {
            return Err(Error::new(format!(
                "skills[{i}] {shown} contains no skill directory with SKILL.md"
            )));
        }
    }
    collected.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(collected)
}

fn validate_skill_tree_within(fs: &Fs, root_real: &str, skill_dir: &str) -> Result<(), String> {
    filepath::walk_dir(
        fs,
        skill_dir,
        &mut |current, entry: Result<FileType, PathError>| {
            let kind = entry.map_err(|err| err.to_string())?;
            let rel = filepath::rel(skill_dir, current)?;
            if rel != "." && filepath::base(current).starts_with('.') {
                return Ok(if kind.is_dir() {
                    Walk::PastDir
                } else {
                    Walk::On
                });
            }
            let in_file = |err: PathError| format!("{rel}: {err}");
            let resolved = ensure_resolved_within(fs, root_real, current).map_err(in_file)?;
            let info = stat(fs, &resolved).map_err(in_file)?;
            if kind.is_symlink() {
                return Err(format!(
                    "{rel}: symlinks are not supported inside plugin skills"
                ));
            }
            if !info.is_dir() && !info.is_file() {
                return Err(format!("{rel}: unsupported file type"));
            }
            Ok(Walk::On)
        },
    )
}

fn validate_declared_mcp_servers(fs: &Fs, manifest: &mut Manifest) -> Result<(), Error> {
    let mut seen = HashSet::new();
    for (i, server) in manifest.mcp_servers.iter_mut().enumerate() {
        server.name = server.name.trim().to_owned();
        server.description = server.description.trim().to_owned();
        server.url = server.url.trim().to_owned();
        server.command = server.command.trim().to_owned();
        let name = quote(&server.name);
        let bad_name = |why: &str| Err(Error::new(format!("mcp_servers[{i}].name {name} {why}")));
        if !MCP_SERVER_NAME.is_match(&server.name) {
            return bad_name("must use letters, digits, hyphens, or underscores");
        }
        if server.name.eq_ignore_ascii_case("attn") {
            return bad_name("is reserved by attn");
        }
        if !seen.insert(server.name.to_ascii_lowercase()) {
            return bad_name("is duplicated");
        }
        if server.description.contains(LINE_BREAKS_AND_NUL) {
            return Err(Error::new(format!(
                "mcp_servers[{i}].description must be a single line"
            )));
        }
        let refused = |why: &str| {
            Err(Error::new(format!(
                "mcp_servers[{i}] ({}) {why}",
                server.name
            )))
        };
        match (server.url.is_empty(), server.command.is_empty()) {
            (false, false) => return refused("cannot set both url and command"),
            (true, true) => return refused("must set either url or command"),
            (false, true) => validate_http_mcp_server(i, server)?,
            (true, false) => validate_stdio_mcp_server(fs, i, &manifest.dir, server)?,
        }
    }
    Ok(())
}

fn validate_http_mcp_server(index: usize, server: &McpServerDeclaration) -> Result<(), Error> {
    let refused = |why: String| {
        let name = &server.name;
        Err(Error::new(format!("mcp_servers[{index}] ({name}) {why}")))
    };
    let web = Url::parse(&server.url)
        .is_ok_and(|url| matches!(url.scheme.as_str(), "http" | "https") && !url.host.is_empty());
    if !web {
        return refused(format!(
            "url {} must be a valid http or https URL",
            quote(&server.url)
        ));
    }
    if !server.args.is_empty() || !server.env.is_empty() {
        return refused("HTTP server cannot set args or env".into());
    }
    for (header, value) in &server.headers {
        let shown = quote(header);
        if !HTTP_HEADER.is_match(header) {
            return refused(format!("header name {shown} is invalid"));
        }
        if value.contains(LINE_BREAKS_AND_NUL) {
            return refused(format!(
                "header {shown} contains invalid control characters"
            ));
        }
        if let Err(err) = validate_env_template(value) {
            return refused(format!("header {shown}: {err}"));
        }
    }
    Ok(())
}

fn validate_stdio_mcp_server(
    fs: &Fs,
    index: usize,
    plugin_dir: &str,
    server: &McpServerDeclaration,
) -> Result<(), Error> {
    let refused = |why: String| {
        let name = &server.name;
        Err(Error::new(format!("mcp_servers[{index}] ({name}) {why}")))
    };
    if server.command.contains(LINE_BREAKS_AND_NUL) {
        return refused("command contains invalid control characters".into());
    }
    if !server.headers.is_empty() {
        return refused("stdio server cannot set headers".into());
    }
    if !filepath::is_abs(&server.command) && contains_path_separator(&server.command) {
        let shown = quote(&server.command);
        let found = resolve_within_plugin_dir(fs, plugin_dir, &server.command)
            .and_then(|(target, _)| stat(fs, &target));
        let info = match found {
            Ok(info) => info,
            Err(err) => return refused(format!("command {shown}: {err}")),
        };
        if !info.is_file() {
            return refused(format!("command {shown} must be a regular file"));
        }
        if info.permissions().mode() & 0o111 == 0 {
            return refused(format!("command {shown} must be executable"));
        }
    }
    for (index, argument) in server.args.iter().enumerate() {
        if argument.contains('\0') {
            return refused(format!("args[{index}] contains a null byte"));
        }
    }
    for (key, value) in &server.env {
        let shown = quote(key);
        if !ENV_VAR_NAME.is_match(key) {
            return refused(format!("env key {shown} must be a valid variable name"));
        }
        if value.contains('\0') {
            return refused(format!("env {shown} contains a null byte"));
        }
        if let Err(err) = validate_env_template(value) {
            return refused(format!("env {shown}: {err}"));
        }
    }
    Ok(())
}

fn validate_env_template(value: &str) -> Result<(), String> {
    let mut rest = value;
    while let Some(start) = rest.find("${") {
        rest = &rest[start + 2..];
        let Some((name, after)) = rest.split_once('}') else {
            return Err("unclosed ${...} environment variable reference".into());
        };
        if !ENV_VAR_NAME.is_match(name) {
            let reference = quote(&format!("${{{name}}}"));
            return Err(format!(
                "invalid environment variable reference {reference}"
            ));
        }
        rest = after;
    }
    Ok(())
}

fn outside_plugin_dir(why: &str) -> PathError {
    PathError::from(IoError::other(why.to_owned()))
}

fn resolve_within_plugin_dir(
    fs: &Fs,
    plugin_dir: &str,
    rel_path: &str,
) -> Result<(String, String), PathError> {
    if filepath::is_abs(rel_path) {
        return Err(outside_plugin_dir(
            "must be relative to the plugin directory",
        ));
    }
    let cleaned = filepath::join(&[plugin_dir, rel_path]);
    if !path_within_dir(plugin_dir, &cleaned) {
        return Err(outside_plugin_dir("must stay within the plugin directory"));
    }
    let root_real = filepath::eval_symlinks(fs, plugin_dir)?;
    let resolved = ensure_resolved_within(fs, &root_real, &cleaned)?;
    Ok((resolved, root_real))
}

fn ensure_resolved_within(fs: &Fs, root_real: &str, target: &str) -> Result<String, PathError> {
    let target_real = filepath::eval_symlinks(fs, target)?;
    if !path_within_dir(root_real, &target_real) {
        return Err(outside_plugin_dir("must stay within the plugin directory"));
    }
    Ok(target_real)
}

fn stat(fs: &Fs, path: &str) -> Result<std::fs::Metadata, PathError> {
    fs.metadata(path)
        .map_err(|err| PathError::new("stat", path, err))
}

fn read_file_bounded(fs: &Fs, path: &str, limit: u64) -> Result<Vec<u8>, PathError> {
    let file = fs
        .open(OpenOptions::new().read(true), path)
        .map_err(|err| PathError::new("open", path, err))?;
    let mut data = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|err| PathError::new("read", path, err))?;
    Ok(data)
}

fn contains_path_separator(value: &str) -> bool {
    value.contains('/')
}
