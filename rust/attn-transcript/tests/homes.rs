#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use attn_rt::files::{Fs, here};
use attn_rt::golang::quote;
use attn_transcript::attnskill::{self, PluginSkill, SkillsDirs, Sync};
use attn_transcript::prompts;
use attn_transcript::transcript::{
    self, ClaudeUsageSourceResolver, CodexUsageSourceResolver, UsageSourceResolver,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const HOME_WORD: &str = "$HOME";
const TOLD_FILES: usize = 12;
/// Names the file that this binary, run again with the environment of one scenario, writes its answer to.
const ANSWER: &str = "HOMES_ANSWER";
const QUESTION: &str = "HOMES_QUESTION";
const HOME: &str = "ATTN_TOOL_HOME";

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Scenario {
    env: Option<BTreeMap<String, String>>,
    steps: Vec<Vec<String>>,
}

#[test]
fn a_home_is_left_as_go_leaves_it() {
    if let Ok(answer) = std::env::var(ANSWER) {
        let question = std::env::var(QUESTION).unwrap();
        fs::write(answer, act_out(&serde_json::from_str(&question).unwrap())).unwrap();
        return;
    }
    let values = include_str!("../testdata/values.json");
    let mut values: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(values).unwrap();
    let mut wrong = Vec::new();
    for (question, want) in values.remove("homes").unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let (home, answer) = (root.join("home"), root.join("answer"));
        fs::create_dir(&home).unwrap();
        let scenario: Scenario = serde_json::from_str(&question).unwrap();
        let actor = Command::new("sh")
            .args(["-c", r#"umask 022; exec "$0" "$@""#])
            .arg(std::env::current_exe().unwrap())
            .args(["a_home_is_left_as_go_leaves_it", "--exact", "--nocapture"])
            .env("ATTN_INSTANCE", "dev")
            .env("ATTN_AUTOMATION", "")
            .env("ATTN_HARNESS_SKILL_SYNC", "")
            .env(HOME, &home)
            .envs(scenario.env.unwrap_or_default())
            .env(ANSWER, &answer)
            .env(QUESTION, &question)
            .output()
            .unwrap();
        assert!(actor.status.success(), "{question}: {actor:?}");
        let got = fs::read_to_string(answer).unwrap();
        if got != want {
            wrong.push(format!("{question}\nRust: {got}\nGo:   {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

fn hash(content: impl AsRef<[u8]>) -> String {
    let sum = Sha256::digest(content);
    sum.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The files of a bundled skill, by their paths below its folder.
fn bundled(name: &str) -> Option<BTreeMap<String, String>> {
    let skills = prompts::workflow_skills().into_iter();
    let mut skills = skills.map(|skill| (skill.name, skill.files));
    let files = match name {
        "attn" => prompts::attn_skill_files(),
        name => skills.find(|(known, _)| *known == name)?.1,
    };
    let text = |text: &[u8]| String::from_utf8(text.to_vec()).unwrap();
    Some(
        files
            .iter()
            .map(|(path, content)| (path.into(), text(content)))
            .collect(),
    )
}

/// False when one of them is not a plain file as attn writes it.
fn files_below(folder: &Path, prefix: &str, files: &mut BTreeMap<String, String>) -> bool {
    let entries: Vec<_> = fs::read_dir(folder).unwrap().map(Result::unwrap).collect();
    let mut as_written = !entries.is_empty();
    for entry in entries {
        let name = format!("{prefix}{}", entry.file_name().to_str().unwrap());
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            as_written &= files_below(&entry.path(), &format!("{name}/"), files);
            continue;
        }
        let mode = entry.metadata().unwrap().permissions().mode() & 0o777;
        as_written &= kind.is_file() && mode == 0o644;
        files.insert(name, fs::read_to_string(entry.path()).unwrap_or_default());
    }
    as_written
}

fn as_bundled(folder: &Path, skill: &BTreeMap<String, String>) -> bool {
    let mut files = BTreeMap::new();
    files_below(folder, "", &mut files) && files == *skill
}

/// Bundled skills are told by name, so that a new wording in one changes no recorded value.
fn list(folder: &Path, home: &str, files: &mut Vec<String>) {
    let mut entries: Vec<_> = fs::read_dir(folder).unwrap().map(Result::unwrap).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type().unwrap();
        let name = path.to_str().unwrap().strip_prefix(home).unwrap();
        let (skill, file) = name.split_once("/skills/").map_or(("", ""), |(_, below)| {
            below.split_once('/').unwrap_or((below, ""))
        });
        let skill = bundled(skill);
        if kind.is_symlink() {
            let to = fs::read_link(&path).unwrap();
            files.push(format!("{name} -> {}", to.display()));
        } else if kind.is_dir() {
            if file.is_empty() && skill.is_some_and(|skill| as_bundled(&path, &skill)) {
                files.push(format!("{name} as bundled"));
                continue;
            }
            files.push(format!("{name} folder"));
            list(&path, home, files);
        } else {
            let content = fs::read_to_string(&path).unwrap();
            let mode = entry.metadata().unwrap().permissions().mode() & 0o777;
            let told = match skill.is_some_and(|skill| skill.get(file) == Some(&content)) {
                true => format!("{mode:o} bundled"),
                false => {
                    let hash = hash(content.replace(home, HOME_WORD));
                    format!("{mode:o} {hash}")[..16].into()
                }
            };
            files.push(format!("{name} {told}"));
        }
    }
}

fn tree(home: &str) -> String {
    let mut files = Vec::new();
    list(Path::new(home), home, &mut files);
    let tree = files.join("\n").replace(home, HOME_WORD);
    if files.len() > TOLD_FILES {
        return format!("{} {}", files.len(), hash(tree));
    }
    tree
}

fn quoted(texts: &[String]) -> String {
    let texts: Vec<_> = texts.iter().map(|text| quote(text)).collect();
    format!("[{}]", texts.join(" "))
}

fn synced((sync, done): (Sync, Result<(), String>)) -> String {
    let left = sync.uncleaned.iter();
    let left: Vec<_> = left
        .map(|left| format!("{}: {}", left.dir, left.err))
        .collect();
    format!(
        "{} {} {}\n{}\n{}",
        sync.attempted,
        sync.installed.len(),
        sync.installed.join(" "),
        quoted(&left),
        done.err().unwrap_or_default()
    )
}

fn folders(word: &str) -> impl FnOnce(&str) -> SkillsDirs {
    let resolved = word != "unresolved";
    move |home| {
        let mut dirs = vec![
            format!("{home}/.claude/skills"),
            format!("{home}/.agents/skills/"),
            format!("{home}/.claude/skills"),
        ];
        if resolved {
            return (dirs, Ok(()));
        }
        dirs.truncate(1);
        (dirs, Err("codex has no home".into()))
    }
}

type Resolvers = BTreeMap<String, Box<dyn UsageSourceResolver>>;

fn act_out(scenario: &Scenario) -> String {
    let home = std::env::var(HOME).unwrap();
    let mut resolvers = Resolvers::new();
    let mut changes = 0;
    let mut answers = Vec::new();
    for step in &scenario.steps {
        let step: Vec<_> = step
            .iter()
            .map(|word| word.replace(HOME_WORD, &home))
            .collect();
        let step: Vec<_> = step.iter().map(|word| &word[..]).collect();
        let answer = here(|fs| act(fs, &home, &step, &mut resolvers, &mut changes));
        if !answer.is_empty() {
            answers.push(answer.replace(&home, HOME_WORD));
        }
    }
    answers.join("\n---\n")
}

/// Gives the folder of a changed file a time of its own, which a disk with coarse times may not.
fn changed(path: &str, changes: &mut u64) {
    *changes += 1;
    let folder = fs::File::open(Path::new(path).parent().unwrap()).unwrap();
    folder
        .set_modified(UNIX_EPOCH + Duration::from_secs(*changes))
        .unwrap();
}

fn act(fs: &Fs, home: &str, step: &[&str], resolvers: &mut Resolvers, changes: &mut u64) -> String {
    let above = |path: &str| fs::create_dir_all(Path::new(path).parent().unwrap()).unwrap();
    match *step {
        ["write", path, content] => {
            above(path);
            fs::write(path, content).unwrap();
            changed(path, changes);
        }
        ["mode", path, word] => {
            let mode = match word {
                "run" => 0o755,
                "own" => 0o700,
                "read" => 0o644,
                _ => panic!("no mode {word}"),
            };
            fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
        }
        ["folder", path] => fs::create_dir_all(path).unwrap(),
        ["link", path, to] => {
            above(path);
            symlink(to, path).unwrap();
        }
        ["remove", path] => match Path::new(path).is_dir() {
            true => fs::remove_dir_all(path).unwrap(),
            false => fs::remove_file(path).unwrap(),
        },
        ["move", from, to] => {
            above(to);
            fs::rename(from, to).unwrap();
            changed(to, changes);
        }
        ["pointer", folder] => {
            fs::create_dir_all(folder).unwrap();
            let pointer = attnskill::skill_file("SKILL.md").unwrap();
            fs::write(format!("{folder}/SKILL.md"), pointer).unwrap();
        }
        ["retired"] => {
            let kept = attnskill::replace_retired_attn_skill_with_pointer(fs);
            let told = match kept {
                Ok(kept) => format!("{} {}", kept.is_some(), quoted(&kept.unwrap_or_default())),
                Err(err) => format!("error: {err}"),
            };
            return format!("{told}\n{}", tree(home));
        }
        ["ensure", stack, word] => {
            let stack = stack == "stack";
            let sync = attnskill::ensure_workflow_skills_installed(fs, folders(word), stack);
            return format!("{}\n{}", synced(sync), tree(home));
        }
        ["install", word] => {
            let sync = attnskill::install_workflow_skill(fs, folders(word));
            return format!("{}\n{}", synced(sync), tree(home));
        }
        ["stack", on, word] => {
            let sync = attnskill::sync_attn_stack(fs, folders(word), on == "on");
            return format!("{}\n{}", synced(sync), tree(home));
        }
        ["plugins", data, word, ref skills @ ..] => {
            let skill = |skill: &&str| {
                let (name, dir) = skill.split_once('|').unwrap();
                PluginSkill {
                    plugin: "plug".into(),
                    name: name.into(),
                    dir: dir.into(),
                }
            };
            let desired: Vec<_> = skills.iter().map(skill).collect();
            let told = match attnskill::sync_plugin_skills(fs, data, folders(word), &desired) {
                Ok(attempted) => attempted.to_string(),
                Err(err) => format!("error: {err}"),
            };
            let ledger = Path::new(data).join("plugin-skills.json");
            let ledger = fs::read_to_string(ledger).unwrap_or_default();
            return format!("{told}\n{ledger}\n{}", tree(home));
        }
        [word @ ("claude usage" | "codex usage"), path] => {
            let resolver = resolvers.entry(path.into()).or_insert_with(|| match word {
                "claude usage" => Box::new(ClaudeUsageSourceResolver::new(path)),
                _ => Box::new(CodexUsageSourceResolver::new(path)),
            });
            return match resolver.discover(fs) {
                Ok(sources) => {
                    let sources = sources.iter().map(|source| {
                        format!(
                            r#"{{"ID":"{}","Path":"{}","Root":{},"Purpose":"{}"}}"#,
                            source.id, source.path, source.root, source.purpose
                        )
                    });
                    format!("[{}]", sources.collect::<Vec<_>>().join(","))
                }
                Err(err) => format!("error: {err}"),
            };
        }
        ["rollout", path] => return transcript::resolve_codex_rollout_path(fs, path),
        ["resume", codex, id] => {
            let found = transcript::find_codex_transcript_for_resume(fs, codex, id);
            let archived = transcript::find_archived_codex_transcript(fs, codex, id);
            return format!("{found}|{archived}");
        }
        ["claude transcript", id] => return transcript::find_claude_transcript(fs, id),
        _ => panic!("no step {step:?}"),
    }
    String::new()
}
