//! Puts a build that a home or another machine sent in the place of an outpost's programs.

use std::fs::{File, OpenOptions, Permissions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use attn::garden::json::{Json, Syntax, only_space_after, parse_first_value};
use attn::go::flag::{Flag, FlagDefault, FlagSet};
use attn_foundation::{buildinfo, config};
use attn_links::bridge::Build;
use attn_links::outpostbuild::{
    HOST_BINARY, Source, cache_dir, check_install_target, forget_source, write_source,
};
use attn_links::selfupdate::write_restart_marker;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, equal_fold, os_error};
use attn_schema::migrations::check_schema;
use sha2::{Digest, Sha256};

use super::analytics::exit;
use super::{disk, errprint, errprintln, outprintln};
use crate::isolation;

const READ_CHUNK_BYTES: usize = 1 << 20;

pub fn install(args: &[String]) {
    end(checked("_outpost-install", args).map(|_| outprintln!("staged")));
}

pub fn switch(args: &[String]) {
    end(checked("_outpost-switch", args).and_then(|install| {
        let switched = disk(|fs| install.switch(fs));
        install.remove_staged();
        switched.map(|()| outprintln!("installed"))
    }));
}

pub fn cache_put(args: &[String]) {
    end(put_cache(args));
}

fn end(done: Result<(), String>) {
    if let Err(err) = done {
        errprintln!("{err}");
        exit(1);
    }
}

/// A program that was sent, and what its sender says of it.
struct Sent {
    path: String,
    size: i64,
    digest: String,
}

impl Sent {
    fn is_named(&self) -> bool {
        !self.path.is_empty() && self.size > 0 && !self.digest.is_empty()
    }

    fn verify(&self, fs: &Fs) -> Result<(), String> {
        let failed = |op, err| PathError::new(op, &self.path, err).to_string();
        let opened = fs.open(OpenOptions::new().read(true), &self.path);
        let mut file = opened.map_err(|err| failed("open", err))?;
        let mut hash = Sha256::new();
        let mut size = 0;
        let mut chunk = vec![0; READ_CHUNK_BYTES];
        loop {
            match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => {
                    hash.update(&chunk[..count]);
                    size += count as i64;
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) => return Err(failed("read", err)),
            }
        }
        if size != self.size {
            return Err(format!("install size={}, received {size} bytes", self.size));
        }
        let received = hash.finalize();
        let received: String = received.iter().map(|byte| format!("{byte:02x}")).collect();
        if received != self.digest {
            return Err(format!(
                "install sha256={}, received {received}",
                self.digest
            ));
        }
        Ok(())
    }
}

struct Install {
    daemon: Sent,
    cli: Sent,
    host: Sent,
    /// Where the CLI goes. The other two go beside it.
    target: String,
    mark_restart: bool,
    build: Build,
    /// Of a machine that sends its own build to its home. Its build is filled in when it is recorded.
    from: Source,
}

const fn flag<'a>(name: &'a str, default: FlagDefault<'a>, usage: &'a str) -> Flag<'a> {
    Flag {
        name,
        default,
        usage,
    }
}

const TEXT: FlagDefault<'_> = FlagDefault::String("");
const SIZE: FlagDefault<'_> = FlagDefault::Int(0);

const INSTALL_FLAGS: &[Flag<'_>] = &[
    flag("size", SIZE, "Expected binary size"),
    flag("sha256", TEXT, "Expected binary sha256"),
    flag("cli", TEXT, "Staged attn CLI path"),
    flag("cli-size", SIZE, "Expected attn CLI size"),
    flag("cli-sha256", TEXT, "Expected attn CLI sha256"),
    flag("host", TEXT, "Staged attn-pty-host path"),
    flag("host-size", SIZE, "Expected attn-pty-host size"),
    flag("host-sha256", TEXT, "Expected attn-pty-host sha256"),
    flag("build", TEXT, "Expected build JSON"),
    flag("target", TEXT, "Install path"),
    flag(
        "mark-restart",
        FlagDefault::Bool(false),
        "Leave the restart marker",
    ),
    flag(
        "from-machine",
        TEXT,
        "Machine id of the machine pushing its own build to its home",
    ),
    flag(
        "from-name",
        TEXT,
        "Name of the machine pushing its own build to its home",
    ),
];

