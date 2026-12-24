use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

use attn_asks::review;
use attn_documents::{fsdoc::Store, notebook};
use attn_git::git::Client;
use attn_protocol::ReviewEditMessage;
use attn_rt::golang::{json, quote, tolerant_text};
use attn_rt::{CancelCtx, files};
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::{Go, read};

type Files = BTreeMap<String, String>;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Scene {
    base: Files,
    steps: Vec<Step>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Step {
    r#do: String,
    document: Option<String>,
    files: Files,
    path: String,
    text: String,
    from: i64,
    to: i64,
    stale: bool,
}

#[test]
fn review() {
    let mut go = Go::read("review");
    go.agrees("review refs", |document| {
        [review::head_ref(document), review::sent_ref(document)].join(" ")
    });
    go.agrees("review texts", |text| {
        let repository = review::repository(text);
        let files: Vec<String> = review::stop_files(text)
            .iter()
            .map(|file| quote(file))
            .collect();
        format!(
            "{} {} {} [{}]",
            review::is_review(text),
            quote(repository.as_deref().unwrap_or_default()),
            repository.is_some(),
            files.join(" ")
        )
    });
    let runtime = tokio::runtime::Runtime::new().unwrap();
    go.agrees("review scenes", |question| {
        runtime.block_on(Stage::new().act(read(question)))
    });
    go.all_asked();
}

struct Stage {
    _dir: tempfile::TempDir,
    outside: String,
    repo: String,
    document: String,
    base: String,
    head: String,
    told: Vec<String>,
}

impl Stage {
    fn new() -> Stage {
        let dir = tempfile::tempdir().unwrap();
        let outside = fs::canonicalize(dir.path()).unwrap();
        let outside = outside.to_str().unwrap().to_string();
        Stage {
            _dir: dir,
            repo: format!("{outside}/repo"),
            document: format!("{outside}/review.md"),
            outside,
            base: String::new(),
            head: String::new(),
            told: Vec::new(),
        }
    }

    fn git(&self, args: &[&str]) -> Option<String> {
        let mut command = Command::new("git");
        command.args(["-C", &self.repo]).args(args);
        for role in ["AUTHOR", "COMMITTER"] {
            command.env(format!("GIT_{role}_NAME"), "t");
            command.env(format!("GIT_{role}_EMAIL"), "t@t");
        }
        command.env("GIT_CONFIG_GLOBAL", "/dev/null");
        command.env("GIT_CONFIG_NOSYSTEM", "1");
        let out = command.output().unwrap();
        let said = String::from_utf8(out.stdout).unwrap();
        out.status.success().then(|| said.trim().to_string())
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]).unwrap();
        self.git(&["commit", "-q", "--allow-empty", "-m", message])
            .unwrap();
    }

    fn names(&self) -> [(&str, &str); 4] {
        [
            ("<repository>", &self.repo),
            ("<base>", &self.base),
            ("<head>", &self.head),
            ("<outside>", &self.outside),
        ]
    }

    fn fill(&self, text: &str) -> String {
        let names = self.names().into_iter();
        names.fold(text.to_string(), |text, (name, value)| {
            text.replace(name, value)
        })
    }

    fn say(&mut self, text: String) {
        let names = self.names().into_iter();
        let names = names.filter(|(_, value)| !value.is_empty());
        let masked = names.fold(text, |text, (name, value)| text.replace(value, name));
        self.told.push(masked);
    }

    fn tell<T: Serialize>(&mut self, answer: Result<T, String>) {
        let text = match answer {
            Err(why) => format!("failed: {why}"),
            Ok(answer) => match json(&answer).unwrap() {
                long if long.len() > 100_000 => format!("{} bytes", long.len()),
                written => written,
            },
        };
        self.say(text);
    }

    async fn act(mut self, scene: Scene) -> String {
        fs::create_dir(&self.repo).unwrap();
        self.git(&["init", "-q", "-b", "main"]).unwrap();
        write_files(&self.repo, &scene.base);
        self.commit("base");
        self.base = self.git(&["rev-parse", "HEAD"]).unwrap();
        for step in &scene.steps {
            self.step(step).await;
        }
        let commit = Regex::new(r"\b[0-9a-f]{40}\b").unwrap();
        let told = self.told.join("\n");
        let told = commit.replace_all(&told, "<commit>");
        let counted = r#""added":\d+(,"binary":false,"path":"f\d+\.go"),"removed":\d+"#;
        let counted = Regex::new(counted).unwrap();
        let counted = counted.replace_all(&told, r#""added":0$1,"removed":0"#);
        counted.into_owned()
    }

    async fn step(&mut self, step: &Step) {
        let (ctx, client) = (CancelCtx::background(), Client);
        let (document, repo) = (self.document.clone(), self.repo.clone());
        let text = match &step.document {
            Some(text) => self.fill(text),
            None => fs::read(&document)
                .map(|text| tolerant_text(&text).into_owned())
                .unwrap_or_default(),
        };
        let path = format!("{repo}/{}", step.path);
        match step.r#do.as_str() {
            "write" => write_files(&repo, &step.files),
            "commit" => self.commit("later"),
            "remove document" => fs::remove_file(&document).unwrap(),
            "start" => {
                if step.document.is_some() {
                    fs::write(&document, bytes(&text)).unwrap();
                    fs::set_permissions(&document, PermissionsExt::from_mode(0o600)).unwrap();
                }
                let named = self.fill(&step.path);
                let at = match named.as_str() {
                    "" => &document,
                    path => path,
                };
                let started = review::start(&ctx, &client, at, &repo, &step.text).await;
                if let Ok(started) = &started {
                    self.head.clone_from(&started.head);
                }
                self.tell(started);
                if let Ok(info) = fs::metadata(&document) {
                    let mode = info.permissions().mode() & 0o777;
                    let stored = quoted(&fs::read(&document).unwrap());
                    self.say(format!("{mode:o} {stored}"));
                }
            }
            "sent" => {
                let sent = review::mark_sent(&ctx, &client, &document, &text).await;
                self.tell(sent);
                let sent = review::sent_ref(&document);
                if let Some(commit) = self.git(&["rev-parse", "--verify", "--quiet", &sent]) {
                    self.say(commit);
                }
            }
            "resolve" => {
                let bundle = review::resolve(&ctx, &client, &document, &text).await;
                self.tell(Ok(bundle));
            }
            "file" => {
                let shown = review::file(&ctx, &client, &text, &step.path).await;
                self.tell(shown);
            }
            "outside" => {
                let shown = review::outside_file(&path).await;
                self.tell(shown);
            }
            "search" => {
                let found = review::search(&ctx, &client, &text, &step.text).await;
                self.tell(found);
            }
            "edit" => {
                let current = fs::read(&path).ok().filter(|_| !step.stale);
                let edit = ReviewEditMessage {
                    path: step.path.clone(),
                    text: step.text.clone(),
                    from: step.from,
                    to: step.to,
                    base_hash: current.map_or("stale".into(), |now| notebook::hash(&now)),
                    ..ReviewEditMessage::default()
                };
                self.tell(files::here(|fs| review::edit(fs, &text, &edit, Store::new)));
                if let Ok(content) = fs::read(&path)
                    && content.len() < 100
                    && !step.path.contains(".git/")
                {
                    self.say(quoted(&content));
                }
            }
            other => panic!("no step {other}"),
        }
    }
}

