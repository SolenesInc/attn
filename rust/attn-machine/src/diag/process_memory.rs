use std::collections::BTreeMap;

use attn_protocol::AppPerformance;
use attn_rt::CancelCtx;
use attn_rt::files::Fs;
use serde::Serialize;

use super::system;

pub const ROLE_DAEMON: &str = "daemon";
pub const ROLE_PTY_HOST: &str = "pty_host";
pub const ROLE_APP: &str = "app";
pub const ROLE_WEBKIT_CONTENT: &str = "webkit_content";
pub const ROLE_WEBKIT_GPU: &str = "webkit_gpu";
pub const ROLE_WEBKIT_NETWORKING: &str = "webkit_networking";
pub const ROLE_CHROMIUM_RENDERER: &str = "chromium_renderer";
pub const ROLE_CHROMIUM_GPU: &str = "chromium_gpu";
pub const ROLE_CHROMIUM_NETWORK: &str = "chromium_network";
pub const ROLE_CHROMIUM_STORAGE: &str = "chromium_storage";
pub const ROLE_CHROMIUM_UTILITY: &str = "chromium_utility";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Process {
    pub pid: i32,
    pub name: String,
    /// Zero on Linux, which does not tell it.
    pub footprint_bytes: u64,
    pub resident_bytes: u64,
}

/// None for a process that is gone or another user's.
pub fn read_process(fs: &Fs, pid: i32) -> Option<Process> {
    system::read_process(fs, pid)
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct RoleMemory {
    pub role: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub shell: String,
    pub count: usize,
    pub resident_bytes: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub footprint_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split: Option<WebContentSplit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub performance: Option<AppPerformance>,
    #[serde(skip)]
    pub(super) pids: Vec<i32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WebContentSplit {
    pub webkit_malloc_bytes: u64,
    pub owned_graphics_bytes: u64,
    pub gigacage_bytes: u64,
}

/// The memory of attn's processes, summed for each role.
#[derive(Clone, Debug, Default)]
pub struct RoleMemories(pub(super) BTreeMap<&'static str, RoleMemory>);

impl RoleMemories {
    pub fn add(&mut self, role: &'static str, process: &Process) {
        let memory = self.0.entry(role).or_insert_with(|| RoleMemory {
            role,
            ..RoleMemory::default()
        });
        memory.count += 1;
        memory.pids.push(process.pid);
        memory.resident_bytes += process.resident_bytes;
        memory.footprint_bytes += process.footprint_bytes;
    }

    pub fn add_app(&mut self, shell: &str, process: &Process) {
        self.add(ROLE_APP, process);
        if let Some(app) = self.0.get_mut(ROLE_APP) {
            app.shell = shell.into();
        }
    }

    /// The processes that WebKit runs for the app.
    pub fn add_webkit_processes(&mut self, fs: &Fs, app: i32) {
        for process in system::processes_of(fs, app) {
            if let Some(role) = webkit_role(&process.name) {
                self.add(role, &process);
            }
        }
    }

    /// The processes that Chromium runs for the app, on macOS.
    pub fn add_chromium_helpers(&mut self, fs: &Fs, app: i32) {
        for (pid, args) in system::child_arguments(app) {
            let role = chromium_role(&args);
            if let Some((role, process)) = role.zip(read_process(fs, pid)) {
                self.add(role, &process);
            }
        }
    }

    /// Fills in what the memory of WebKit's content processes is made of, on macOS.
    pub async fn split_web_content(&mut self, ctx: &CancelCtx) -> Result<(), String> {
        let Some(content) = self.0.get_mut(ROLE_WEBKIT_CONTENT) else {
            return Ok(());
        };
        content.split = system::web_content_split(ctx, &content.pids).await?;
        Ok(())
    }

    /// In the order of the roles' names.
    pub fn sorted(self) -> Vec<RoleMemory> {
        self.0.into_values().collect()
    }
}

/// macOS gives the whole name, Linux its first 15 bytes.
fn webkit_role(name: &str) -> Option<&'static str> {
    let named = |mac: &str, linux: &str| name.starts_with(mac) || name.starts_with(linux);
    if named("com.apple.WebKit.WebContent", "WebKitWebProces") {
        Some(ROLE_WEBKIT_CONTENT)
    } else if named("com.apple.WebKit.GPU", "WebKitGPUProces") {
        Some(ROLE_WEBKIT_GPU)
    } else if named("com.apple.WebKit.Networking", "WebKitNetworkPr") {
        Some(ROLE_WEBKIT_NETWORKING)
    } else {
        None
    }
}

/// The role that Chromium started a helper for, from its arguments.
pub fn chromium_role(args: &[String]) -> Option<&'static str> {
    let last = |flag: &str| args.iter().rev().find_map(|arg| arg.strip_prefix(flag));
    let service = last("--utility-sub-type=").unwrap_or_default();
    match last("--type=").unwrap_or_default() {
        "" => None,
        "renderer" => Some(ROLE_CHROMIUM_RENDERER),
        "gpu-process" => Some(ROLE_CHROMIUM_GPU),
        _ if service.starts_with("network.") => Some(ROLE_CHROMIUM_NETWORK),
        _ if service.starts_with("storage.") => Some(ROLE_CHROMIUM_STORAGE),
        _ => Some(ROLE_CHROMIUM_UTILITY),
    }
}
