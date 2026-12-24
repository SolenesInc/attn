#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_documents::bot::{self, Bot, Maker};
use attn_documents::document::{self, Block, EarlierQuestion, QuestionRules, Refusal, Syntax};
use attn_documents::files::{self, File};
use attn_documents::fsdoc::{self, Written};
use attn_documents::notebook::{self, Document};
use attn_protocol::{AskNumberSpec, AskQuestion};
use attn_rt::CancelCtx;
use attn_rt::files::{Fs, here};
use attn_rt::golang::{self, quote};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::{StreamExt, stream};
use http_body_util::BodyExt;
use hyper::header::HeaderValue;
use serde::{Deserialize, Serialize};

type Answers = BTreeMap<String, String>;

struct Go {
    values: BTreeMap<String, Answers>,
}

impl Go {
    fn read(package: &str) -> Go {
        let values = include_str!("../testdata/values.json");
        let mut values: BTreeMap<String, Answers> = serde_json::from_str(values).unwrap();
        values.retain(|name, _| name.starts_with(package));
        Go { values }
    }

    fn agrees(&mut self, name: &str, answer: impl Fn(&str) -> String) {
        let questions = self
            .values
            .remove(name)
            .unwrap_or_else(|| panic!("Go prints no {name}"));
        let asked = questions.len();
        let wrong = questions.into_iter().filter_map(|(question, want)| {
            let got = answer(&question);
            (got != want).then(|| format!("{question}\n  here: {got}\n  Go:   {want}"))
        });
        let wrong: Vec<String> = wrong.collect();
        assert!(
            wrong.is_empty(),
            "{name}: {} of {asked} differ:\n{}",
            wrong.len(),
            wrong[..wrong.len().min(12)].join("\n")
        );
    }

    fn all_asked(self) {
        let left: Vec<_> = self.values.keys().collect();
        assert!(left.is_empty(), "nothing here answers {left:?}");
    }
}

fn told<T: std::fmt::Display>(answer: Result<T, impl std::fmt::Display>) -> String {
    match answer {
        Ok(answer) => answer.to_string(),
        Err(err) => format!("error: {err}"),
    }
}

fn two(question: &str) -> (&str, &str) {
    question.split_once('|').unwrap()
}

