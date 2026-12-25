use std::ffi::CStr;
use std::io::ErrorKind;
use std::mem;
use std::os::unix::fs::MetadataExt;

use attn_foundation::config;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;

/// The one instance whose data, port and app this build may use as its own. The build of that instance's app names it, and
/// it is never production.
pub const BUILT_FOR: Option<&str> = option_env!("ATTND_BUILT_FOR_INSTANCE");
const _: () = if let Some(name) = BUILT_FOR {
    assert!(
        is_other_than_production(name),
        "ATTND_BUILT_FOR_INSTANCE must name an instance other than production"
    );
};

const fn is_other_than_production(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 16 || bytes[0] == b'-' {
        return false;
    }
    let mut at = 0;
    while at < bytes.len() {
        if !matches!(bytes[at], b'a'..=b'z' | b'0'..=b'9' | b'-') {
            return false;
        }
        at += 1;
    }
    !matches!(bytes, b"default")
}

pub fn is_built_for(instance: &str) -> bool {
    BUILT_FOR == Some(instance)
}

/// This daemon runs only a part of attn. On the data of an instance it would leave the work of the other parts undone, so
/// it starts only where a data directory and a port of its own are named, or as the instance it was built for.
pub fn check(fs: &Fs) -> Result<(), String> {
    let named: &[&str] = match is_built_for(&config::instance()) {
        true => &[],
        false => &["ATTN_DATA_DIR", "ATTN_WS_PORT"],
    };
    for name in named {
        if config::trimmed_env(name).is_empty() {
            return Err(format!(
                "refusing to start: {name} is not set. This daemon runs only a part of attn, so it opens no instance's data and does not read ATTN_INSTANCE. Name a data directory of its own in ATTN_DATA_DIR and a port in ATTN_WS_PORT"
            ));
        }
    }
    let resolved = |path: &str| {
        config::canonical_runtime_path(fs, path)
            .map_err(|err| format!("refusing to start: resolve {path}: {err}"))
    };
    let database = format!("{}/home.db", config::data_dir());
    let named = config::db_path();
    if resolved(&named)? != resolved(&database)? {
        return Err(format!(
            "refusing to start: ATTN_DB_PATH is {named}, and this daemon opens only {database}"
        ));
    }
    let home = config::user_home_dir().ok_or(
        "refusing to start: HOME is not set, so this daemon cannot tell which folders hold an instance's data",
    )?;
    let home = resolved(&home)?;
    let mut folders = vec![config::data_dir(), config::socket_path()];
    folders.extend(database_files());
    for path in &folders {
        let at = resolved(path)?;
        if let Some(holder) = instance_folder(fs, &home, &at, BUILT_FOR)? {
            return Err(format!(
                "refusing to start: {path} is in {home}/{holder}, where an attn instance keeps its data, and this daemon runs only a part of attn"
            ));
        }
    }
    refuse_real_folders(fs, &folders)
}

/// Refuses the instance that a command of this program would act on when it is a real one.
#[allow(clippy::disallowed_methods)]
pub fn check_command() -> Result<(), String> {
    let mut places = vec![
        config::data_dir(),
        filepath::dir(&config::db_path()),
        filepath::dir(&config::socket_path()),
        config::socket_path(),
    ];
    places.extend(database_files());
    files::here(|fs| refuse_real_folders(fs, &places))
}

/// Each can be a link of its own to the file of another instance.
fn database_files() -> Vec<String> {
    let home = config::db_path();
    let beside = ["machine.db", "mirror.db", "chatlog.db"]
        .map(|name| filepath::join(&[&filepath::dir(&home), name]));
    std::iter::once(home).chain(beside).collect()
}

/// Refuses to speak with a daemon whose port nobody named. The port that belongs to an instance is the same in a scratch
/// HOME, so it leads to the user's own daemon.
pub fn refuse_unnamed_port() -> Result<(), String> {
    if config::trimmed_env("ATTN_WS_PORT").is_empty() && !is_built_for(&config::instance()) {
        return Err("refusing to run: ATTN_WS_PORT is not set, so this would speak with the daemon on the instance's own port, which can be a real one, and this program is not released".into());
    }
    Ok(())
}

/// Refuses folders in which an instance of the user keeps its data. A test names a scratch HOME, so the user's own is the one
/// that the system's list of accounts gives, and an instance in a scratch HOME is no real one.
pub fn refuse_real_folders(fs: &Fs, folders: &[String]) -> Result<(), String> {
    let home = resolved_account_home(fs)?;
    for folder in folders {
        let at = resolved_folder(fs, folder)?;
        if let Some(holder) = instance_folder(fs, &home, &at, BUILT_FOR)? {
            return Err(format!(
                "refusing to run: {folder} is in {home}/{holder}, where an attn instance keeps its data, and this program is not released"
            ));
        }
    }
    Ok(())
}

