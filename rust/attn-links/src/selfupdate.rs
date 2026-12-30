//! Which kind of install this attn is, where its next version comes from, and the steps that fetch or build it. Putting it
//! in the place of the running one is the helper's work, which goes on while the daemon is down.

pub mod display;
mod log;
mod marker;
mod plan;
mod release;

pub use log::Log;
pub use marker::{
    Failure, restart_marker_path, restart_marker_text, take_failure, write_failure,
    write_restart_marker,
};
pub use plan::{
    BUILD_TIMEOUT_ENV, Plan, STEP_TIMEOUT_ENV, StagedBuild, build_timeout_from_env, check_database,
    install_root, install_staged, limited_step, make_args, read_staged_build,
    step_timeout_from_env,
};
pub use release::{BUNDLE_NAME, Line, Release, find_latest, is_newer};

use attn_rt::files::Fs;
use attn_rt::golang::quote;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    ReleaseApp,
    ReleaseBinary,
    Source,
    NamedInstance,
    Outpost,
    #[default]
    Unknown,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::ReleaseApp => "release_app",
            Kind::ReleaseBinary => "release_binary",
            Kind::Source => "source",
            Kind::NamedInstance => "named_instance",
            Kind::Outpost => "outpost",
            Kind::Unknown => "unknown",
        }
    }

    pub fn label(self) -> String {
        self.as_str().replace('_', " ")
    }
}

/// What this attn knows of itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub channel: String,
    pub fingerprint: String,
    pub repository: String,
    pub instance: String,
    pub enrolled: bool,
    pub executable: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Install {
    pub kind: Kind,
    pub facts: Facts,
}

/// Where the programs of an app are, from its name on.
const IN_BUNDLE: &str = ".app/Contents/MacOS/";

impl Install {
    pub fn detect(facts: Facts) -> Install {
        let kind = match &facts.channel[..] {
            _ if facts.enrolled => Kind::Outpost,
            _ if !facts.instance.is_empty() => Kind::NamedInstance,
            "source" => Kind::Source,
            "release" if facts.executable.contains(IN_BUNDLE) => Kind::ReleaseApp,
            "release" => Kind::ReleaseBinary,
            _ => Kind::Unknown,
        };
        Install { kind, facts }
    }

    pub fn gets_releases(&self) -> bool {
        matches!(self.kind, Kind::ReleaseApp | Kind::ReleaseBinary)
    }

    pub fn refusal_naming_channel(&self) -> String {
        let channel = quote(&self.facts.channel);
        format!(
            "attn cannot update this install: its build channel is {channel}. Install a release, or build from source with make install"
        )
    }
}

/// Puts each of two paths in the place of the other in one step.
pub fn exchange_paths(_: &Fs, a: &str, b: &str) -> std::io::Result<()> {
    let (a, b) = (std::ffi::CString::new(a)?, std::ffi::CString::new(b)?);
    let (here, a, b) = (libc::AT_FDCWD, a.as_ptr(), b.as_ptr());
    #[cfg(target_os = "macos")]
    let done = unsafe { libc::renameatx_np(here, a, here, b, libc::RENAME_SWAP) };
    #[cfg(target_os = "linux")]
    let done = unsafe { libc::renameat2(here, a, here, b, libc::RENAME_EXCHANGE) };
    match done {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}
