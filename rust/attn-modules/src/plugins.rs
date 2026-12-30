//! What a plugin's attn-plugin.toml declares, and how one is found, installed from a folder, an
//! archive or a git repository, linked, replaced and removed.

mod archive;
mod declarative;
mod provenance;
mod registry;

use std::fmt;
use std::fs::{FileType, OpenOptions};
use std::io::{ErrorKind, Read as _};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{self, Walk};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{quote, rfc3339_nano, tolerant_text};
use attn_rt::{CancelCtx, clock};
use serde::Serialize;

use self::archive::{archive_plugin_root, extract_archive, is_archive_source};
use self::provenance::{read_provenance, write_provenance};
use crate::git_source::{
    Keep, REDACTED_SECRET, clone_git_source, env_command, git_head, redact_git_source,
};
use crate::toml_read::{self, Data as Toml, Decoder, Failed};

pub use crate::git_source::{CloneGit, Cloned, is_git_source};
pub use declarative::{BundledSkill, McpServerDeclaration, ModuleDeclaration};
pub use provenance::{
    PROVENANCE_NAME, Provenance, SOURCE_KIND_ARCHIVE, SOURCE_KIND_GIT, SOURCE_KIND_PATH,
};
pub use registry::{reap_runtime_processes, runtime_registry_dir};

pub const API_VERSION: i64 = 7;
pub const MANIFEST_NAME: &str = "attn-plugin.toml";

pub const ENTRYPOINT_BUN: &str = "bun";
pub const ENTRYPOINT_EXECUTABLE: &str = "executable";

/// Why something about a plugin failed, in Go's words.
#[derive(Debug)]
pub struct Error {
    message: String,
    not_exist: bool,
}

impl Error {
    fn new(message: impl Into<String>) -> Error {
        Error {
            message: message.into(),
            not_exist: false,
        }
    }
}