fn parsed<'a>(name: &'a str, flags: &[Flag<'a>], args: &[String]) -> Result<FlagSet<'a>, String> {
    let mut flags = FlagSet::new(name, flags);
    let read = flags.parse(args);
    errprint!("{}", flags.output());
    read.map(|()| flags).map_err(|err| err.to_string())
}

/// An install whose programs are what their sender says, and which this machine can take. What was sent is removed when it
/// is not.
fn checked(name: &str, args: &[String]) -> Result<Install, String> {
    let install = read_install(name, args)?;
    outprintln!("verifying");
    if let Err(err) = disk(|fs| install.check(fs)) {
        install.remove_staged();
        return Err(err);
    }
    Ok(install)
}

fn read_install(name: &str, args: &[String]) -> Result<Install, String> {
    let flags = parsed(name, INSTALL_FLAGS, args)?;
    let text = |name| flags.string(name).to_string();
    let build =
        read_build(flags.string("build")).map_err(|err| format!("expected build: {err}"))?;
    let install = Install {
        daemon: Sent {
            path: config::executable().unwrap_or_default().to_string(),
            size: flags.int("size"),
            digest: text("sha256"),
        },
        cli: Sent {
            path: text("cli"),
            size: flags.int("cli-size"),
            digest: text("cli-sha256"),
        },
        host: Sent {
            path: text("host"),
            size: flags.int("host-size"),
            digest: text("host-sha256"),
        },
        target: text("target"),
        mark_restart: flags.bool("mark-restart"),
        build,
        from: Source {
            machine_id: text("from-machine"),
            name: text("from-name"),
            ..Source::default()
        },
    };
    let sent = [&install.daemon, &install.cli, &install.host];
    if !sent.into_iter().all(Sent::is_named)
        || install.target.is_empty()
        || !flags.args().is_empty()
    {
        return Err(format!(
            "{name} requires --size, --sha256, --cli, --cli-size, --cli-sha256, --host, --host-size, --host-sha256, --build and --target"
        ));
    }
    let installed = install.beside_target("attnd");
    if filepath::clean(&install.daemon.path) == filepath::clean(&installed) {
        return Err(format!(
            "run {name} from a staged binary, not the install path {installed}"
        ));
    }
    let written = [
        install.daemon.path.clone(),
        install.cli.path.clone(),
        install.host.path.clone(),
        install.target.clone(),
        installed,
        install.beside_target(HOST_BINARY),
    ];
    disk(|fs| {
        isolation::refuse_real_folders(fs, &written)?;
        isolation::refuse_installed_programs(fs, &written)
    })?;
    Ok(install)
}

impl Install {
    fn beside_target(&self, name: &str) -> String {
        filepath::join(&[&filepath::dir(&self.target), name])
    }

    fn check(&self, fs: &Fs) -> Result<(), String> {
        self.daemon.verify(fs)?;
        let within = |name: &str, err| format!("{name}: {err}");
        self.cli.verify(fs).map_err(|err| within("attn", err))?;
        self.host
            .verify(fs)
            .map_err(|err| within(HOST_BINARY, err))?;
        let actual = Build {
            version: buildinfo::get().version.clone(),
            source_fingerprint: buildinfo::get().source_fingerprint.clone(),
            protocol_version: attn_protocol::PROTOCOL_VERSION.to_string(),
        };
        if actual != self.build {
            return Err(format!(
                "staged build {actual} differs from home's build {}",
                self.build
            ));
        }
        let mut home = config::user_home_dir().ok_or("$HOME is not defined")?;
        let harness_root = config::env("ATTN_HARNESS_OUTPOST_INSTALL_ROOT");
        if !config::env("ATTN_HARNESS_DATA_DIR").is_empty() && !harness_root.is_empty() {
            home = harness_root;
        }
        check_install_target(&config::instance_label(), &self.target, &home)?;
        check_schema(fs, Path::new(&config::db_path())).map_err(|err| err.to_string())
    }

    fn switch(&self, fs: &Fs) -> Result<(), String> {
        let data_dir = config::data_dir();
        let from_machine = !self.from.machine_id.is_empty();
        if self.mark_restart {
            let reason = match from_machine {
                true => format!("attn is switching to the build of {}", self.from.name),
                false => "attn is switching to the home's new build".into(),
            };
            write_restart_marker(fs, &data_dir, &reason)?;
        }
        replace_keeping_previous(fs, &self.host.path, &self.beside_target(HOST_BINARY))?;
        replace_keeping_previous(fs, &self.daemon.path, &self.beside_target("attnd"))?;
        replace_keeping_previous(fs, &self.cli.path, &self.target)?;
        if !from_machine {
            return Ok(());
        }
        if buildinfo::get().channel != "source" {
            return forget_source(fs, &data_dir);
        }
        let source = Source {
            build: self.build.clone(),
            ..self.from.clone()
        };
        write_source(fs, &data_dir, &source)
    }

    fn remove_staged(&self) {
        for sent in [&self.daemon, &self.cli, &self.host] {
            let _ = disk(|fs| remove(fs, &sent.path));
        }
    }
}

/// Go's json.Unmarshal into a Build, with its words for what is wrong.
fn read_build(text: &str) -> Result<Build, String> {
    let bytes = text.as_bytes();
    let parsed = parse_first_value(bytes).map_err(|err| match err {
        Syntax::EndOfInput => "unexpected end of JSON input".into(),
        Syntax::Invalid(why) => why,
    })?;
    only_space_after(bytes, parsed.rest)?;
    let mut build = Build::default();
    let fields = match parsed.value {
        Json::Null => return Ok(build),
        Json::Object(fields) => fields,
        other => {
            return Err(format!(
                "json: cannot unmarshal {} into Go value of type bridge.Build",
                other.kind()
            ));
        }
    };
    let mut refused = None;
    for (key, value) in fields {
        let mut slots = [
            ("version", &mut build.version),
            ("source_fingerprint", &mut build.source_fingerprint),
            ("protocol_version", &mut build.protocol_version),
        ];
        let Some((name, slot)) = slots.iter_mut().find(|(name, _)| equal_fold(name, &key)) else {
            continue;
        };
        match value {
            Json::String(text) => **slot = text,
            Json::Null => {}
            other => {
                refused.get_or_insert_with(|| {
                    format!(
                        "json: cannot unmarshal {} into Go struct field Build.{name} of type string",
                        other.kind()
                    )
                });
            }
        }
    }
    refused.map_or(Ok(build), Err)
}

const CACHE_FLAGS: &[Flag<'_>] = &[
    flag("build", TEXT, "Build JSON"),
    flag(
        "platform",
        TEXT,
        "Outpost platform, linux/amd64 or linux/arm64",
    ),
    flag("name", TEXT, "attn, attnd or attn-pty-host"),
    flag("size", SIZE, "Expected size"),
    flag("sha256", TEXT, "Expected sha256"),
];

/// Keeps a program that comes on stdin with the builds for outposts.
fn put_cache(args: &[String]) -> Result<(), String> {
    let flags = parsed("_outpost-cache-put", CACHE_FLAGS, args)?;
    let build = read_build(flags.string("build")).map_err(|err| format!("build: {err}"))?;
    let (name, platform) = (flags.string("name"), flags.string("platform"));
    let (size, digest) = (flags.int("size"), flags.string("sha256"));
    if !["attn", "attnd", HOST_BINARY].contains(&name)
        || size <= 0
        || digest.is_empty()
        || !flags.args().is_empty()
    {
        return Err(format!(
            "_outpost-cache-put requires --build, --platform, --name (attn, attnd or {HOST_BINARY}), --size and --sha256"
        ));
    }
    if platform != "linux/amd64" && platform != "linux/arm64" {
        return Err(format!(
            "outpost platform {platform} is unsupported; need linux/amd64 or linux/arm64"
        ));
    }
    let cache = filepath::join(&[&config::data_dir(), "outpost-builds"]);
    let dir = cache_dir(&cache, &build, platform);
    disk(|fs| {
        isolation::refuse_installed_programs(fs, std::slice::from_ref(&dir))?;
        filepath::mkdir_all(fs, &dir, 0o700).map_err(|err| err.to_string())?;
        let made = fs.create_temp(&dir, ".put-");
        let (file, path) = made.map_err(|err| PathError::new("open", &dir, err).to_string())?;
        let part = Sent {
            path: path.to_string_lossy().into_owned(),
            size,
            digest: digest.to_string(),
        };
        let kept = keep_part(fs, file, &part, &filepath::join(&[&dir, name]));
        let _ = remove(fs, &part.path);
        kept
    })
}

fn keep_part(fs: &Fs, mut file: File, part: &Sent, target: &str) -> Result<(), String> {
    let copied = copy_stdin(&mut file, &part.path);
    let closed = files::close(file);
    copied?;
    closed.map_err(|err| PathError::new("close", &part.path, err).to_string())?;
    part.verify(fs)?;
    fs.set_permissions(&part.path, Permissions::from_mode(0o755))
        .map_err(|err| PathError::new("chmod", &part.path, err).to_string())?;
    rename(fs, &part.path, target)
}

fn copy_stdin(to: &mut File, path: &str) -> Result<(), String> {
    let mut stdin = std::io::stdin().lock();
    let mut chunk = vec![0; READ_CHUNK_BYTES];
    loop {
        match stdin.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(count) => to
                .write_all(&chunk[..count])
                .map_err(|err| PathError::new("write", path, err).to_string())?,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(PathError::new("read", "/dev/stdin", err).to_string()),
        }
    }
}