/// Where an app, the programs of an outpost and those of a release are installed below a home.
const INSTALL_FOLDERS: [&str; 3] = [".local/bin", ".local/share", "Applications"];
/// Where a person or a package manager installs them for the machine.
const MACHINE_INSTALL_FOLDERS: [&str; 3] = ["/Applications", "/usr/local/bin", "/opt/homebrew/bin"];

/// Refuses what belongs to an installed attn in the account's own home, wherever HOME points: a program or an app, what is
/// in one, and a folder that one is in.
pub fn refuse_installed_programs(fs: &Fs, paths: &[String]) -> Result<(), String> {
    refuse_installed_below(fs, &resolved_account_home(fs)?, paths, BUILT_FOR)
}

fn refuse_installed_below(
    fs: &Fs,
    home: &str,
    paths: &[String],
    own: Option<&str>,
) -> Result<(), String> {
    let resolved = |path: &str| resolved_folder(fs, path);
    let mut folders = Vec::new();
    for folder in INSTALL_FOLDERS {
        folders.push(resolved(&filepath::join(&[home, folder]))?);
    }
    for folder in MACHINE_INSTALL_FOLDERS {
        folders.push(resolved(folder)?);
    }
    let own_outpost = match own {
        Some(own) => Some(format!(
            "{}/attn-outpost-instances/{own}",
            resolved(&filepath::join(&[home, ".local/share"]))?
        )),
        None => None,
    };
    for path in paths.iter().filter(|path| !path.is_empty()) {
        // A rename replaces a link itself, and a write follows it.
        let entry = filepath::join(&[&resolved(&filepath::dir(path))?, filepath::base(path)]);
        let target = resolved(path)?;
        let is_installed = |path: &str| {
            !is_own_outpost_program(fs, own_outpost.as_deref(), path)
                && folders.iter().any(|at| concerns_install(fs, at, path))
        };
        if is_installed(&entry) || is_installed(&target) {
            return Err(format!(
                "refusing to run: {path} is where attn is installed for {home}, and this program is not released"
            ));
        }
    }
    Ok(())
}

/// Whether `path` is, or is in, the folder of the outpost programs of the instance this build is for. A folder that is a
/// link leads elsewhere, so it is no folder of that instance.
fn is_own_outpost_program(fs: &Fs, own_outpost: Option<&str>, path: &str) -> bool {
    own_outpost.is_some_and(|own| {
        !fs.symlink_metadata(own).is_ok_and(|at| at.is_symlink()) && is_in(fs, path, own)
    })
}

/// Whether `path` is, is in, or holds an attn that is installed in `folder`.
fn concerns_install(fs: &Fs, folder: &str, path: &str) -> bool {
    let is_attn = |at: &String| {
        let name = filepath::base(at).to_lowercase();
        name.trim_start_matches('.').starts_with("attn")
            && same_place(fs, &filepath::dir(at), folder)
    };
    is_in(fs, folder, path) || upward(path).any(|at| is_attn(&at))
}

/// The folder of `home` that holds another instance's data than `own`'s and that `path` is in. The folder can be a link to
/// another place.
fn instance_folder(
    fs: &Fs,
    home: &str,
    path: &str,
    own: Option<&str>,
) -> Result<Option<String>, String> {
    let own = own.map(|own| format!(".attn-{own}"));
    let is_instance = |name: &str| {
        let name = name.to_lowercase();
        (name == ".attn" || name.starts_with(".attn-")) && own.as_ref() != Some(&name)
    };
    let named = upward(path)
        .find(|at| is_instance(filepath::base(at)) && same_place(fs, &filepath::dir(at), home));
    if let Some(at) = named {
        return Ok(Some(filepath::base(&at).to_string()));
    }
    let entries = match fs.read_dir(home) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("refusing to run: read {home}: {}", os_error(&err))),
    };
    let mut names = entries
        .iter()
        .map(|entry| entry.file_name().to_string_lossy().into_owned());
    Ok(names.find(|name| is_instance(name) && is_in(fs, path, &filepath::join(&[home, name]))))
}

/// A path and each folder above it.
fn upward(path: &str) -> impl Iterator<Item = String> {
    std::iter::successors(Some(path.to_string()), |at| {
        let above = filepath::dir(at);
        (above != *at).then_some(above)
    })
}

