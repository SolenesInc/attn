//! What manifests, plugin folders, archives and git sources give, against recorded answers.

use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Wake, Waker};
use std::time::Duration;

use attn_git::git::Client;
use attn_modules::plugins::{self, CloneGit, InstallOptions, ReloadOptions, SwapHandle};
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{self, Walk};
use attn_rt::golang::text::PathError;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use regex::Regex;
use serde_json::{Value, json};

#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn values(name: &str) -> Value {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
    let path = format!("{manifest_dir}/testdata/{name}");
    files::here(|fs| {
        serde_json::from_slice(&fs.read(&path).expect("the values Go printed")).expect("JSON")
    })
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn each(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().expect("a list").iter()
}

#[derive(Clone)]
struct Root(String);

impl Root {
    fn at(&self, rel: &str) -> String {
        if rel.is_empty() {
            return String::new();
        }
        format!("{}/{rel}", self.0)
    }

    fn filled(&self, value: &str) -> String {
        value.replace("$ROOT", &self.0)
    }

    fn normalized(&self, value: &str) -> String {
        let pattern = |pattern: &str| Regex::new(pattern).expect("a pattern");
        let value = value.replace(&self.0, "$ROOT");
        let value = pattern(r"\.install-[0-9a-f]+").replace_all(&value, ".install-N");
        let value = pattern(r#"[^ "':]*/attn-plugin-(source|archive)-[0-9a-f]+"#)
            .replace_all(&value, "$$SCRATCH-$1");
        pattern(r#""installed_at": "[^"]+""#)
            .replace_all(&value, r#""installed_at": "TIME""#)
            .into_owned()
    }

    fn normalized_json(&self, value: &impl serde::Serialize) -> Value {
        let encoded = serde_json::to_string(value).expect("JSON");
        serde_json::from_str(&self.normalized(&encoded)).expect("JSON")
    }

    fn refused(&self, err: impl ToString) -> Value {
        json!({ "error": self.normalized(&err.to_string()) })
    }

    fn answer<T: serde::Serialize, E: ToString>(&self, result: Result<T, E>) -> Value {
        match result {
            Ok(value) => json!({ "ok": self.normalized_json(&value) }),
            Err(err) => self.refused(err),
        }
    }
}

fn build(fs: &Fs, root: &Root, node: &Value) {
    let path = root.at(text(&node["path"]));
    if let Some(folder) = path.strip_suffix('/') {
        fs.create_dir_all(folder, 0o755).expect("a folder");
        return;
    }
    fs.create_dir_all(filepath::dir(&path), 0o755)
        .expect("a folder");
    if let Some(target) = node["link"].as_str() {
        fs.symlink(root.filled(target), &path).expect("a link");
        return;
    }
    let content = match node["base64"].as_str() {
        Some(encoded) => STANDARD.decode(encoded).expect("base64"),
        None => {
            let times = node["times"].as_u64().unwrap_or(1) as usize;
            let nest = node["nest"].as_u64().unwrap_or(0) as usize;
            let repeated = root.filled(text(&node["content"])).repeat(times);
            [
                text(&node["head"]),
                &"[".repeat(nest),
                &"]".repeat(nest),
                &repeated,
                text(&node["tail"]),
            ]
            .concat()
            .into_bytes()
        }
    };
    let _ = fs.remove_file(&path);
    let mode = node["mode"].as_u64().unwrap_or(0o644) as u32;
    let mut how = OpenOptions::new();
    how.write(true).create_new(true).mode(mode);
    let mut file = fs.open(&how, &path).expect("a file");
    file.write_all(&content).expect("written");
}

fn listing(fs: &Fs, root: &Root, dir: &str) -> Value {
    let mut found = Vec::new();
    let walked: Result<(), PathError> = filepath::walk_dir(fs, dir, &mut |path, kind| {
        let Ok(kind) = kind else {
            return Ok(Walk::On);
        };
        if path == dir {
            return Ok(Walk::On);
        }
        let rel = root.normalized(&filepath::rel(dir, path).expect("under the folder"));
        found.push(if kind.is_symlink() {
            let target = fs.read_link(path).expect("a link");
            json!({ "path": rel, "link": root.normalized(&target.to_string_lossy()) })
        } else if kind.is_dir() {
            json!({ "path": rel, "dir": true })
        } else {
            let mode = fs
                .symlink_metadata(path)
                .expect("a file")
                .permissions()
                .mode()
                & 0o777;
            let content = fs.read(path).expect("readable");
            let content = root.normalized(&String::from_utf8_lossy(&content));
            json!({ "path": rel, "mode": mode, "content": content })
        });
        Ok(Walk::On)
    });
    walked.expect("walked");
    Value::Array(found)
}

fn on_disk<T: Send + 'static>(
    work: impl FnOnce(&Fs) -> T + Send + 'static,
) -> impl Future<Output = T> {
    files::run(work)
}

fn load(fs: &Fs, root: &Root, step: &Value) -> Value {
    let path = root.at(text(&step["path"]));
    let manifest = match plugins::load_manifest(fs, &path) {
        Ok(manifest) => manifest,
        Err(err) => return root.refused(err),
    };
    match text(&step["op"]) {
        "load" => {
            let commands: Vec<String> = manifest
                .mcp_servers
                .iter()
                .map(|server| manifest.resolved_mcp_command(server))
                .collect();
            let loaded = json!({
                "manifest": manifest, "surfaces": manifest.declared_surfaces(),
                "process": manifest.has_process(), "commands": commands,
            });
            json!({ "ok": root.normalized_json(&loaded) })
        }
        "module" => root.answer(manifest.module_source(fs, text(&step["name"])).map(|module| {
            let files: serde_json::Map<String, Value> = module
                .files
                .iter()
                .map(|(name, content)| (name.clone(), String::from_utf8_lossy(content).into()))
                .collect();
            json!({ "plugin": module.plugin, "files": files, "executables": module.executables })
        })),
        _ => root.answer(manifest.bundled_skills(fs).map(|skills| {
            let skills = skills.iter().map(|skill| {
                json!({ "plugin": skill.plugin, "name": skill.name, "dir": skill.dir })
            });
            skills.collect::<Vec<_>>()
        })),
    }
}

struct Run {
    root: Root,
    options: InstallOptions,
    swap: Option<Arc<SwapHandle>>,
}

impl Run {
    fn swapped(
        &mut self,
        result: Result<(plugins::Manifest, SwapHandle), plugins::Error>,
    ) -> Value {
        match result {
            Ok((manifest, swap)) => {
                let answer = json!({ "manifest": manifest, "replaced": swap.replaced() });
                self.swap = Some(Arc::new(swap));
                json!({ "ok": self.root.normalized_json(&answer) })
            }
            Err(err) => self.root.refused(err),
        }
    }

    async fn step(&mut self, step: &Value) -> Value {
        let root = self.root.clone();
        let installed = root.at("installed");
        let name = text(&step["name"]).to_owned();
        let never = CancelCtx::background();
        let op = text(&step["op"]).to_owned();
        match op.as_str() {
            "load" | "module" | "skills" => {
                let step = step.clone();
                on_disk(move |fs| load(fs, &root, &step)).await
            }
            "discover" => {
                let dir = root.at(text(&step["dir"]));
                on_disk(move |fs| {
                    let (manifests, issues) = plugins::discover(fs, &dir);
                    let issues: Vec<String> = issues.iter().map(ToString::to_string).collect();
                    let found = json!({ "manifests": manifests, "issues": issues });
                    json!({ "ok": root.normalized_json(&found) })
                })
                .await
            }
            "install" => {
                let mut source = root.filled(text(&step["source"]));
                if !plugins::is_git_source(&source) && !source.trim().is_empty() {
                    source = root.at(&source);
                }
                let (ctx, cancel) = never.with_cancel();
                if step["cancelled"].is_string() {
                    ctx.cancel();
                }
                let result =
                    plugins::replace_source(&ctx, &source, &installed, &self.options).await;
                drop(cancel);
                self.swapped(result)
            }
            "link" => {
                let source = root.at(text(&step["source"]));
                let result = plugins::replace_link_path(&source, &installed, &self.options).await;
                self.swapped(result)
            }
            "update" => {
                let result = plugins::update(&never, &name, &installed, &self.options).await;
                self.swapped(result)
            }
            "reload" => {
                let options = ReloadOptions {
                    env: self.options.env.clone(),
                    skip_install: !text(&step["skip"]).is_empty(),
                };
                root.answer(plugins::prepare_reload(&name, &installed, &options).await)
            }
            "remove" => {
                on_disk(move |fs| {
                    root.answer(plugins::remove(fs, &installed, &name).map(|()| Value::Null))
                })
                .await
            }
            "commit" | "discard" | "rollback" => {
                let swap = self.swap.clone().expect("a swap");
                on_disk(move |fs| {
                    let done = match op.as_str() {
                        "commit" => swap.commit(fs),
                        "discard" => swap.discard_previous(fs),
                        _ => swap.rollback(fs),
                    };
                    root.answer(done.map(|()| Value::Null))
                })
                .await
            }
            "pending" => {
                on_disk(move |fs| {
                    let pending = plugins::check_no_pending_swap(fs, &installed, &name);
                    root.answer(pending.map(|()| Value::Null))
                })
                .await
            }
            "recover" => {
                on_disk(move |fs| {
                    let issues = plugins::recover_interrupted_swaps(fs, &installed);
                    let issues: Vec<String> = issues.iter().map(ToString::to_string).collect();
                    json!({ "ok": root.normalized_json(&issues) })
                })
                .await
            }
            "write" => {
                let node = json!({ "path": step["path"], "content": step["content"] });
                on_disk(move |fs| build(fs, &root, &node)).await;
                Value::Null
            }
            "tree" => {
                let dir = root.at(text(&step["dir"]));
                on_disk(move |fs| listing(fs, &root, &dir)).await
            }
            "log" => {
                let log = root.at("log");
                let content = on_disk(move |fs| fs.read(&log).unwrap_or_default()).await;
                root.normalized(&String::from_utf8_lossy(&content)).into()
            }
            other => panic!("no step {other}"),
        }
    }
}

/// Where Rust words a refusal otherwise than Go, because the reader under it does.
const WORDED_OTHERWISE: &[(&str, &str)] = &[
    (
        "provenance 25",
        "decode .attn-source.json: parsing time \"abc\" as \"2006-01-02T15:04:05Z07:00\"",
    ),
    (
        "provenance 26",
        "decode .attn-source.json: parsing time \"\" as \"2006-01-02T15:04:05Z07:00\"",
    ),
    (
        "provenance 27",
        "decode .attn-source.json: parsing time \"2026-13-02T03:04:05Z\" as \"2006-01-02T15:04:05Z07:00\"",
    ),
    (
        "provenance 29",
        "decode .attn-source.json: parsing time \"abc\" as \"2006-01-02T15:04:05Z07:00\"",
    ),
];

fn real_git_cloner() -> CloneGit {
    Arc::new(|ctx, source, target, git_ref, env| {
        let env = env
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| entry.split_once('='))
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect();
        Box::pin(async move {
            match Client
                .clone_depth_one(&ctx, &source, &target, git_ref.as_deref(), env)
                .await
            {
                Ok(output) => (output, Ok(())),
                Err(failed) => (failed.output, Err(failed.error.to_string())),
            }
        })
    })
}

fn default_install_options() -> InstallOptions {
    InstallOptions {
        env: None,
        clone_git: real_git_cloner(),
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
async fn differences(scenario: &Value) -> Vec<String> {
    let temp = tempfile::tempdir().expect("a folder");
    let real = files::here(|fs| fs.canonicalize(temp.path()).expect("the folder"));
    let root = Root(real.to_string_lossy().into_owned());
    let tree = scenario["tree"].clone();
    let built = root.clone();
    on_disk(move |fs| each(&tree).for_each(|node| build(fs, &built, node))).await;
    let env = vec![
        format!("PATH={}/bin:/usr/bin:/bin", root.0),
        format!("ROOT={}", root.0),
    ];
    let mut run = Run {
        root,
        options: InstallOptions {
            env: Some(env),
            clone_git: real_git_cloner(),
        },
        swap: None,
    };
    let name = text(&scenario["name"]);
    let mut differences = Vec::new();
    for (index, (step, gos)) in each(&scenario["steps"])
        .zip(each(&scenario["results"]))
        .enumerate()
    {
        let ours = run.step(step).await;
        let accepted = WORDED_OTHERWISE.iter().any(|(of, words)| {
            *of == name && ours["error"].as_str().is_some_and(|error| error == *words)
        });
        if ours != *gos && !accepted {
            let (ours, gos) = (ours.to_string(), gos.to_string());
            differences.push(format!(
                "{name}, step {index} {step}\n  Rust: {ours:.1500}\n  Go:   {gos:.1500}"
            ));
        }
    }
    differences
}

async fn agrees(scenarios: &Value) {
    let mut all = Vec::new();
    for scenario in each(scenarios) {
        all.extend(differences(scenario).await);
    }
    let count = all.len();
    assert!(all.is_empty(), "{count} differences\n{}", all.join("\n"));
}

#[tokio::test]
async fn manifests_provenance_and_declarations_are_read_as_go_reads_them() {
    agrees(&values("plugins_manifests.json")).await;
}

#[tokio::test]
async fn folders_archives_and_git_sources_are_installed_as_go_installs_them() {
    agrees(&values("plugins_installs.json")["scenarios"]).await;
}

#[test]
fn git_sources_and_install_names_are_told_apart_as_go_tells_them() {
    let gos = values("plugins_installs.json");
    for (source, git) in gos["git"].as_object().expect("sources") {
        assert_eq!(json!(plugins::is_git_source(source)), *git, "{source:?}");
    }
    for (name, valid) in gos["names"].as_object().expect("names") {
        assert_eq!(json!(plugins::valid_install_name(name)), *valid, "{name:?}");
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn manifest_refusal(manifest: String) -> String {
    let temp = tempfile::tempdir().expect("a folder");
    let path = format!("{}/attn-plugin.toml", temp.path().display());
    files::here(|fs| {
        fs.write(&path, manifest, 0o644).expect("written");
        let loaded = plugins::load_manifest(fs, &path);
        loaded.expect_err("a refusal").to_string()
    })
}

#[test]
fn a_manifest_nested_without_end_is_refused() {
    let parts = vec!["a"; 100_000].join(".");
    for nested in [
        format!("{parts} = 1"),
        format!("[{parts}]"),
        format!("a = {}", "[".repeat(100_000)),
        format!("a = {}", "{ a = ".repeat(100_000)),
    ] {
        let refusal = manifest_refusal(nested);
        assert!(refusal.starts_with("toml: line 1"), "{refusal:.200}");
    }
}

#[tokio::test]
async fn an_archive_with_a_sparse_entry_is_refused() {
    let temp = tempfile::tempdir().expect("a folder");
    let root = temp.path().to_string_lossy().into_owned();
    let mut archive = tar::Builder::new(Vec::new());
    archive
        .append_pax_extensions([("GNU.sparse.major", &b"1"[..])])
        .expect("an extension");
    let mut header = tar::Header::new_ustar();
    header.set_size(1);
    header.set_mode(0o644);
    archive
        .append_data(&mut header, "holes", &b"x"[..])
        .expect("an entry");
    let tarred = archive.into_inner().expect("a tar");
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(&tarred).expect("compressed");
    let gzipped = gzip.finish().expect("a gzip stream");
    let source = format!("{root}/a.tgz");
    let written = source.clone();
    on_disk(move |fs| fs.write(written, gzipped, 0o644))
        .await
        .expect("written");

    let installed = format!("{root}/installed");
    let options = default_install_options();
    let never = CancelCtx::background();
    let refusal = plugins::replace_source(&never, &source, &installed, &options)
        .await
        .expect_err("a refusal");

    assert_eq!(
        refusal.to_string(),
        r#"plugin archive entry "holes" has an unsupported type"#
    );
}

fn gzipped(tarred: tar::Builder<Vec<u8>>) -> Vec<u8> {
    let tarred = tarred.into_inner().expect("a tar");
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(&tarred).expect("compressed");
    gzip.finish().expect("a gzip stream")
}

async fn archive_refusal(root: &str, gzipped: Vec<u8>) -> String {
    let source = format!("{root}/a.tgz");
    let written = source.clone();
    on_disk(move |fs| fs.write(written, gzipped, 0o644))
        .await
        .expect("written");
    let installed = format!("{root}/installed");
    let options = default_install_options();
    let never = CancelCtx::background();
    plugins::replace_source(&never, &source, &installed, &options)
        .await
        .expect_err("a refusal")
        .to_string()
}

fn one_entry(name: &[u8]) -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(0);
    header.set_mode(0o644);
    let name = Path::new(OsStr::from_bytes(name));
    archive
        .append_data(&mut header, name, &b""[..])
        .expect("an entry");
    gzipped(archive)
}

#[cfg(target_os = "linux")]
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn an_installed_folder_named_in_other_bytes_than_utf8_is_reported() {
    let temp = tempfile::tempdir().expect("a folder");
    let root = temp.path().to_string_lossy().into_owned();
    let folder = temp.path().join(OsStr::from_bytes(b"a\xffb"));
    let (manifests, issues) = files::here(|fs| {
        fs.create_dir(&folder, 0o755).expect("a folder");
        plugins::discover(fs, &root)
    });

    let issues: Vec<String> = issues.iter().map(ToString::to_string).collect();
    assert!(manifests.is_empty());
    assert_eq!(
        issues,
        [format!("{root}/a\u{fffd}b: the folder's name is not UTF-8")]
    );
}

#[tokio::test]
async fn an_archive_entry_named_in_other_bytes_than_utf8_is_refused() {
    let temp = tempfile::tempdir().expect("a folder");
    let root = temp.path().to_string_lossy().into_owned();

    let refusal = archive_refusal(&root, one_entry(b"a\xffb")).await;

    assert_eq!(
        refusal,
        "plugin archive entry \"a\u{fffd}b\" has a name that is not UTF-8"
    );
}

#[tokio::test]
async fn an_archive_path_of_any_depth_is_refused_as_too_long() {
    for parts in [400, 2_100, 200_000] {
        let temp = tempfile::tempdir().expect("a folder");
        let root = temp.path().to_string_lossy().into_owned();
        let name = format!("{}x", "a/".repeat(parts));

        let refusal = archive_refusal(&root, one_entry(name.as_bytes())).await;

        let expected = match parts {
            400 => "plugin archive holds no attn-plugin.toml",
            _ => "extract a/a/",
        };
        assert!(refusal.starts_with(expected), "{parts}: {refusal:.200}");
    }
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn a_replacement_that_its_caller_left_is_rolled_back() {
    let temp = tempfile::tempdir().expect("a folder");
    let root = temp.path().to_string_lossy().into_owned();
    let manifest = "name = \"kit\"\nversion = \"1\"\nattn_api_version = 7\nskills = [\"s\"]\n";
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .build()
        .expect("a runtime");
    for installed_before in [false, true] {
        let source = format!("{root}/src");
        let installed = format!("{root}/installed-{installed_before}");
        let options = default_install_options();
        let never = CancelCtx::background();
        let written = source.clone();
        runtime.block_on(on_disk(move |fs| {
            fs.create_dir_all(format!("{written}/s/x"), 0o755)
                .expect("folders");
            fs.write(format!("{written}/s/x/SKILL.md"), "one", 0o644)
                .expect("a skill");
            fs.write(format!("{written}/attn-plugin.toml"), manifest, 0o644)
                .expect("a manifest");
        }));
        if installed_before {
            let (_, swap) = runtime
                .block_on(plugins::replace_source(
                    &never, &source, &installed, &options,
                ))
                .expect("installed");
            runtime
                .block_on(on_disk(move |fs| swap.commit(fs)))
                .expect("committed");
            let skill = format!("{source}/s/x/SKILL.md");
            runtime
                .block_on(on_disk(move |fs| fs.write(skill, "two", 0o644)))
                .expect("changed");
        }

        let source_manifest = format!("{source}/attn-plugin.toml");
        let set_aside = format!("{root}/attn-plugin.toml");
        files::here(|fs| fs.rename(&source_manifest, &set_aside)).expect("set aside");
        make_fifo(&source_manifest);

        let (held, holding) = std::sync::mpsc::channel::<()>();
        let (woken, wakes) = std::sync::mpsc::channel::<()>();
        {
            let _inside = runtime.enter();
            drop(files::start(move |_| holding.recv()));
            let waker = Waker::from(Arc::new(Signal(woken)));
            let mut context = Context::from_waker(&waker);
            let mut replacing = pin!(plugins::replace_source(
                &never, &source, &installed, &options
            ));
            assert!(replacing.as_mut().poll(&mut context).is_pending());
            files::here(|fs| {
                let mut copy_reads = fs
                    .open(OpenOptions::new().write(true), &source_manifest)
                    .expect("the copy reads the manifest");
                fs.rename(&set_aside, &source_manifest).expect("put back");
                copy_reads
                    .write_all(manifest.as_bytes())
                    .expect("a manifest");
            });
            wakes.recv().expect("the copy was staged");
            assert!(replacing.as_mut().poll(&mut context).is_pending());
        }
        held.send(()).expect("released");
        runtime.block_on(on_disk(|_| {}));
        runtime.block_on(on_disk(|_| {}));

        let dir = installed.clone();
        let (names, skill) = runtime.block_on(on_disk(move |fs| {
            let names: Vec<_> = fs
                .read_dir(&dir)
                .expect("the plugin folder")
                .iter()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            (
                names,
                fs.read_to_string(format!("{dir}/kit/s/x/SKILL.md")).ok(),
            )
        }));
        let kept: &[&str] = if installed_before { &["kit"] } else { &[] };
        assert_eq!(names, kept, "installed before: {installed_before}");
        assert_eq!(skill.as_deref(), installed_before.then_some("one"));
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn make_fifo(path: &str) {
    let made = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("mkfifo");
    assert!(made.success());
}

struct Signal(std::sync::mpsc::Sender<()>);

impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        let _ = self.0.send(());
    }
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn a_linked_folder_that_never_answers_holds_up_no_stop() {
    let temp = tempfile::tempdir().expect("a folder");
    let root = temp.path().to_string_lossy().into_owned();
    let manifest = format!("{root}/src/attn-plugin.toml");
    files::here(|fs| {
        fs.create_dir_all(format!("{root}/src"), 0o755)
            .expect("a folder");
        fs.create_dir_all(format!("{root}/installed"), 0o755)
            .expect("a folder");
        fs.symlink(format!("{root}/src"), format!("{root}/installed/kit"))
            .expect("a link");
    });
    make_fifo(&manifest);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    let installed = format!("{root}/installed");
    {
        let _inside = runtime.enter();
        let options = ReloadOptions::default();
        let mut reloading = pin!(plugins::prepare_reload("kit", &installed, &options));
        let mut context = Context::from_waker(Waker::noop());
        assert!(reloading.as_mut().poll(&mut context).is_pending());
    }

    let (stopped, stop) = std::sync::mpsc::channel::<()>();
    let answer = manifest.clone();
    let watchdog = std::thread::spawn(move || {
        let held_up = stop.recv_timeout(Duration::from_secs(20)).is_err();
        files::here(|fs| drop(fs.open(OpenOptions::new().write(true), &answer)));
        held_up
    });
    drop(runtime);
    let _ = stopped.send(());

    assert!(!watchdog.join().expect("the watchdog"), "the stop waited");
}