fn blocks_json(blocks: &[Block]) -> String {
    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Printed<'a> {
        line: usize,
        opener: &'a str,
        lines: Option<&'a Vec<String>>,
    }
    if blocks.is_empty() {
        return "null".to_owned();
    }
    let printed: Vec<Printed> = blocks
        .iter()
        .map(|block| Printed {
            line: block.line,
            opener: &block.opener,
            lines: Some(&block.lines),
        })
        .collect();
    golang::json(&printed).unwrap()
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Asked {
    opener: String,
    lines: Option<Vec<String>>,
    strict: bool,
    default_line: usize,
    validate: bool,
    self_key: String,
    earlier: Option<Vec<Earlier>>,
    later: HashMap<String, usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Earlier {
    line: usize,
    question: AskQuestion,
}

fn ask_question(question: &str) -> String {
    let asked: Asked = serde_json::from_str(question).unwrap();
    let block = Block {
        line: 3,
        opener: asked.opener,
        lines: asked.lines.unwrap_or_default(),
    };
    let earlier = asked.earlier.unwrap_or_default().into_iter();
    let rules = QuestionRules {
        strict: asked.strict,
        earlier_default_line: (asked.default_line > 0).then_some(asked.default_line),
        validate_when: asked.validate,
        self_key: asked.self_key,
        earlier: earlier
            .map(|Earlier { line, question }| EarlierQuestion { line, question })
            .collect(),
        later_keys: asked.later,
    };
    told(document::question(&block, &rules).map(|(question, after)| {
        let after = after.unwrap_or_default().as_nanos();
        format!("{} {after}", golang::json(&question).unwrap())
    }))
}

#[test]
fn documents_are_read_as_go_reads_them() {
    let mut go = Go::read("document.");
    go.agrees("document.question_blocks", |markdown| {
        let (blocks, refused) = document::question_blocks(markdown);
        let texts = blocks.iter().map(|block| quote(&block.text()));
        let texts: Vec<String> = std::iter::once(blocks_json(&blocks)).chain(texts).collect();
        texts.join(" ") + &refused.map_or(String::new(), |refused| format!("error: {refused}"))
    });
    for (name, containers) in [
        ("document.syntax", false),
        ("document.syntax_containers", true),
    ] {
        let syntax = Syntax {
            opens: |line: &str| line.starts_with(":::part") || line.starts_with("::::box"),
            containers,
        };
        go.agrees(name, |markdown| {
            let (blocks, refused) = syntax.blocks(markdown);
            let refused = refused.map(|refused| {
                let number = match refused.refusal {
                    Refusal::Unclosed => 1,
                    Refusal::StrayCloser => 2,
                    Refusal::StrayDirective => 3,
                };
                format!("{} {number} {}", refused.line, refused.directive)
            });
            blocks_json(&blocks) + &refused.unwrap_or_default()
        });
    }
    for want in go.values.get_mut("document.question").unwrap().values_mut() {
        if let Some((question, after)) = want.rsplit_once(' ')
            && let Ok(question) = serde_json::from_str::<AskQuestion>(question)
        {
            *want = format!("{} {after}", golang::json(&question).unwrap());
        }
    }
    go.agrees("document.question", ask_question);
    go.agrees("document.number", |raw| {
        let value = document::parse_number(raw);
        let number = value.unwrap_or_default();
        format!(
            "{} {} {}",
            document::format_number(number),
            value.is_some(),
            document::is_whole(number)
        )
    });
    let spec = |integer, min, max| Some(AskNumberSpec { integer, max, min });
    for (name, spec) in [
        ("none", None),
        ("whole", spec(Some(true), None, None)),
        ("min", spec(None, Some(1.5), None)),
        ("max", spec(None, None, Some(1000.0))),
        ("both", spec(Some(true), Some(1.5), Some(1000.0))),
    ] {
        go.agrees(&format!("document.answer_{name}"), |raw| {
            let answer = document::validate_number_answer(spec.as_ref(), raw);
            told(answer.map(document::format_number))
        });
    }
    go.agrees("document.key", |key| {
        document::valid_question_key(key).to_string()
    });
    go.all_asked();
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct UnreadAsked {
    had: i64,
    kept: Option<Vec<Version>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Version {
    version: i64,
    text: String,
    restored_from: Option<i64>,
    made_by: String,
}

fn ask_unread(question: &str) -> String {
    let asked: UnreadAsked = serde_json::from_str(question).unwrap();
    let kept = asked.kept.unwrap_or_default().into_iter();
    let kept: Vec<bot::Version> = kept
        .map(|version| bot::Version {
            version: version.version,
            text: version.text,
            restored_from: version.restored_from,
            made_by: Maker::read(&version.made_by),
            ..bot::Version::default()
        })
        .collect();
    let Some(unread) = bot::unread_change(&kept, asked.had) else {
        return "nothing".to_owned();
    };
    let lines = |lines: &[String]| match lines {
        [] => "null".to_owned(),
        lines => golang::json(&lines).unwrap(),
    };
    format!(
        r#"{{"Reverted":{},"Unlisted":{},"Removed":{},"Added":{},"Newest":{}}}"#,
        unread.reverted,
        unread.unlisted,
        lines(&unread.removed),
        lines(&unread.added),
        unread.newest
    )
}

#[test]
fn bots_are_named_and_told_as_in_go() {
    let mut go = Go::read("bot.");
    go.agrees("bot.parse_name", |raw| told(bot::parse_name(raw)));
    go.agrees("bot.folder_name", bot::folder_name);
    let named = |id: &str, name: &str| Bot {
        id: id.to_owned(),
        name: name.to_owned(),
        ..Bot::default()
    };
    let bots = [named("b-abc123", "Straße"), named("b-xyz789", "OTTER")];
    go.agrees("bot.resolve", |reference| {
        let found = bot::resolve(reference, &bots);
        let id = found.map_or("", |bot| &bot.id);
        format!("{id} {}", found.is_some())
    });
    go.agrees("bot.first_line", bot::first_line);
    go.agrees("bot.change_title", |question| {
        let (before, after) = two(question);
        let description = bot::change_title(bot::DESCRIPTION, before, after);
        let instructions = bot::change_title(bot::INSTRUCTIONS, before, after);
        let reverted = bot::revert_title(bot::DESCRIPTION);
        format!("{description}, {instructions}, {reverted}")
    });
    go.agrees("bot.unread_change", ask_unread);
    let kept = tempfile::tempdir().unwrap();
    let folder = kept.path().canonicalize().unwrap();
    let folder = folder.to_str().unwrap();
    let reserve = |parent: &str, name: &str| {
        here(|fs| bot::reserve_folder(fs, &format!("{folder}/{parent}"), name))
    };
    go.agrees("bot.reserve_folder", |name| {
        let made = [(); 2].map(|()| reserve("bots", name).unwrap());
        made.map(|path| golang::filepath::base(&path).to_owned())
            .join(" ")
    });
    std::fs::write(format!("{folder}/file"), "").unwrap();
    go.agrees("bot.reserve_folder_refused", |name| {
        told(reserve("file", name)).replace(folder, "$FOLDER")
    });
    go.all_asked();
}

#[test]
fn a_new_bots_id_looks_like_an_id() {
    let id = bot::new_id();
    assert!(bot::parse_name(&id).is_err(), "{id}");
    assert_ne!(id, bot::new_id());
}

fn quote_bytes(bytes: &[u8]) -> String {
    let mut quoted = String::from('"');
    for chunk in bytes.utf8_chunks() {
        let valid = quote(chunk.valid());
        quoted += &valid[1..valid.len() - 1];
        for byte in chunk.invalid() {
            quoted += &format!("\\x{byte:02x}");
        }
    }
    quoted + "\""
}

fn unquoted(question: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut rest = question.trim_matches('"').chars();
    if question.ends_with("\\\"\"") {
        rest = question[1..question.len() - 1].chars();
    }
    while let Some(c) = rest.next() {
        let mut put = |c: char| bytes.extend(c.to_string().bytes());
        if c != '\\' {
            put(c);
            continue;
        }
        let escape = rest.next().unwrap();
        let digits = match escape {
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => {
                let at = "abfnrtv\\\"".find(escape).unwrap();
                bytes.push(b"\x07\x08\x0c\n\r\t\x0b\\\""[at]);
                continue;
            }
        };
        let code: String = rest.by_ref().take(digits).collect();
        let code = u32::from_str_radix(&code, 16).unwrap();
        if digits == 2 {
            bytes.push(u8::try_from(code).unwrap());
        } else {
            put(char::from_u32(code).unwrap());
        }
    }
    bytes
}

fn read_note(question: &str) -> String {
    let raw = unquoted(question);
    let read = Document::parse(&raw);
    let is_ok = read.is_ok();
    let doc = Document::parse_permissive(&raw);
    let fields = doc.frontmatter.iter().flatten().map(|(key, text)| {
        let text = text.as_ref().map(|text| quote(text));
        (key.clone(), text.unwrap_or("(not text)".to_owned()))
    });
    let fields: BTreeMap<String, String> = fields.collect();
    golang::json(&serde_json::json!({
        "ok": is_ok,
        "body": quote_bytes(&doc.body),
        "bytes": quote_bytes(&doc.bytes()),
        "type": doc.kind(),
        "title": doc.title(),
        "links": notebook::links(&String::from_utf8_lossy(&doc.body)),
        "fields": fields,
    }))
    .unwrap()
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Step {
    r#do: String,
    path: String,
    content: String,
    base: String,
    dot_too: bool,
}

struct Shut(Vec<String>);

impl Drop for Shut {
    fn drop(&mut self) {
        for folder in self.0.iter().rev() {
            set_mode(folder, 0o755);
        }
    }
}

fn set_mode(path: &str, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, PermissionsExt::from_mode(mode));
}

fn take_steps(fs: &Fs, question: &str) -> String {
    let kept = tempfile::tempdir().unwrap();
    let folder = kept.path().canonicalize().unwrap();
    let folder = folder.to_str().unwrap();
    let mut shut = Shut(Vec::new());
    let root = format!("{folder}/root");
    let store = fsdoc::Store::new(&format!("{root}/"));
    let notes = notebook::Store::new(&root);
    let refusing = store.with_dot_paths().refusing(|_, abs| {
        if abs.contains("deep") {
            return Err(format!("refused {abs}"));
        }
        Ok(())
    });
    std::fs::create_dir(format!("{folder}/outside")).unwrap();
    let steps: Vec<Step> = serde_json::from_str(question).unwrap();
    let answers = steps.into_iter().map(|step| {
        let below = golang::filepath::clean(&format!("/{}", step.path.trim()));
        let at = golang::filepath::join(&[&root, &below]);
        let content = unquoted(&step.content);
        let files = if step.dot_too { &refusing } else { &store };
        let link = |to: &str, name: &str| {
            let _ = std::os::unix::fs::symlink(to, format!("{root}/{name}"));
        };
        let shown_time = |path: &str, time: &str| {
            let info = std::fs::symlink_metadata(format!("{root}/{path}"));
            let modified = info.map(|info| golang::rfc3339(info.modified().unwrap()));
            let is_right = modified.is_ok_and(|modified| modified == time);
            (if is_right { "right" } else { time }).to_owned()
        };
        let mut said = "done".to_owned();
        match step.r#do.as_str() {
            "put" => {
                let _ = std::fs::create_dir_all(golang::filepath::dir(&at));
                let _ = fs.write(&at, content, 0o600);
            }
            "mkdir" => {
                let _ = std::fs::create_dir_all(&at);
            }
            "link in" => link("sub", "in"),
            "link out" => link("../outside", "out"),
            "loop" => link("loop", "loop"),
            "shut" => {
                if at != root && std::fs::symlink_metadata(&at).is_ok_and(|info| info.is_dir()) {
                    set_mode(&at, 0);
                    shut.0.push(at);
                }
            }
            "list" => {
                let listed = files.list(fs, &step.path).map(|entries| {
                    let shown = entries.iter().map(|entry| {
                        format!(
                            "{{Path:{} Name:{} IsDir:{} Size:{} Modified:{}}}",
                            entry.path,
                            entry.name,
                            entry.is_dir,
                            entry.size,
                            shown_time(&entry.path, &entry.modified)
                        )
                    });
                    format!("[{}]", shown.collect::<Vec<_>>().join(" "))
                });
                said = told(listed);
            }
            "read" => {
                let read = files.read(fs, &step.path);
                said =
                    told(read.map(|(content, hash)| format!("{} {hash}", quote_bytes(&content))));
            }
            "write" => {
                let base = match step.base.as_str() {
                    "current" => files
                        .read(fs, &step.path)
                        .map_or(String::new(), |read| read.1),
                    base => base.to_owned(),
                };
                let written = files.write(fs, &step.path, &content, &base);
                said = told(written.map(|written| match written {
                    Written::Hash(hash) => hash,
                    Written::Conflict { current_hash } => format!("conflict {current_hash}"),
                }));
                if let Ok(info) = std::fs::metadata(&at) {
                    use std::os::unix::fs::PermissionsExt;
                    said += &format!(" {:o}", info.permissions().mode() & 0o777);
                }
            }
            "exists" => said = told(files.exists(fs, &step.path)),
            "scaffold" => {
                let (created, done) = notes.ensure_scaffold(fs);
                let shown = created
                    .iter()
                    .map(|made| format!("{{{} {}}}", made.rel, made.hash));
                let done = told(done.map(|()| String::new()));
                said = format!("[{}] {done}", shown.collect::<Vec<_>>().join(" "));
            }
            "journal" => {
                let entry = golang::tolerant_text(&content);
                let written = notes.append_journal(fs, &step.path, &entry);
                said = told(written.map(|written| format!("{} {}", written.rel, written.hash)));
            }
            "backlinks" => {
                let linking = notes.backlinks(fs, &step.path).map(|entries| {
                    let shown = entries.iter().map(|entry| {
                        format!(
                            "{{Path:{} Type:{} Title:{} Summary:{} Updated:{} Size:{}}}",
                            entry.path,
                            entry.kind,
                            entry.title,
                            entry.summary,
                            shown_time(&entry.path, &entry.updated),
                            entry.size
                        )
                    });
                    format!("[{}]", shown.collect::<Vec<_>>().join(" "))
                });
                said = told(linking);
            }
            step => panic!("no step {step}"),
        }
        format!("{}: {}", step.r#do, quote(&said).replace(folder, "$FOLDER"))
    });
    answers.collect::<Vec<_>>().join("\n")
}

#[test]
fn notes_and_files_are_kept_as_go_keeps_them() {
    let mut go = Go::read("notebook.");
    go.agrees("notebook.appended_journal", |question| {
        let (existing, entry) = two(question);
        let existing = Some(existing.as_bytes()).filter(|existing| !existing.is_empty());
        let written = notebook::appended_journal(existing, "2026-12-24", entry);
        told(written.map(|written| quote_bytes(&written)))
    });
    go.agrees("notebook.clean_path", |path| {
        told(notebook::clean_path(path))
    });
    go.agrees("notebook.fsdoc_clean_path", |path| {
        told(fsdoc::clean_path(path))
    });
    go.agrees("notebook.layout", |name| {
        [
            notebook::default_root("/home/u/", name),
            notebook::folder_key(name),
            notebook::copy_name(name),
            notebook::outpost_copy_root("/b", name, "k"),
            notebook::seed_files_dir("/r", name),
            notebook::seed_file_transfers_dir(name),
        ]
        .join(" ")
    });
    go.agrees("notebook.steps", |question| {
        here(|fs| take_steps(fs, question))
    });
    go.agrees("notebook.document", read_note);
    go.all_asked();
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Opening {
    how: String,
    folder: String,
    path: String,
}

fn tree_of_files(folder: &str) {
    let root = format!("{folder}/root");
    let modified = std::time::UNIX_EPOCH + std::time::Duration::new(1_766_000_000, 123_456_789);
    let cut = |count: usize, end: &[u8]| [&vec![b'a'; count], end].concat();
    for (name, content) in [
        ("a.txt", b"hello".to_vec()),
        ("empty", Vec::new()),
        ("bin", b"a\0b".to_vec()),
        ("cut.txt", cut(8191, "é".as_bytes())),
        ("cut early.txt", cut(8190, b"\xe2\x82")),
        ("broken.txt", b"\xffa".to_vec()),
        ("sub/b.md", b"# B".to_vec()),
        ("shut.png", b"x".to_vec()),
        ("data/x", b"x".to_vec()),
        ("b.JPG", b"x".to_vec()),
        ("../outside", b"x".to_vec()),
    ] {
        let path = format!("{root}/{name}");
        std::fs::create_dir_all(golang::filepath::dir(&path)).unwrap();
        std::fs::write(&path, content).unwrap();
        let opened = std::fs::File::open(&path).unwrap();
        opened.set_modified(modified).unwrap();
    }
    for (name, to) in [
        ("link", "a.txt"),
        ("chain", "link"),
        ("folder link", "sub"),
        ("out", "../outside"),
        ("loop", "loop"),
        ("to data", "data/x"),
    ] {
        std::os::unix::fs::symlink(to, format!("{root}/{name}")).unwrap();
    }
    set_mode(&format!("{root}/shut.png"), 0);
    let made = std::process::Command::new("mkfifo")
        .arg(format!("{root}/pipe"))
        .status();
    assert!(made.unwrap().success());
}

fn open_asked(fs: &Fs, folder: &str, question: &str) -> String {
    let asked: Opening = serde_json::from_str(&question.replace("$FOLDER", folder)).unwrap();
    let opened = match asked.how.as_str() {
        "path" => files::open_path(fs, &asked.path, &format!("{folder}/root/data")),
        "inside" => files::open_inside(fs, &asked.folder, &asked.path),
        "held" => files::open_held(fs, &asked.path, "given.name", "image/png"),
        how => panic!("no way {how}"),
    };
    let said = match opened {
        Ok(opened) => golang::json(opened.info()).unwrap(),
        Err(files::Error::NoFile(mut none)) => {
            none.machine = "m".to_owned();
            format!("none: {} {none}", golang::json(&none).unwrap())
        }
        Err(err) => format!("error: {err}"),
    };
    said.replace(folder, "$FOLDER")
}

struct InMemory {
    info: files::Info,
    content: &'static [u8],
    refused: Option<files::Error>,
}

impl files::File for InMemory {
    fn info(&self) -> &files::Info {
        &self.info
    }

    fn read<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        from: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<files::Content, files::Error>> {
        let read = match &self.refused {
            Some(refused) => Err(refused.clone()),
            None => {
                let asked = usize::try_from(from).unwrap()..usize::try_from(from + length).unwrap();
                let part = Bytes::from_static(&self.content[asked]);
                Ok(stream::iter([Ok(part)]).boxed())
            }
        };
        Box::pin(async { read })
    }
}

async fn serve(question: &str) -> String {
    let (media_type, asked) = two(question);
    let file = InMemory {
        info: files::Info {
            media_type: media_type.to_owned(),
            bytes: 10,
            ..files::Info::default()
        },
        content: b"0123456789",
        refused: match asked {
            "changed" => Some(files::Error::Changed),
            "lost" => Some(files::Error::Other("the machine left".to_owned())),
            _ => None,
        },
    };
    let range = HeaderValue::from_str(asked).unwrap();
    let served = files::serve(&CancelCtx::background(), Some(&range), &file).await;
    let headers = served.headers().iter();
    let headers: BTreeMap<_, _> = headers
        .map(|(name, value)| (name.as_str().to_owned(), value.to_str().unwrap().to_owned()))
        .collect();
    let (status, headers) = (served.status().as_u16(), golang::json(&headers).unwrap());
    let body = served.into_body().collect().await.unwrap().to_bytes();
    format!("{status} {headers} {}", quote_bytes(&body))
}

struct AllLast;

impl files::Lasts for AllLast {
    fn lasts<'a>(&'a self, _owner: &'a str) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async { Ok(true) })
    }
}

fn files_below(folder: &str, found: &mut Vec<String>) {
    use std::os::unix::fs::PermissionsExt;
    let mut entries: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(Result::unwrap)
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path().to_str().unwrap().to_owned();
        let info = entry.metadata().unwrap();
        if info.is_dir() {
            files_below(&path, found);
            continue;
        }
        let content = std::fs::read_to_string(&path).unwrap();
        let mode = info.permissions().mode() & 0o777;
        found.push(format!("{path} {mode:o} {content}"));
    }
}

async fn keep(question: &str) -> String {
    let kept = tempfile::tempdir().unwrap();
    let folder = kept.path().canonicalize().unwrap();
    let folder = folder.to_str().unwrap();
    let now = || std::time::UNIX_EPOCH + std::time::Duration::new(1_766_000_000, 120_000_000);
    let cache = files::Cache::new(
        folder.to_owned(),
        files::CACHE_LIMIT,
        now,
        Arc::new(AllLast),
    );
    let file = InMemory {
        info: files::Info {
            name: "a & b.txt".to_owned(),
            bytes: 3,
            ..files::Info::default()
        },
        content: b"abc",
        refused: None,
    };
    let key = serde_json::from_str(question).unwrap();
    let done = cache.keep(&CancelCtx::background(), &key, &file).await;
    let mut found = Vec::new();
    files_below(folder, &mut found);
    told(done.map(|()| found.join("\n").replace(folder, "$FOLDER")))
}

#[test]
fn files_are_opened_and_handed_out_as_go_does() {
    let mut go = Go::read("files.");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    go.agrees("files.without_line", |path| {
        files::without_line(path).to_owned()
    });
    go.agrees("files.address", |wire| {
        use files::Address::{
            AskPicture, Attachment, Brought, ModuleFile, ModuleSource, NotebookFile, Path, SeedFile,
        };
        let address = files::parse_address(serde_json::from_str(wire).unwrap());
        told(address.map(|address| match address {
            Path { host, path } => format!("files.Path{{Host:{host} Path:{path}}}"),
            AskPicture { ask_id, path } => {
                format!("files.AskPicture{{AskID:{ask_id} Path:{path}}}")
            }
            Attachment { id } => format!("files.Attachment{{ID:{id}}}"),
            NotebookFile { root, path } => {
                format!("files.NotebookFile{{Root:{root} Path:{path}}}")
            }
            SeedFile { seed_id, filename } => {
                format!("files.SeedFile{{SeedID:{seed_id} Filename:{filename}}}")
            }
            ModuleFile { module, path } => {
                format!("files.ModuleFile{{Module:{module} Path:{path}}}")
            }
            Brought { .. } | ModuleSource { .. } => panic!("no client names one"),
        }))
    });
    let kept = tempfile::tempdir().unwrap();
    let folder = kept.path().canonicalize().unwrap();
    let folder = folder.to_str().unwrap();
    tree_of_files(folder);
    go.agrees("files.open", |question| {
        here(|fs| open_asked(fs, folder, question))
    });
    go.agrees("files.serve", |question| runtime.block_on(serve(question)));
    go.agrees("files.keep", |question| runtime.block_on(keep(question)));
    go.agrees("files.bundled", |name| {
        let opened = files::open_bundled(name, || Ok(b"<svg/>".to_vec())).unwrap();
        golang::json(opened.info()).unwrap()
    });
    go.all_asked();
}
