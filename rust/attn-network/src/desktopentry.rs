//! The desktop entry that opens attn's links on Linux.

use attn_foundation::config::{env, user_home_dir};
use attn_foundation::launchenv::look_path;
use attn_machine::run::combined_output;
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{is_abs, join, mkdir_all};
use attn_rt::golang::quote;
use attn_rt::golang::text::{PathError, os_error};

use crate::disk;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub app_name: String,
    pub exec: String,
    pub scheme: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub path: String,
    pub ran: Vec<String>,
    pub missing_tools: Vec<String>,
}

pub fn file_name(app_name: &str) -> String {
    format!("{app_name}-handler.desktop")
}

pub fn dir() -> String {
    let data_home = env("XDG_DATA_HOME");
    if !data_home.trim().is_empty() {
        return join(&[data_home.trim(), "applications"]);
    }
    let home = user_home_dir().unwrap_or_else(|| "/tmp".into());
    join(&[&home, ".local", "share", "applications"])
}

pub fn path(app_name: &str) -> String {
    join(&[&dir(), &file_name(app_name)])
}

impl Entry {
    fn validate(&self) -> Result<(), String> {
        let Entry {
            app_name,
            exec,
            scheme,
        } = self;
        if app_name.trim().is_empty() {
            return Err("desktop entry needs an app name".into());
        }
        if scheme.trim().is_empty() {
            return Err(format!("desktop entry for {app_name} needs a URL scheme"));
        }
        if !is_abs(exec) {
            let exec = quote(exec);
            return Err(format!(
                "desktop entry for {app_name} needs an absolute executable path, got {exec}"
            ));
        }
        for field in [app_name, scheme, exec] {
            if field.contains(['\n', '\r', '"']) {
                let field = quote(field);
                return Err(format!(
                    "desktop entry for {app_name} cannot contain a newline or quote: {field}"
                ));
            }
        }
        Ok(())
    }

    pub fn render(&self) -> Result<String, String> {
        self.validate()?;
        Ok(format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec={} %u\nTerminal=false\nNoDisplay=true\nMimeType=x-scheme-handler/{};\n",
            self.app_name,
            exec_argument(&self.exec),
            self.scheme
        ))
    }
}

fn exec_argument(path: &str) -> String {
    let path = path.replace('%', "%%");
    if !path.contains(|c| " \t\n'\\><~|&;$*?#()`".contains(c)) {
        return path;
    }
    let mut quoted = String::from('"');
    for c in path.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '`' | '$' => quoted.extend(['\\', '\\', c]),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

fn write_entry(fs: &Fs, dir: &str, name: &str, body: &str) -> Result<String, String> {
    mkdir_all(fs, dir, 0o755).map_err(|err| format!("create {dir}: {err}"))?;
    let path = join(&[dir, name]);
    let staged = format!("{path}.tmp");
    disk::write(fs, &staged, body, 0o644).map_err(|err| format!("write {staged}: {err}"))?;
    fs.rename(&staged, &path)
        .map_err(|err| format!("install {path}: rename {staged} {path}: {}", os_error(&err)))?;
    Ok(path)
}

async fn has_tool(name: &'static str) -> bool {
    files::outside(move |fs| look_path(fs, name).is_some()).await
}

pub async fn install(entry: &Entry) -> Result<Report, String> {
    let body = entry.render()?;
    let (dir, name) = (dir(), file_name(&entry.app_name));
    let written = {
        let (dir, name) = (dir.clone(), name.clone());
        files::run(move |fs| write_entry(fs, &dir, &name, &body)).await?
    };
    let mut report = Report {
        path: written,
        ..Report::default()
    };
    let mime_type = format!("x-scheme-handler/{}", entry.scheme);
    let commands: [(&str, &[&str]); 2] = [
        ("update-desktop-database", &[&dir]),
        ("xdg-mime", &["default", &name, &mime_type]),
    ];
    for (tool, args) in commands {
        if !has_tool(tool).await {
            report.missing_tools.push(tool.into());
            continue;
        }
        run(tool, args).await?;
        report.ran.push(tool.into());
    }
    Ok(report)
}

async fn run(tool: &str, args: &[&str]) -> Result<(), String> {
    let ran = combined_output(&CancelCtx::background(), tool, args).await;
    ran.ended
        .map_err(|err| format!("{tool}: {err}: {}", ran.output.trim()))
}

/// False when there was no entry to remove.
pub async fn remove(app_name: &str) -> Result<bool, String> {
    let path = path(app_name);
    let removed = files::run(move |fs| match fs.remove_file(&path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!(
            "remove {path}: {}",
            PathError::new("remove", &path, err)
        )),
        Ok(()) => Ok(true),
    });
    if !removed.await? {
        return Ok(false);
    }
    if has_tool("update-desktop-database").await {
        run("update-desktop-database", &[&dir()]).await?;
    }
    Ok(true)
}