/// Whether two names lead to one folder. macOS takes a name in either letter case.
fn same_place(fs: &Fs, one: &str, other: &str) -> bool {
    let place = |path: &str| fs.metadata(path).ok().map(|info| (info.dev(), info.ino()));
    one == other || place(one).is_some_and(|here| place(other) == Some(here))
}

fn is_in(fs: &Fs, path: &str, folder: &str) -> bool {
    upward(path).any(|at| same_place(fs, &at, folder))
}

pub fn account_home() -> Option<String> {
    let mut buffer = vec![0; 16 << 10];
    let mut account: libc::passwd = unsafe { mem::zeroed() };
    let mut found = std::ptr::null_mut();
    let failed = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &raw mut account,
            buffer.as_mut_ptr(),
            buffer.len(),
            &raw mut found,
        )
    };
    if failed != 0 || found.is_null() {
        return None;
    }
    let home = unsafe { CStr::from_ptr(account.pw_dir) };
    Some(home.to_string_lossy().into_owned()).filter(|home| !home.is_empty())
}

/// Refuses paths in the folders of the user's own home where apps are installed and keep their data. XDG_DATA_HOME can lead
/// there while HOME is a scratch one.
pub fn refuse_app_folders(fs: &Fs, paths: &[String]) -> Result<(), String> {
    let home = resolved_account_home(fs)?;
    for path in paths {
        let at = resolved_folder(fs, path)?;
        for folder in APP_FOLDERS {
            let holder = filepath::join(&[&home, folder]);
            if is_in(fs, &at, &holder) {
                return Err(format!(
                    "refusing to run: {path} is in {holder}, where the user's own apps are, and this program is not released"
                ));
            }
        }
    }
    Ok(())
}

const APP_FOLDERS: [&str; 4] = [
    ".local/share",
    ".config",
    "Applications",
    "Library/Application Support",
];

fn resolved_folder(fs: &Fs, path: &str) -> Result<String, String> {
    match config::canonical_runtime_path(fs, path) {
        // A file stands where a folder should, so nothing can be written there and the command says so itself.
        Err(err) if err.err.kind() == ErrorKind::NotADirectory => Ok(filepath::clean(path)),
        resolved => resolved.map_err(|err| format!("refusing to run: resolve {path}: {err}")),
    }
}

fn resolved_account_home(fs: &Fs) -> Result<String, String> {
    let home = account_home()
        .ok_or("refusing to run: no home folder is recorded for this account, so this program cannot tell which folders hold an instance's data")?;
    resolved_folder(fs, &home)
}

#[cfg(test)]
mod tests {
    use super::{instance_folder, is_other_than_production, refuse_installed_below};
    use attn_rt::files;

