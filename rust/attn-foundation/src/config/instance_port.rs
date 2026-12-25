use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;

use super::{data_dir_for_instance, instance_fnv, is_instance_name, normalized};

const DEFAULT_WS_PORT: &str = "9849";
const DEV_WS_PORT: &str = "29849";
const DERIVED_PORT_BASE: u32 = 20000;
const DERIVED_PORT_SPAN: u32 = 9849;
const INSTANCE_PORT_FILE_NAME: &str = "ws-port";

pub fn ws_port_for_instance(fs: &Fs, instance: &str) -> String {
    Ports::new(fs).port(instance)
}

pub fn claim_ws_port_for_instance(fs: &Fs, instance: &str) -> Result<String, String> {
    Ports::new(fs).claim(instance)
}

/// Whether the instance keeps a port of its own. The default and the dev instance have fixed ones.
pub fn keep_ws_port_for_instance(fs: &Fs, instance: &str, port: &str) -> Result<bool, String> {
    match name_or_fixed_port(instance) {
        Err(_) => Ok(false),
        Ok(name) => Ports::new(fs).store(&name, port).map(|()| true),
    }
}

pub fn instances_holding_ws_port(fs: &Fs, port: &str, except: &str) -> Vec<String> {
    let ports = Ports::new(fs);
    let mut names = ports.others("");
    names.insert(0, String::new());
    names.retain(|name| name != except && ports.port(name) == port);
    if let Some(default) = names.first_mut().filter(|name| name.is_empty()) {
        *default = "default".into();
    }
    names
}

struct Ports<'a> {
    fs: &'a Fs,
    base: String,
}

impl<'a> Ports<'a> {
    fn new(fs: &'a Fs) -> Ports<'a> {
        Ports {
            fs,
            base: data_dir_for_instance(""),
        }
    }

    fn port(&self, instance: &str) -> String {
        match name_or_fixed_port(instance) {
            Err(fixed) => fixed.into(),
            Ok(name) => self
                .stored(&name)
                .unwrap_or_else(|| derived_port(&name).to_string()),
        }
    }

    fn claim(&self, instance: &str) -> Result<String, String> {
        let name = match name_or_fixed_port(instance) {
            Err(fixed) => return Ok(fixed.into()),
            Ok(name) => name,
        };
        if let Some(stored) = self.stored(&name) {
            return Ok(stored);
        }
        let others = self.others(&name);
        let held: Vec<String> = others.iter().map(|other| self.port(other)).collect();
        let derived = derived_port(&name) - DERIVED_PORT_BASE;
        for offset in 0..DERIVED_PORT_SPAN {
            let port = DERIVED_PORT_BASE + (derived + offset) % DERIVED_PORT_SPAN;
            let port = port.to_string();
            if !held.contains(&port) {
                self.store(&name, &port)?;
                return Ok(port);
            }
        }
        Err(format!(
            "no free WebSocket port for instance \"{name}\": other instances hold all {DERIVED_PORT_SPAN} ports in {DERIVED_PORT_BASE}-{}",
            DERIVED_PORT_BASE + DERIVED_PORT_SPAN - 1
        ))
    }

    fn dir(&self, name: &str) -> String {
        format!("{}-{name}", self.base)
    }

    fn stored(&self, name: &str) -> Option<String> {
        let path = filepath::join(&[&self.dir(name), INSTANCE_PORT_FILE_NAME]);
        let raw = self.fs.read(path).ok()?;
        let port: u16 = String::from_utf8_lossy(&raw).trim().parse().ok()?;
        (port > 0).then(|| port.to_string())
    }

    fn store(&self, name: &str, port: &str) -> Result<(), String> {
        self.write(name, port)
            .map_err(|err| format!("store WebSocket port for instance \"{name}\": {err}"))
    }

    fn write(&self, name: &str, port: &str) -> Result<(), PathError> {
        let dir = self.dir(name);
        filepath::mkdir_all(self.fs, &dir, 0o700)?;
        let prefix = format!("{INSTANCE_PORT_FILE_NAME}.");
        let (file, staging) = self
            .fs
            .create_temp(&dir, &prefix)
            .map_err(|err| PathError::new("open", &format!("{dir}/{prefix}*"), err))?;
        let target = filepath::join(&[&dir, INSTANCE_PORT_FILE_NAME]);
        let written = files::write_and_close(file, format!("{port}\n").as_bytes())
            .map_err(|(call, err)| PathError::new(call, &staging.to_string_lossy(), err))
            .and_then(|()| {
                self.fs.rename(&staging, &target).map_err(|err| {
                    let ways = format!("{} {target}", staging.display());
                    PathError::new("rename", &ways, err)
                })
            });
        if written.is_err() {
            let _ = self.fs.remove_file(&staging);
        }
        written
    }

    /// The named instances that have a data folder, by name.
    fn others(&self, own: &str) -> Vec<String> {
        let prefix = format!("{}-", filepath::base(&self.base));
        let Ok(entries) = self.fs.list(filepath::dir(&self.base)) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for entry in entries {
            let path = entry.to_string_lossy();
            let called = filepath::base(&path);
            if let Some(name) = called.strip_prefix(&prefix)
                && self
                    .fs
                    .symlink_metadata(&entry)
                    .is_ok_and(|info| info.is_dir())
                && name != own
                && is_instance_name(name)
            {
                names.push(name.to_string());
            }
        }
        names.sort();
        names
    }
}

/// The name of an instance that may keep a port, or the port of one that has a fixed one.
fn name_or_fixed_port(instance: &str) -> Result<String, &'static str> {
    let name = normalized(instance);
    if name == "dev" {
        return Err(DEV_WS_PORT);
    }
    if name == "default" || !is_instance_name(&name) {
        return Err(DEFAULT_WS_PORT);
    }
    Ok(name)
}

fn derived_port(name: &str) -> u32 {
    DERIVED_PORT_BASE + instance_fnv(name) % DERIVED_PORT_SPAN
}