impl From<PathError> for Error {
    fn from(err: PathError) -> Error {
        Error {
            not_exist: err.err.kind() == ErrorKind::NotFound,
            message: err.to_string(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Entrypoint {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entrypoint: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub attn_api_version: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub plugin: Entrypoint,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<ModuleDeclaration>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mcp_servers: Vec<McpServerDeclaration>,

    pub dir: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link_target: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_kind: String,
}

#[derive(Debug)]
pub struct ManifestIssue {
    pub path: String,
    pub err: Error,
}

impl fmt::Display for ManifestIssue {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{}: {}", self.path, self.err)
    }
}

#[derive(Clone)]
pub struct InstallOptions {
    /// `KEY=VALUE` entries for git and bun, or None for the process's own environment.
    pub env: Option<Vec<String>>,
    pub clone_git: CloneGit,
}

fn read_all(fs: &Fs, path: &str) -> Result<Vec<u8>, PathError> {
    let mut file = fs
        .open(OpenOptions::new().read(true), path)
        .map_err(|err| PathError::new("open", path, err))?;
    let mut content = Vec::new();
    file.read_to_end(&mut content)
        .map_err(|err| PathError::new("read", path, err))?;
    Ok(content)
}

const GO_PLUGIN_TABLE: &str = "struct { Entrypoint string \"toml:\\\"entrypoint\\\" json:\\\"entrypoint,omitempty\\\"\"; Kind plugins.EntrypointKind \"toml:\\\"kind\\\" json:\\\"kind,omitempty\\\"\"; Path string \"toml:\\\"path\\\" json:\\\"path,omitempty\\\"\" }";

fn decode_manifest(content: &[u8]) -> Result<Manifest, Failed> {
    let parsed = toml_read::parse_bytes(content)?;
    let mut manifest = Manifest::default();
    let names = [
        "name",
        "version",
        "attn_api_version",
        "description",
        "plugin",
        "modules",
        "skills",
        "mcp_servers",
    ];
    Decoder::default().table_fields(&parsed.root, &names, &mut |decoder, name, data| {
        match name {
            "name" => manifest.name = decoder.string(data)?,
            "version" => manifest.version = decoder.string(data)?,
            "attn_api_version" => manifest.attn_api_version = decoder.integer(data)?,
            "description" => manifest.description = decoder.string(data)?,
            "plugin" => decode_entrypoint(decoder, data, &mut manifest.plugin)?,
            "modules" => decoder.list(data, |decoder, data| {
                manifest.modules.push(decode_module(decoder, data)?);
                Ok(())
            })?,
            "skills" => manifest.skills = decoder.strings(data)?,
            _ => decoder.list(data, |decoder, data| {
                manifest.mcp_servers.push(decode_mcp_server(decoder, data)?);
                Ok(())
            })?,
        }
        Ok(())
    })?;
    Ok(manifest)
}

fn decode_entrypoint(
    decoder: &mut Decoder,
    data: &Toml,
    plugin: &mut Entrypoint,
) -> Result<(), Failed> {
    let names = ["entrypoint", "kind", "path"];
    decoder.fields(data, GO_PLUGIN_TABLE, &names, |decoder, name, data| {
        match name {
            "entrypoint" => plugin.entrypoint = decoder.string(data)?,
            "kind" => plugin.kind = decoder.string(data)?,
            _ => plugin.path = decoder.string(data)?,
        }
        Ok(())
    })
}

fn decode_module(decoder: &mut Decoder, data: &Toml) -> Result<ModuleDeclaration, Failed> {
    let mut module = ModuleDeclaration::default();
    let names = ["name", "path"];
    decoder.fields(
        data,
        "plugins.ModuleDeclaration",
        &names,
        |decoder, name, data| {
            match name {
                "name" => module.name = decoder.string(data)?,
                _ => module.path = decoder.string(data)?,
            }
            Ok(())
        },
    )?;
    Ok(module)
}

fn decode_mcp_server(decoder: &mut Decoder, data: &Toml) -> Result<McpServerDeclaration, Failed> {
    let mut server = McpServerDeclaration::default();
    let names = [
        "name",
        "description",
        "url",
        "headers",
        "command",
        "args",
        "env",
    ];
    decoder.fields(
        data,
        "plugins.MCPServerDeclaration",
        &names,
        |decoder, name, data| {
            match name {
                "name" => server.name = decoder.string(data)?,
                "description" => server.description = decoder.string(data)?,
                "url" => server.url = decoder.string(data)?,
                "headers" => decoder.map(data, |decoder, key, data| {
                    server.headers.insert(key.to_owned(), decoder.string(data)?);
                    Ok(())
                })?,
                "command" => server.command = decoder.string(data)?,
                "args" => server.args = decoder.strings(data)?,
                _ => decoder.map(data, |decoder, key, data| {
                    server.env.insert(key.to_owned(), decoder.string(data)?);
                    Ok(())
                })?,
            }
            Ok(())
        },
    )?;
    Ok(server)
}

pub fn load_manifest(fs: &Fs, path: &str) -> Result<Manifest, Error> {
    let content = read_all(fs, path)?;
    let mut manifest =
        decode_manifest(&content).map_err(|failed| Error::new(failed.go_message()))?;

    let plugin = &mut manifest.plugin;
    for text in [
        &mut manifest.name,
        &mut manifest.version,
        &mut manifest.description,
        &mut plugin.entrypoint,
        &mut plugin.kind,
        &mut plugin.path,
    ] {
        *text = text.trim().to_owned();
    }
    manifest.dir = filepath::dir(path);
    if !plugin.entrypoint.is_empty() {
        if !plugin.kind.is_empty() || !plugin.path.is_empty() {
            return Err(Error::new(
                "plugin.entrypoint cannot be combined with plugin.kind or plugin.path",
            ));
        }
        plugin.kind = ENTRYPOINT_BUN.to_owned();
        plugin.path = plugin.entrypoint.clone();
    }

    let has_process_fields =
        !plugin.entrypoint.is_empty() || !plugin.kind.is_empty() || !plugin.path.is_empty();
    let has_declarative = !manifest.modules.is_empty()
        || !manifest.skills.is_empty()
        || !manifest.mcp_servers.is_empty();

    if manifest.name.is_empty() {
        return Err(Error::new("name is required"));
    }
    if manifest.version.is_empty() {
        return Err(Error::new("version is required"));
    }
    if manifest.attn_api_version != API_VERSION {
        return Err(Error::new(format!(
            "unsupported attn_api_version {}",
            manifest.attn_api_version
        )));
    }
    if !has_process_fields && !has_declarative {
        return Err(Error::new(
            "manifest must declare a [plugin] entrypoint or at least one module, skill directory, or MCP server",
        ));
    }

    if has_process_fields {
        check_entrypoint(fs, &manifest.dir, &manifest.plugin)?;
    }
    declarative::validate_declarative(fs, &mut manifest)?;
    let provenance = read_provenance(fs, &manifest.dir)?;
    (manifest.source, manifest.source_kind) = (provenance.source, provenance.kind);
    Ok(manifest)
}

fn check_entrypoint(fs: &Fs, dir: &str, plugin: &Entrypoint) -> Result<(), Error> {
    if plugin.kind != ENTRYPOINT_BUN && plugin.kind != ENTRYPOINT_EXECUTABLE {
        return Err(Error::new(r#"plugin.kind must be "bun" or "executable""#));
    }
    if plugin.path.is_empty() {
        return Err(Error::new("plugin.path is required"));
    }
    if filepath::is_abs(&plugin.path) {
        return Err(Error::new(
            "plugin.path must be relative to the plugin directory",
        ));
    }
    let entrypoint_path = filepath::join(&[dir, &plugin.path]);
    if !path_within_dir(dir, &entrypoint_path) {
        return Err(Error::new(
            "plugin.path must stay within the plugin directory",
        ));
    }
    let shown = quote(&plugin.path);
    let info = fs.metadata(&entrypoint_path).map_err(|err| {
        let err = PathError::new("stat", &entrypoint_path, err);
        Error::new(format!("plugin.path {shown}: {err}"))
    })?;
    if !info.is_file() {
        return Err(Error::new(format!(
            "plugin.path {shown} must be a regular file"
        )));
    }
    if plugin.kind == ENTRYPOINT_EXECUTABLE && info.permissions().mode() & 0o111 == 0 {
        return Err(Error::new(format!(
            "plugin.path {shown} must be executable"
        )));
    }
    Ok(())
}

pub fn discover(fs: &Fs, plugin_dir: &str) -> (Vec<Manifest>, Vec<ManifestIssue>) {
    let plugin_dir = plugin_dir.trim();
    let mut manifests = Vec::new();
    let mut issues = Vec::new();
    if plugin_dir.is_empty() {
        return (manifests, issues);
    }
    let entries = match fs.read_dir(plugin_dir) {
        Ok(entries) => entries,
        Err(err) => {
            if err.kind() != ErrorKind::NotFound {
                issues.push(ManifestIssue {
                    path: plugin_dir.to_owned(),
                    err: PathError::new("open", plugin_dir, err).into(),
                });
            }
            return (manifests, issues);
        }
    };
    for entry in entries {
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if !entry
            .file_type()
            .is_ok_and(|kind| kind.is_dir() || kind.is_symlink())
        {
            continue;
        }
        if file_name.to_str().is_none() {
            issues.push(ManifestIssue {
                path: filepath::join(&[plugin_dir, &name]),
                err: Error::new("the folder's name is not UTF-8"),
            });
            continue;
        }
        match load_installed(fs, &filepath::join(&[plugin_dir, &name])) {
            Ok(manifest) => manifests.push(manifest),
            Err(issue) => {
                if !issue.err.not_exist {
                    issues.push(issue);
                }
            }
        }
    }
    manifests.sort_by(|a: &Manifest, b| a.name.cmp(&b.name));
    (manifests, issues)
}

fn load_installed(fs: &Fs, entry_path: &str) -> Result<Manifest, ManifestIssue> {
    let issue = |path: &str, err: Error| ManifestIssue {
        path: path.to_owned(),
        err,
    };
    let info = fs.symlink_metadata(entry_path).map_err(|err| {
        let err = PathError::new("lstat", entry_path, err);
        issue(entry_path, err.into())
    })?;
    let link_target = match info.is_symlink() {
        true => linked_plugin_target(fs, entry_path).map_err(|err| issue(entry_path, err))?,
        false => String::new(),
    };
    let manifest_path = filepath::join(&[entry_path, MANIFEST_NAME]);
    let mut manifest =
        load_manifest(fs, &manifest_path).map_err(|err| issue(&manifest_path, err))?;
    if !link_target.is_empty() {
        manifest.source = String::new();
        manifest.source_kind = String::new();
    }
    manifest.link_target = link_target;
    Ok(manifest)
}

fn installed_plugin(fs: &Fs, plugin_dir: &str, name: &str) -> Result<Manifest, Error> {
    let name = name.trim();
    let shown = quote(name);
    if !is_install_name(name) {
        return Err(Error::new(format!("invalid plugin name {shown}")));
    }
    check_no_pending_swap(fs, plugin_dir, name)?;
    let manifest = match load_installed(fs, &filepath::join(&[plugin_dir, name])) {
        Ok(manifest) => manifest,
        Err(issue) if issue.err.not_exist => {
            return Err(Error::new(format!("plugin {shown} is not installed")));
        }
        Err(issue) => return Err(Error::new(issue.to_string())),
    };
    if manifest.name != name {
        return Err(Error::new(format!(
            "plugin directory {shown} holds plugin {}",
            quote(&manifest.name)
        )));
    }
    Ok(manifest)
}

const PENDING_SWAP_SUFFIX: &str = ".replacing";
const DISCARDED_SWAP_SUFFIX: &str = ".replaced";

#[derive(Debug, Default)]
pub struct SwapHandle {
    target: String,
    backup: String,
    discarded: String,
}

impl SwapHandle {
    pub fn replaced(&self) -> bool {
        !self.backup.is_empty()
    }

    pub fn commit(&self, fs: &Fs) -> Result<(), Error> {
        if !self.replaced() {
            return Ok(());
        }
        rename(fs, &self.backup, &self.discarded)
            .map_err(|err| Error::new(format!("commit plugin replacement: {err}")))
    }

    pub fn discard_previous(&self, fs: &Fs) -> Result<(), Error> {
        if !self.replaced() {
            return Ok(());
        }
        remove_all(fs, &self.discarded)
            .map_err(|err| Error::new(format!("remove previous plugin copy: {err}")))
    }

    pub fn rollback(&self, fs: &Fs) -> Result<(), Error> {
        remove_all(fs, &self.target)
            .map_err(|err| Error::new(format!("remove replacement plugin: {err}")))?;
        if self.backup.is_empty() {
            return Ok(());
        }
        rename(fs, &self.backup, &self.target)
            .map_err(|err| Error::new(format!("restore previous plugin: {err}")))
    }
}

fn rename(fs: &Fs, from: &str, to: &str) -> Result<(), String> {
    fs.rename(from, to)
        .map_err(|err| format!("rename {from} {to}: {}", os_error(&err)))
}

fn remove_all(fs: &Fs, path: &str) -> Result<(), PathError> {
    let removed = match fs.symlink_metadata(path) {
        Ok(info) if info.is_dir() => fs.remove_dir_all(path),
        Ok(_) => fs.remove_file(path),
        Err(err) => Err(err),
    };
    match removed {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(PathError::new("unlinkat", path, err)),
        _ => Ok(()),
    }
}

fn swap_in(
    fs: &Fs,
    plugin_dir: &str,
    name: &str,
    place: impl FnOnce(&str) -> Result<(), String>,
) -> Result<SwapHandle, Error> {
    check_no_pending_swap(fs, plugin_dir, name)?;
    let shown = quote(name);
    let mut handle = SwapHandle {
        target: filepath::join(&[plugin_dir, name]),
        ..SwapHandle::default()
    };
    match fs.symlink_metadata(&handle.target) {
        Ok(_) => {
            handle.backup = hidden_path(plugin_dir, name, PENDING_SWAP_SUFFIX);
            handle.discarded = hidden_path(plugin_dir, name, DISCARDED_SWAP_SUFFIX);
            handle.discard_previous(fs)?;
            rename(fs, &handle.target, &handle.backup)
                .map_err(|err| Error::new(format!("set aside plugin {shown}: {err}")))?;
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => {
            let err = PathError::new("lstat", &handle.target, err);
            return Err(Error::new(format!("inspect plugin {shown}: {err}")));
        }
    }
    if let Err(err) = place(&handle.target) {
        if handle.replaced()
            && let Err(restore) = rename(fs, &handle.backup, &handle.target)
        {
            return Err(Error::new(format!(
                "publish plugin {shown}: {err}; restore previous plugin: {restore}"
            )));
        }
        return Err(Error::new(format!("publish plugin {shown}: {err}")));
    }
    Ok(handle)
}

fn hidden_path(plugin_dir: &str, name: &str, suffix: &str) -> String {
    filepath::join(&[plugin_dir, &format!(".{name}{suffix}")])
}

pub fn check_no_pending_swap(fs: &Fs, plugin_dir: &str, name: &str) -> Result<(), Error> {
    let path = hidden_path(plugin_dir, name, PENDING_SWAP_SUFFIX);
    let shown = quote(name);
    match fs.symlink_metadata(&path) {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => {
            let err = PathError::new("lstat", &path, err);
            Err(Error::new(format!(
                "inspect pending replacement of plugin {shown}: {err}"
            )))
        }
        Ok(_) => Err(Error::new(format!(
            "plugin {shown} has a pending replacement; restart the daemon to recover it"
        ))),
    }
}

pub fn recover_interrupted_swaps(fs: &Fs, plugin_dir: &str) -> Vec<ManifestIssue> {
    let entries = match fs.read_dir(plugin_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Vec::new(),
        Err(err) => {
            return vec![ManifestIssue {
                path: plugin_dir.to_owned(),
                err: PathError::new("open", plugin_dir, err).into(),
            }];
        }
    };
    let mut issues = Vec::new();
    for entry in entries {
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        let Some(hidden_name) = entry_name.strip_prefix('.') else {
            continue;
        };
        let path = filepath::join(&[plugin_dir, &entry_name]);
        if hidden_name.ends_with(DISCARDED_SWAP_SUFFIX) {
            if let Err(err) = remove_all(fs, &path) {
                let err = err.into();
                issues.push(ManifestIssue { path, err });
            }
        } else if let Some(name) = hidden_name.strip_suffix(PENDING_SWAP_SUFFIX) {
            if name.is_empty() || !is_install_name(name) {
                continue;
            }
            let swap = SwapHandle {
                target: filepath::join(&[plugin_dir, name]),
                backup: path.clone(),
                discarded: String::new(),
            };
            if let Err(err) = swap.rollback(fs) {
                issues.push(ManifestIssue { path, err });
            }
        }
    }
    issues
}

/// A folder of this call's own, removed when the work with it is over, also when the caller leaves it halfway.
struct Scratch(Option<String>);

impl Scratch {
    fn make(fs: &Fs, dir: &str, prefix: &str) -> Result<Scratch, PathError> {
        let made = fs.create_temp_dir(dir, prefix).map_err(|err| {
            let named = filepath::join(&[dir, &format!("{prefix}*")]);
            PathError::new("mkdir", &named, err)
        })?;
        Ok(Scratch(Some(made.to_string_lossy().into_owned())))
    }

    fn path(&self) -> &str {
        self.0.as_deref().unwrap_or_default()
    }

    fn remove(&mut self, fs: &Fs) {
        if let Some(path) = self.0.take() {
            let _ = remove_all(fs, &path);
        }
    }

    async fn close(mut self) {
        files::run(move |fs| self.remove(fs)).await;
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            drop(files::start(move |fs| {
                let _ = remove_all(fs, &path);
            }));
        }
    }
}

struct Unclaimed {
    manifest: Manifest,
    handle: Option<SwapHandle>,
}

impl Unclaimed {
    fn claim(mut self) -> (Manifest, SwapHandle) {
        let handle = self.handle.take().unwrap_or_default();
        (std::mem::take(&mut self.manifest), handle)
    }
}

impl Drop for Unclaimed {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            drop(files::start(move |fs| {
                let _ = handle.rollback(fs);
            }));
        }
    }
}

enum Placing {
    Staging(Scratch),
    Link(String),
}

struct Staged {
    manifest: Manifest,
    placing: Placing,
}

impl Staged {
    fn publish(&self, fs: &Fs, plugin_dir: &str) -> Result<(Manifest, SwapHandle), Error> {
        let handle = swap_in(fs, plugin_dir, &self.manifest.name, |target| {
            match &self.placing {
                Placing::Staging(staging) => rename(fs, staging.path(), target),
                Placing::Link(source) => fs
                    .symlink(source, target)
                    .map_err(|err| format!("symlink {source} {target}: {}", os_error(&err))),
            }
        })?;
        match load_installed(fs, &handle.target) {
            Ok(installed) => Ok((installed, handle)),
            Err(issue) => Err(Error::new(match handle.rollback(fs) {
                Ok(()) => format!("validate published plugin: {issue}"),
                Err(rollback) => format!("validate published plugin: {issue}; {rollback}"),
            })),
        }
    }

    fn discard(&mut self, fs: &Fs) {
        if let Placing::Staging(staging) = &mut self.placing {
            staging.remove(fs);
        }
    }

    async fn replace(mut self, plugin_dir: &str) -> Result<(Manifest, SwapHandle), Error> {
        let plugin_dir = plugin_dir.to_owned();
        let linked = matches!(self.placing, Placing::Link(_));
        let mut publish = move |fs: &Fs| {
            let published = self.publish(fs, &plugin_dir);
            self.discard(fs);
            published.map(|(manifest, handle)| Unclaimed {
                manifest,
                handle: Some(handle),
            })
        };
        let published = match linked {
            true => files::outside(move |fs| publish(fs)).await,
            false => files::run(publish).await,
        };
        published.map(Unclaimed::claim)
    }
}

async fn temp_scratch(prefix: &'static str, what: &'static str) -> Result<Scratch, Error> {
    let temp = files::temp_dir().to_string_lossy().into_owned();
    files::run(move |fs| Scratch::make(fs, &temp, prefix))
        .await
        .map_err(|err| Error::new(format!("create plugin {what} directory: {err}")))
}

async fn stage_source(
    ctx: &CancelCtx,
    source: &str,
    plugin_dir: &str,
    opts: &InstallOptions,
) -> Result<Staged, Error> {
    let source = source.trim();
    if source.is_empty() {
        return Err(Error::new("plugin source is required"));
    }
    if is_git_source(source) {
        let clone_root = temp_scratch("attn-plugin-source-", "clone").await?;
        let staged = stage_git(ctx, source, clone_root.path(), plugin_dir, opts).await;
        clone_root.close().await;
        staged
    } else if is_archive_source(source) {
        let archive = filepath::abs(source)
            .map_err(|err| Error::new(format!("resolve plugin archive: {}", os_error(&err))))?;
        let extract_root = temp_scratch("attn-plugin-archive-", "archive").await?;
        stage_archive(archive, extract_root, plugin_dir, opts).await
    } else {
        let source_dir = resolve_source_directory(source)?;
        let provenance = provenance_of(source_dir.clone(), SOURCE_KIND_PATH, String::new());
        stage_dir(source_dir, plugin_dir, provenance, opts).await
    }
}

fn resolve_source_directory(source: &str) -> Result<String, Error> {
    filepath::abs(source)
        .map_err(|err| Error::new(format!("resolve source directory: {}", os_error(&err))))
}

fn provenance_of(source: String, kind: &str, commit: String) -> Provenance {
    Provenance {
        source,
        kind: kind.to_owned(),
        installed_at: String::new(),
        commit,
    }
}

async fn stage_git(
    ctx: &CancelCtx,
    source: &str,
    clone_root: &str,
    plugin_dir: &str,
    opts: &InstallOptions,
) -> Result<Staged, Error> {
    let checkout_dir = filepath::join(&[clone_root, "checkout"]);
    let env = opts.env.as_deref();
    clone_git_source(
        ctx,
        source,
        &checkout_dir,
        None,
        env,
        &opts.clone_git,
        "clone plugin repository",
    )
    .await
    .map_err(Error::new)?;
    let commit = git_head(ctx, &checkout_dir, env, "read cloned plugin commit")
        .await
        .map_err(Error::new)?;
    let provenance = provenance_of(redact_git_source(source), SOURCE_KIND_GIT, commit);
    stage_dir(checkout_dir, plugin_dir, provenance, opts).await
}

async fn stage_archive(
    archive: String,
    extract_root: Scratch,
    plugin_dir: &str,
    opts: &InstallOptions,
) -> Result<Staged, Error> {
    let from = archive.clone();
    let (extract_root, root) = files::outside(move |fs| {
        let into = extract_root.path();
        let root = extract_archive(fs, &from, into).and_then(|()| archive_plugin_root(fs, into));
        (extract_root, root)
    })
    .await;
    let provenance = provenance_of(archive, SOURCE_KIND_ARCHIVE, String::new());
    let staged = match root {
        Ok(root) => stage_dir(root, plugin_dir, provenance, opts).await,
        Err(err) => Err(err),
    };
    extract_root.close().await;
    staged
}

async fn stage_dir(
    source_dir: String,
    plugin_dir: &str,
    provenance: Provenance,
    opts: &InstallOptions,
) -> Result<Staged, Error> {
    let plugin_dir = plugin_dir.to_owned();
    let mut staged =
        files::outside(move |fs| copy_to_staging(fs, &source_dir, &plugin_dir, provenance)).await?;
    if staged.manifest.has_process()
        && let Err(err) = install_dependencies(&staged.manifest.dir, opts.env.as_deref()).await
    {
        files::run(move |fs| staged.discard(fs)).await;
        return Err(err);
    }
    Ok(staged)
}

fn load_source_manifest(
    fs: &Fs,
    source_dir: &str,
    display_source: &str,
) -> Result<Manifest, Error> {
    let manifest_path = filepath::join(&[source_dir, MANIFEST_NAME]);
    let manifest = match load_manifest(fs, &manifest_path) {
        Ok(manifest) => manifest,
        Err(err) => {
            if err.not_exist
                && fs
                    .metadata(filepath::join(&[source_dir, crate::modules::MANIFEST_NAME]))
                    .is_ok_and(|info| info.is_file())
            {
                return Err(Error::new(format!(
                    "{display_source} contains {}, not {MANIFEST_NAME}: this is a module, not a plugin. Install it into a profile with attn module install {display_source}",
                    crate::modules::MANIFEST_NAME
                )));
            }
            return Err(Error::new(format!("load source manifest: {err}")));
        }
    };
    if !is_install_name(&manifest.name) {
        return Err(Error::new(format!(
            "name {} cannot be used as an install directory",
            quote(&manifest.name)
        )));
    }
    Ok(manifest)
}

fn make_plugin_directory(fs: &Fs, plugin_dir: &str) -> Result<(), Error> {
    filepath::mkdir_all(fs, plugin_dir, 0o755)
        .map_err(|err| Error::new(format!("create plugin directory: {err}")))
}

fn copy_to_staging(
    fs: &Fs,
    source_dir: &str,
    plugin_dir: &str,
    mut provenance: Provenance,
) -> Result<Staged, Error> {
    let source_manifest = load_source_manifest(fs, source_dir, &provenance.source)?;
    make_plugin_directory(fs, plugin_dir)?;
    let prefix = format!(".{}.install-", source_manifest.name);
    let mut staging = Scratch::make(fs, plugin_dir, &prefix)
        .map_err(|err| Error::new(format!("create staging install directory: {err}")))?;
    let filled = copy_tree(fs, source_dir, staging.path()).and_then(|()| {
        provenance.installed_at = rfc3339_nano(clock::process().wall());
        write_provenance(fs, staging.path(), &provenance)?;
        load_manifest(fs, &filepath::join(&[staging.path(), MANIFEST_NAME]))
            .map_err(|err| Error::new(format!("validate installed manifest: {err}")))
    });
    match filled {
        Ok(manifest) => Ok(Staged {
            manifest,
            placing: Placing::Staging(staging),
        }),
        Err(err) => {
            staging.remove(fs);
            Err(err)
        }
    }
}

pub async fn replace_source(
    ctx: &CancelCtx,
    source: &str,
    plugin_dir: &str,
    opts: &InstallOptions,
) -> Result<(Manifest, SwapHandle), Error> {
    let staged = stage_source(ctx, source, plugin_dir, opts).await?;
    staged.replace(plugin_dir).await
}

pub async fn update(
    ctx: &CancelCtx,
    name: &str,
    plugin_dir: &str,
    opts: &InstallOptions,
) -> Result<(Manifest, SwapHandle), Error> {
    let current = installed_plugin_on_disk(name, plugin_dir).await?;
    let shown = quote(&current.name);
    if !current.link_target.is_empty() {
        return Err(Error::new(format!(
            "plugin {shown} is linked to {}; use reload to pick up its changes",
            current.link_target
        )));
    }
    if current.source.is_empty() {
        return Err(Error::new(format!(
            "plugin {shown} has no recorded source; install it again from its source"
        )));
    }
    if current.source.contains(REDACTED_SECRET) {
        return Err(Error::new(format!(
            "plugin {shown} was installed from {}, recorded without its credentials; install it again from its source",
            current.source
        )));
    }
    let mut staged = stage_source(ctx, &current.source, plugin_dir, opts).await?;
    if staged.manifest.name != current.name {
        let found = quote(&staged.manifest.name);
        files::run(move |fs| staged.discard(fs)).await;
        return Err(Error::new(format!(
            "source {} now holds plugin {found}, not {shown}",
            current.source
        )));
    }
    staged.replace(plugin_dir).await
}

async fn installed_plugin_on_disk(name: &str, plugin_dir: &str) -> Result<Manifest, Error> {
    let (name, plugin_dir) = (name.to_owned(), plugin_dir.to_owned());
    files::outside(move |fs| installed_plugin(fs, &plugin_dir, &name)).await
}

#[derive(Clone, Debug, Default)]
pub struct ReloadOptions {
    pub env: Option<Vec<String>>,
    pub skip_install: bool,
}

pub async fn prepare_reload(
    name: &str,
    plugin_dir: &str,
    opts: &ReloadOptions,
) -> Result<Manifest, Error> {
    let manifest = installed_plugin_on_disk(name, plugin_dir).await?;
    if !opts.skip_install && manifest.has_process() {
        install_dependencies(&manifest.dir, opts.env.as_deref()).await?;
    }
    Ok(manifest)
}

pub async fn replace_link_path(
    source_dir: &str,
    plugin_dir: &str,
    opts: &InstallOptions,
) -> Result<(Manifest, SwapHandle), Error> {
    let staged = stage_link(source_dir, plugin_dir, opts).await?;
    staged.replace(plugin_dir).await
}

async fn stage_link(
    source_dir: &str,
    plugin_dir: &str,
    opts: &InstallOptions,
) -> Result<Staged, Error> {
    let source_dir = resolve_source_directory(source_dir.trim())?;
    let (source, installed) = (source_dir.clone(), plugin_dir.to_owned());
    let manifest = files::outside(move |fs| {
        let manifest = load_source_manifest(fs, &source, &source)?;
        make_plugin_directory(fs, &installed)?;
        if path_within_dir(&installed, &source) {
            return Err(Error::new(format!(
                "source {} is inside the plugin directory; use install instead",
                quote(&source)
            )));
        }
        Ok(manifest)
    })
    .await?;
    if manifest.has_process() {
        install_dependencies(&source_dir, opts.env.as_deref()).await?;
    }
    Ok(Staged {
        manifest,
        placing: Placing::Link(source_dir),
    })
}

fn linked_plugin_target(fs: &Fs, link_path: &str) -> Result<String, Error> {
    let target = fs
        .read_link(link_path)
        .map_err(|err| Error::from(PathError::new("readlink", link_path, err)))?;
    let mut target = target.to_string_lossy().into_owned();
    if !filepath::is_abs(&target) {
        target = filepath::join(&[&filepath::dir(link_path), &target]);
    }
    let shown = quote(&target);
    let info = fs.metadata(&target).map_err(|err| {
        let err = PathError::new("stat", &target, err);
        Error::new(format!("linked plugin target {shown}: {err}"))
    })?;
    if !info.is_dir() {
        return Err(Error::new(format!(
            "linked plugin target {shown} is not a directory"
        )));
    }
    Ok(filepath::clean(&target))
}

pub fn remove(fs: &Fs, plugin_dir: &str, name: &str) -> Result<(), Error> {
    let name = name.trim();
    let shown = quote(name);
    if !is_install_name(name) {
        return Err(Error::new(format!("invalid plugin name {shown}")));
    }
    check_no_pending_swap(fs, plugin_dir, name)?;
    let path = filepath::join(&[plugin_dir, name]);
    let info = fs.symlink_metadata(&path).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            return Error::new(format!("plugin {shown} is not installed"));
        }
        let err = PathError::new("lstat", &path, err);
        Error::new(format!("inspect plugin {shown}: {err}"))
    })?;
    if info.is_symlink() {
        return fs.remove_file(&path).map_err(|err| {
            let err = PathError::new("remove", &path, err);
            Error::new(format!("unlink plugin {shown}: {err}"))
        });
    }
    remove_all(fs, &path).map_err(|err| Error::new(format!("remove plugin {shown}: {err}")))
}