/// Go's %q of bytes: one that is not UTF-8 is spelled by its number.
fn quoted(content: &[u8]) -> String {
    let parts = content.utf8_chunks().map(|part| {
        let text = quote(part.valid());
        let odd = part.invalid().iter().map(|byte| format!("\\x{byte:02x}"));
        text[1..text.len() - 1].to_string() + &odd.collect::<String>()
    });
    format!("\"{}\"", parts.collect::<String>())
}

fn bytes(content: &str) -> Vec<u8> {
    match content.strip_prefix("latin:") {
        Some(latin) => latin.chars().map(|c| u8::try_from(c).unwrap()).collect(),
        None => content.into(),
    }
}

/// A file is its content, or `gone:`, `latin:` text in Latin-1, a `link:`, an `exe:`, a folder of that many empty
/// `files:`, or that many bytes of `lines:`.
fn write_files(root: &str, files: &Files) {
    let is_gone = |content: &&String| *content == "gone:";
    for (name, _) in files.iter().filter(|(_, content)| is_gone(content)) {
        let path = format!("{root}/{name}");
        let _ = fs::remove_file(&path).or_else(|_| fs::remove_dir_all(&path));
    }
    for (name, content) in files.iter().filter(|(_, content)| !is_gone(content)) {
        let path = format!("{root}/{name}");
        let folder = Path::new(&path).parent().unwrap();
        if fs::symlink_metadata(folder).is_ok_and(|there| !there.is_dir()) {
            fs::remove_file(folder).unwrap();
        }
        fs::create_dir_all(folder).unwrap();
        match content.split_once(':') {
            Some(("link", target)) => {
                let _ = fs::remove_file(&path);
                symlink(target, &path).unwrap();
            }
            Some(("exe", content)) => {
                fs::write(&path, content).unwrap();
                fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
            }
            Some(("files", count)) => {
                fs::create_dir_all(&path).unwrap();
                for at in 0..count.parse::<usize>().unwrap() {
                    fs::write(format!("{path}/{at}"), "").unwrap();
                }
            }
            Some(("lines", count)) => {
                let lines = count.parse::<usize>().unwrap() / 100;
                fs::write(&path, ("x".repeat(99) + "\n").repeat(lines)).unwrap();
            }
            _ => fs::write(&path, bytes(content)).unwrap(),
        }
    }
}