/// Puts a program in the place of another, which stays beside it under the name with .previous.
pub(super) fn replace_keeping_previous(fs: &Fs, staged: &str, target: &str) -> Result<(), String> {
    match fs.metadata(target) {
        Ok(_) => {
            let previous = format!("{target}.previous");
            remove_if_there(fs, &previous).map_err(|err| err.to_string())?;
            fs.hard_link(target, &previous).map_err(|err| {
                let err = os_error(&err);
                format!("keep previous binary: link {target} {previous}: {err}")
            })?;
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(PathError::new("stat", target, err).to_string()),
    }
    rename(fs, staged, target).map_err(|err| format!("replace binary: {err}"))
}

pub(super) fn rename(fs: &Fs, from: &str, to: &str) -> Result<(), String> {
    fs.rename(from, to)
        .map_err(|err| format!("rename {from} {to}: {}", os_error(&err)))
}

/// Go's os.Remove, which takes a file or an empty folder.
fn remove(fs: &Fs, path: &str) -> Result<(), PathError> {
    let Err(err) = fs.remove_file(path) else {
        return Ok(());
    };
    match fs.remove_dir(path) {
        Ok(()) => Ok(()),
        Err(no_dir) if no_dir.kind() == ErrorKind::NotADirectory => {
            Err(PathError::new("remove", path, err))
        }
        Err(kept) => Err(PathError::new("remove", path, kept)),
    }
}

pub(super) fn remove_if_there(fs: &Fs, path: &str) -> Result<(), PathError> {
    match remove(fs, path) {
        Err(err) if err.err.kind() != ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}