pub fn valid_install_name(name: &str) -> bool {
    !name.is_empty() && is_install_name(name)
}

fn is_install_name(name: &str) -> bool {
    !name.starts_with('.') && name == filepath::base(name) && !name.contains(['/', '\\'])
}

fn path_within_dir(root: &str, target: &str) -> bool {
    filepath::rel(root, target).is_ok_and(|rel| rel != ".." && !rel.starts_with("../"))
}

async fn install_dependencies(plugin_dir: &str, env: Option<&[String]>) -> Result<(), Error> {
    let never = CancelCtx::background();
    let args = ["bun", "install"];
    let keep = Keep::OutputAndErrors;
    let (output, ended) = env_command(&never, &args, Some(plugin_dir), env, keep).await;
    ended.map_err(|err| {
        Error::new(match tolerant_text(&output).trim() {
            "" => format!("run bun install: {err}"),
            details => format!("run bun install: {err}: {details}"),
        })
    })
}

// Linux's PATH_MAX. A folder path past it cannot be made, and an archive can name one of 500,000 parts.
const LONGEST_PATH: usize = 4096;

fn make_folders(fs: &Fs, path: &str, mode: u32) -> Result<(), PathError> {
    let end = path.as_bytes().get(LONGEST_PATH..).and_then(|past| {
        let slash = past.iter().position(|byte| *byte == b'/');
        slash.map(|at| LONGEST_PATH + at)
    });
    let mut at = &path[..end.unwrap_or(path.len())];
    let mut missing = Vec::new();
    loop {
        match fs.metadata(at) {
            Ok(info) if info.is_dir() => break,
            Ok(_) => {
                let err = std::io::Error::from(ErrorKind::NotADirectory);
                return Err(PathError::new("mkdir", at, err));
            }
            Err(_) => missing.push(at),
        }
        match at.trim_end_matches('/').rfind('/') {
            Some(above) if above > 0 => at = &at[..above],
            _ => break,
        }
    }
    for folder in missing.into_iter().rev() {
        if let Err(err) = fs.create_dir(folder, mode) {
            let made_meanwhile = err.kind() == ErrorKind::AlreadyExists
                && fs.symlink_metadata(folder).is_ok_and(|info| info.is_dir());
            if !made_meanwhile {
                return Err(PathError::new("mkdir", folder, err));
            }
        }
    }
    Ok(())
}