    #[test]
    #[allow(clippy::disallowed_methods)]
    fn an_instance_is_found_behind_a_link() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let root = root.to_str().unwrap();
        files::here(|fs| {
            for folder in ["home/.attn", "disk/dev", "disk/other"] {
                fs.create_dir_all(format!("{root}/{folder}"), 0o755)
                    .unwrap();
            }
            fs.symlink(format!("{root}/disk/dev"), format!("{root}/home/.attn-dev"))
                .unwrap();
            let home = format!("{root}/home");
            for (path, holder) in [
                ("home/.attn", Some(".attn")),
                ("home/.attn/files", Some(".attn")),
                ("home/.attn-new", Some(".attn-new")),
                ("home/.ATTN-Dev/files", Some(".ATTN-Dev")),
                ("disk/dev", Some(".attn-dev")),
                ("disk/dev/files", Some(".attn-dev")),
                ("disk/other", None),
                ("disk/device", None),
                ("home/.attnx", None),
                ("home", None),
            ] {
                let found = instance_folder(fs, &home, &format!("{root}/{path}"), None);
                assert_eq!(found.unwrap().as_deref(), holder, "{path}");
            }
        });
    }

    #[test]
    #[allow(clippy::disallowed_methods)]
    fn a_build_for_one_instance_opens_no_other() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let root = root.to_str().unwrap();
        files::here(|fs| {
            for folder in ["home/.attn", "home/.attn-rust", "disk/shared"] {
                fs.create_dir_all(format!("{root}/{folder}"), 0o755)
                    .unwrap();
            }
            let home = format!("{root}/home");
            for (path, holder) in [
                ("home/.attn-rust", None),
                ("home/.attn-rust/files", None),
                ("home/.ATTN-Rust/files", None),
                ("home/.attn", Some(".attn")),
                ("home/.attn/.attn-rust", Some(".attn")),
                ("home/.attn-rusty", Some(".attn-rusty")),
                ("home/.attn-dev", Some(".attn-dev")),
            ] {
                let found = instance_folder(fs, &home, &format!("{root}/{path}"), Some("rust"));
                assert_eq!(found.unwrap().as_deref(), holder, "{path}");
            }
            for link in ["home/.attn-dev", "home/.attn-new"] {
                fs.symlink(format!("{root}/disk/shared"), format!("{root}/{link}"))
                    .unwrap();
            }
            for own in ["dev", "new"] {
                let shared = format!("{root}/disk/shared/home.db");
                let found = instance_folder(fs, &home, &shared, Some(own));
                assert!(found.unwrap().is_some(), "{own} shares its folder");
            }
        });
    }

    #[test]
    fn no_build_is_for_production() {
        for (name, allowed) in [
            ("rust", true),
            ("agent-7", true),
            ("", false),
            ("default", false),
            ("Default", false),
            ("-rust", false),
            ("rust ", false),
            ("a-name-of-17-byte", false),
        ] {
            assert_eq!(is_other_than_production(name), allowed, "{name:?}");
        }
    }

    #[test]
    #[allow(clippy::disallowed_methods)]
    fn an_installed_attn_is_not_replaced() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let root = root.to_str().unwrap();
        let home = format!("{root}/home");
        files::here(|fs| {
            fs.create_dir_all(format!("{home}/.local/bin/attnd"), 0o755)
                .unwrap();
            fs.create_dir_all(format!("{root}/scratch"), 0o755).unwrap();
            fs.symlink(format!("{home}/.local/bin"), format!("{root}/linked"))
                .unwrap();
            fs.symlink("../../scratch/build", format!("{home}/.local/bin/attn"))
                .unwrap();
            fs.symlink(
                format!("{home}/.local/bin/attnd"),
                format!("{root}/scratch/attnd"),
            )
            .unwrap();
            for (path, refused) in [
                ("home/.local/bin/attn", true),
                ("home/.local/bin/attnd.previous", true),
                ("home/.local/bin/.attn.new", true),
                ("home/.local/bin", true),
                ("home/.local", true),
                ("home", true),
                ("", true),
                ("home/.local/share/attn-dev/bin/attnd", true),
                ("home/.local/share/attn-outpost-instances/x/attn", true),
                ("home/Applications/attn.app", true),
                ("home/x/../.local/bin/attn", true),
                ("linked/attn-dev", true),
                ("scratch/attnd", true),
                ("home/.local/bin/make", false),
                ("home/.local/binary/attn", false),
                ("home/projects/attn", false),
                ("scratch/.local/bin/attn", false),
            ] {
                let answer = refuse_installed_below(fs, &home, &[format!("{root}/{path}")], None);
                assert_eq!(answer.is_err(), refused, "{path}: {answer:?}");
            }
            for path in ["/Applications/attn.app", "/usr/local/bin/attn"] {
                let answer = refuse_installed_below(fs, &home, &[path.to_string()], None);
                assert!(answer.is_err(), "{path}");
            }
        });
    }

    #[test]
    #[allow(clippy::disallowed_methods)]
    fn a_build_for_one_instance_installs_its_own_outpost_programs() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let root = root.to_str().unwrap();
        let home = format!("{root}/home");
        let outposts = format!("{home}/.local/share/attn-outpost-instances");
        files::here(|fs| {
            fs.create_dir_all(format!("{outposts}/rust"), 0o755)
                .unwrap();
            fs.create_dir_all(format!("{home}/.local/bin"), 0o755)
                .unwrap();
            fs.symlink(format!("{home}/.local/bin"), format!("{outposts}/dev"))
                .unwrap();
            let refused =
                |path: String, own| refuse_installed_below(fs, &home, &[path], Some(own)).is_err();
            for (path, is_refused) in [
                ("rust", false),
                ("rust/attn", false),
                ("rust/.attnd-install-0", false),
                ("rust/../x/attn", true),
                ("rusty/attn", true),
                ("dev/attn", true),
            ] {
                assert_eq!(
                    refused(format!("{outposts}/{path}"), "rust"),
                    is_refused,
                    "{path}"
                );
            }
            assert!(refused(outposts.clone(), "rust"));
            assert!(refused(format!("{outposts}/dev/attn"), "dev"));
            assert!(refused(format!("{home}/.local/bin/attn"), "rust"));
        });
    }
}