fn copy_tree(fs: &Fs, source_dir: &str, target_dir: &str) -> Result<(), Error> {
    filepath::walk_dir(
        fs,
        source_dir,
        &mut |path, entry: Result<FileType, PathError>| {
            let kind = entry?;
            let rel = filepath::rel(source_dir, path)
                .map_err(|err| Error::new(format!("relative plugin path: {err}")))?;
            if rel == "." {
                make_folders(fs, target_dir, 0o755)?;
                return Ok(Walk::On);
            }
            if kind.is_dir() && filepath::base(path) == ".git" {
                return Ok(Walk::PastDir);
            }

            let target_path = filepath::join(&[target_dir, &rel]);
            let info = fs.symlink_metadata(path).map_err(|err| {
                let err = PathError::new("lstat", path, err);
                Error::new(format!("inspect {rel}: {err}"))
            })?;
            let mode = info.permissions().mode() & 0o777;
            if kind.is_symlink() {
                return Err(Error::new(format!(
                    "copy {rel}: symlinks are not supported in plugin installs"
                )));
            }
            if kind.is_dir() {
                make_folders(fs, &target_path, mode)
                    .map_err(|err| Error::new(format!("create directory {rel}: {err}")))?;
            } else if info.is_file() {
                copy_regular_file(fs, path, &target_path, mode)
                    .map_err(|err| Error::new(format!("copy file {rel}: {err}")))?;
            } else {
                return Err(Error::new(format!("copy {rel}: unsupported file type")));
            }
            Ok(Walk::On)
        },
    )
}

fn copy_regular_file(
    fs: &Fs,
    source_path: &str,
    target_path: &str,
    mode: u32,
) -> Result<(), PathError> {
    let mut source = fs
        .open(OpenOptions::new().read(true), source_path)
        .map_err(|err| PathError::new("open", source_path, err))?;
    let mut how = OpenOptions::new();
    how.write(true).create_new(true).mode(mode);
    let mut target = fs
        .open(&how, target_path)
        .map_err(|err| PathError::new("open", target_path, err))?;
    std::io::copy(&mut source, &mut target)
        .map_err(|err| PathError::new("write", target_path, err))?;
    Ok(())
}
