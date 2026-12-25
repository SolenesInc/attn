//! Runs the scenarios of internal/git/testdata/corpus.jsonl, which holds the answers of Go's package, on real
//! repositories. Each runs in a process of its own, because a scenario changes the environment.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::golang::url::Url;
use attn_rt::golang::{filepath, pathmatch, rfc3339};
use attn_rt::{CancelCtx, CancelGuard, CtxError, files};
use bstr::{BString, ByteSlice};
use serde::Deserialize;
use serde_json::{Value, json};

use super::branch::expand_path;
use super::changed_files::ChangedFile;
use super::command::redact_git_arg;
use super::rebuildable::parse_rebuildable;
use super::resolve::{repo_name_from_remote, same_repository};
use super::saved_loss::loss_token;
use super::search::around_match;
use super::snapshot::{megabytes, parse_changes};
use super::*;
use crate::error::{Cause, Error};

const CORPUS: &str = include_str!("../../../../internal/git/testdata/corpus.jsonl");
const CHILD: &str = "ATTN_CORPUS_SCENARIO";

const GIT_CONFIG: &str = "[user]\n name = test\n email = test@test.com\n[init]\n defaultBranch = main\n[gc]\n auto = 0\n[maintenance]\n auto = false\n[advice]\n detachedHead = false\n[protocol \"file\"]\n allow = always\n";

const PRELUDE: &str = include_str!("../../../../internal/git/testdata/prelude.sh");

#[derive(Deserialize)]
struct Scenario {
    name: String,
    steps: Vec<Vec<String>>,
    answers: Vec<Value>,
}

fn scenarios() -> Vec<Scenario> {
    let scenarios = CORPUS
        .lines()
        .map(|line| serde_json::from_str(line).unwrap());
    scenarios.collect()
}

#[test]
fn each_scenario_gets_the_answers_of_go() {
    let scenarios = scenarios();
    if let Ok(name) = std::env::var(CHILD) {
        let scenario = scenarios.iter().find(|scenario| scenario.name == name);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let answers = runtime.block_on(Run::new().answers(&scenario.unwrap().steps));
        std::fs::write(
            std::env::var("ANSWERS").unwrap(),
            Value::from(answers).to_string(),
        )
        .unwrap();
        return;
    }
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    let failures = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(scenario) = scenarios.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let found = differences(scenario);
                    failures.lock().unwrap().extend(found);
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

fn differences(scenario: &Scenario) -> Vec<String> {
    let name = &scenario.name;
    let answers = match answers_of_child(name) {
        Ok(answers) => answers,
        Err(printed) => return vec![format!("{name}\n{printed}")],
    };
    let steps = scenario.steps.iter().zip(&scenario.answers).zip(&answers);
    steps
        .filter(|((_, want), got)| want != got)
        .map(|((step, want), got)| format!("{name}: {step:?}\n answers {got}\n    want {want}"))
        .collect()
}

fn answers_of_child(name: &str) -> Result<Vec<Value>, String> {
    let folder = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(folder.path()).unwrap();
    let (root, temp) = (base.join("root"), base.join("temp"));
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&temp).unwrap();
    std::fs::write(root.join(".gitconfig"), GIT_CONFIG).unwrap();
    let answers = base.join("answers.json");
    let test = std::thread::current().name().map(str::to_string);
    let test = test.unwrap_or_else(|| {
        concat!(module_path!(), "::each_scenario_gets_the_answers_of_go").replacen(
            "attn_git::",
            "",
            1,
        )
    });
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--nocapture"])
        .current_dir(&root)
        .env_clear()
        .env(CHILD, name)
        .env("ANSWERS", &answers)
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("TMPDIR", &temp)
        .env("HOME", &root)
        .env("ROOT", &root)
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join(".gitconfig"))
        .env("GIT_AUTHOR_DATE", "2026-01-02T03:04:05Z")
        .env("GIT_COMMITTER_DATE", "2026-01-02T03:04:05Z")
        .output()
        .unwrap();
    if !out.status.success() {
        let printed = [out.stdout, out.stderr].concat();
        return Err(String::from_utf8_lossy(&printed).into_owned());
    }
    let left: Vec<_> = std::fs::read_dir(&temp).unwrap().collect();
    if !left.is_empty() {
        return Err(format!("left in the temporary folder: {left:?}"));
    }
    Ok(serde_json::from_slice(&std::fs::read(answers).unwrap()).unwrap())
}

struct Run {
    root: String,
    base: Vec<(OsString, OsString)>,
    ctx: CancelCtx,
    stop: CancelGuard,
    client: Client,
    saved: SavedCheckout,
    index: CloneIndex,
    names: HashMap<String, String>,
    unnamed: Vec<(String, String)>,
}

impl Run {
    fn new() -> Run {
        let root = std::env::var("ROOT").unwrap();
        let (ctx, stop) = CancelCtx::background().with_cancel();
        Run {
            base: std::env::vars_os().collect(),
            ctx,
            stop,
            client: Client,
            saved: SavedCheckout::default(),
            index: CloneIndex::default(),
            names: HashMap::from([("ROOT".into(), root.clone())]),
            unnamed: vec![(git_program(), "{GIT}".into())],
            root,
        }
    }

    fn shell(&self, script: &str) -> String {
        let out = Command::new("/bin/sh")
            .args(["-c", &format!("exec 2>&1\n{PRELUDE}\n{script}")])
            .current_dir(&self.root)
            .env_clear()
            .envs(self.base.iter().map(|(k, v)| (k, v)))
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{script}: {}\n{printed}", out.status);
        printed.trim_end_matches('\n').into()
    }

    async fn answers(mut self, steps: &[Vec<String>]) -> Vec<Value> {
        let mut answers = Vec::new();
        for step in steps {
            let answer = self.answer(step).await;
            answers.push(self.pruned(answer));
        }
        answers
    }

    fn filled(&self, text: &str) -> String {
        let names = self.names.iter();
        names.fold(text.to_string(), |text, (name, value)| {
            text.replace(&format!("{{{name}}}"), value)
        })
    }

    /// The answer without the fields that say nothing and without the names of this run.
    fn pruned(&self, value: Value) -> Value {
        match value {
            Value::String(text) => {
                let text = without_mount_point(text);
                let names = self.unnamed.iter();
                let text = names.fold(text, |text, (value, name)| text.replace(value, name));
                text.replace(&self.root, "{ROOT}").into()
            }
            Value::Array(items) => items.into_iter().map(|item| self.pruned(item)).collect(),
            Value::Object(fields) => {
                let said = |value: &Value| match value {
                    Value::Null => false,
                    Value::Bool(set) => *set,
                    Value::Number(number) => number.as_i64() != Some(0),
                    Value::String(text) => !text.is_empty(),
                    Value::Array(items) => !items.is_empty(),
                    Value::Object(fields) => !fields.is_empty(),
                };
                let fields = fields.into_iter().map(|(key, value)| {
                    let key = self.pruned(key.into());
                    (key.as_str().unwrap().to_string(), self.pruned(value))
                });
                Value::Object(fields.filter(|(_, value)| said(value)).collect())
            }
            other => other,
        }
    }

    async fn answer(&mut self, step: &[String]) -> Value {
        let args: Vec<String> = step[1..].iter().map(|arg| self.filled(arg)).collect();
        let name = &step[0][..];
        match name {
            "$" => return self.shell(&args[0]).into(),
            "=" => {
                let value = self.shell(&args[1]);
                self.names.insert(args[0].clone(), value);
                return Value::Null;
            }
            "env" => {
                unsafe { std::env::set_var(&args[0], &args[1]) };
                return Value::Null;
            }
            "cancel" => {
                self.stop.cancel();
                return Value::Null;
            }
            _ => {}
        }
        let short = name.strip_prefix('!');
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match self.call(short.unwrap_or(name), &args).await {
            Ok(answer) => answer,
            Err(err) => {
                let mut message = err.to_string();
                if short.is_some() {
                    message = format!("{}failed", message.split("failed").next().unwrap());
                }
                json!({"error": message, "kind": kind(&err)})
            }
        }
    }

    async fn call(&mut self, name: &str, a: &[&str]) -> Result<Value, Error> {
        let (ctx, client) = (&self.ctx, &self.client);
        let done = |answer: Result<(), Error>| answer.map(|()| json!("done"));
        let printed = |answer: Result<Vec<u8>, crate::Failed>| {
            Ok::<_, Error>(json!(String::from_utf8_lossy(&answer?)))
        };
        let owned: Vec<String> = a.iter().map(|arg| arg.to_string()).collect();
        Ok(match name {
            "output" => printed(client.output(ctx, operation(a[0]), a[1], &a[2..]).await)?,
            "combined" => printed(client.combined(ctx, operation(a[0]), a[1], &a[2..]).await)?,
            "noOutput" => done(client.no_output(ctx, operation(a[0]), a[1], &a[2..]).await)?,
            "stdin" => {
                let stdin = a[1].as_bytes().to_vec();
                let op = Operation::Metadata;
                printed(
                    client
                        .output_with_stdin(ctx, op, a[0], stdin, &a[2..])
                        .await,
                )?
            }
            "ask" => {
                let out = client.ask(ctx, Operation::Metadata, a[0], &a[1..]).await?;
                text(&out)
            }
            "timeout" => {
                let limit = attn_rt::golang::parse_duration(a[1]).unwrap();
                let op = operation(a[0]);
                printed(
                    client
                        .output_with_timeout(ctx, op, limit, a[2], &a[3..])
                        .await,
                )?
            }
            "inRepository" => {
                let chosen: Vec<(&str, &str)> = pairs(a[1]);
                let op = Operation::Metadata;
                printed(
                    client
                        .output_in_repository(ctx, op, a[0], &chosen, &a[2..])
                        .await,
                )?
            }
            "authorized" => {
                let op = Operation::Network;
                let out =
                    client.combined_with_http_authorization(ctx, op, a[0], a[1], a[2], &a[3..]);
                printed(out.await)?
            }
            "canonicalize" => json!(files::run(move |fs| canonicalize_path(fs, &owned[0])).await),
            "branchInfo" => {
                let info = client.branch_info(ctx, a[0]).await;
                json!({"Branch": info.branch, "IsWorktree": info.is_worktree, "MainRepo": info.main_repo, "Repository": info.repository, "Origin": info.origin})
            }
            "repoRoot" => json!(client.repo_root(ctx, a[0]).await?),
            "picker" => {
                let root = client.resolve_picker_repo_target(ctx, a[0]).await;
                json!(root.unwrap_or("none".into()))
            }
            "headCommit" => json!(client.head_commit(ctx, a[0]).await?),
            "expand" => json!(expand_path(a[0])),
            "deleteBranch" => done(client.delete_branch(ctx, a[0], a[1], a[2] == "force").await)?,
            "switchBranch" => done(client.switch_branch(ctx, a[0], a[1]).await)?,
            "createBranch" => done(client.create_branch(ctx, a[0], a[1]).await)?,
            "currentBranch" => json!(client.current_branch(ctx, a[0]).await?),
            "checkedOutBranch" => json!(client.checked_out_branch(ctx, a[0]).await?),
            "listRemotes" => listed_or_null(client.list_remotes(ctx, a[0]).await?),
            "refExists" => json!(client.ref_exists(ctx, a[0], a[1]).await?),
            "branchCommit" => json!(client.branch_commit(ctx, a[0], a[1]).await?),
            "fetchBranch" => done(client.fetch_remote_branch(ctx, a[0], a[1], a[2]).await)?,
            "fetchRemotes" => done(client.fetch_remotes(ctx, a[0]).await)?,
            "pullRevision" => {
                let number = a[2].parse().unwrap();
                let ensured =
                    client.ensure_pull_request_revision(ctx, a[0], a[1], number, a[3], a[4]);
                done(ensured.await)?
            }
            "headInfo" => json!(client.head_commit_info(ctx, a[0]).await.unwrap_or_default()),
            "defaultBranch" => json!(client.default_branch(ctx, a[0]).await?),
            "changedWork" => {
                let work = client.changed_work(ctx, a[0]).await?;
                json!({"Files": changed_files(&work.files), "Token": work.token})
            }
            "changesSince" => {
                let changes = client.worktree_changes_since(ctx, a[0], a[1]).await?;
                json!({"Head": changes.head, "Dirty": changes.dirty, "Moved": changes.moved})
            }
            "cloneShallow" => {
                let cloned = client.clone_depth_one(ctx, a[0], a[1], self.base.clone());
                done(cloned.await.map(|_| ()).map_err(Error::from))?
            }
            "clone" => done(client.clone_repo(ctx, a[0], a[1]).await)?,
            "ensureRepo" => json!(client.ensure_repo(ctx, a[0], a[1]).await?),
            "parseRemote" => {
                json!(parse_remote(a[0]).map_or("none".into(), |id| id.to_string()))
            }
            "parseIdentity" => json!(parse_identity(a[0])?.to_string()),
            "parseRepoArg" => match parse_repo_arg(a[0])? {
                RepoArg::Identity(id) => json!(id.to_string()),
                RepoArg::Short(OwnerName { owner, name }) => json!([owner, name]),
            },
            "landed" => json!(client.landed_as_patches(ctx, a[0], a[1], a[2]).await?),
            "onSomeBranch" => json!(client.on_some_branch(ctx, a[0], a[1]).await?),
            "cacheKey" => json!(repository_cache_key(a[0])),
            "validate" => json!(client.validate_local_clone(ctx, a[0], a[1]).await?),
            "cloneOrigin" => json!(client.local_clone_origin(ctx, a[0], a[1]).await?),
            "managedClone" => {
                json!(
                    client
                        .ensure_managed_clone(ctx, a[0], a[1], a[2], a[3])
                        .await?
                )
            }
            "personalClone" => json!(client.clone_personal(ctx, a[0], a[1], a[2]).await?),
            "publish" => json!(client.publish_managed_clone(ctx, a[0], a[1], a[2]).await?),
            "origin" => json!(client.repository_origin(ctx, a[0]).await),
            "originIdentity" => {
                let id = client.origin_identity(ctx, a[0]).await?;
                json!(id.map_or(String::new(), |id| id.to_string()))
            }
            "parseRebuildable" => covered(&parse_rebuildable(a[0].as_bytes())?, &a[1..]),
            "rebuildableAt" => covered(&client.rebuildable_at(ctx, a[0], a[1]).await?, &a[2..]),
            "sortIgnored" => {
                let rebuildable = parse_rebuildable(a[2].replace(',', "\n").as_bytes())?;
                let vouched = vouched(a[1]);
                let entries = files::run(move |fs| {
                    let ignored: Vec<BString> = owned[3..].iter().map(|e| e[..].into()).collect();
                    sort_ignored(fs, &owned[0], &ignored, &vouched, &rebuildable)
                });
                ignored_entries(&entries.await)
            }
            "sameBytes" => done(
                files::run(move |fs| same_bytes(fs, Path::new(&owned[0]), &owned[1], &owned[2]))
                    .await,
            )?,
            "fileSum" => json!(files::run(move |fs| file_sum(fs, Path::new(&owned[0]))).await?),
            "resolveRepo" => json!(client.resolve_repo_dir(ctx, a[0]).await?),
            "remoteName" => json!(repo_name_from_remote(a[0])),
            "sameRepo" => json!(same_repository(a[0], a[1])),
            "loss" => {
                let loss = client.saved_checkout_loss(ctx, a[0], &self.saved).await?;
                let commits = loss.commits.iter();
                let commits: Vec<Value> = commits
                    .map(|lost| json!({"Commit": lost.commit, "Subject": lost.subject}))
                    .collect();
                json!({"Held": loss.held, "Commits": commits, "Files": changed_files(&loss.files), "Token": loss.token.len().to_string()})
            }
            "lossToken" => {
                let commits = a[1].split(',').filter(|commit| !commit.is_empty());
                let commits: Vec<LostCommit> = commits
                    .map(|commit| LostCommit {
                        commit: commit.into(),
                        subject: "x".into(),
                    })
                    .collect();
                let files = a[2..].iter().zip(0..);
                let files: Vec<ChangedFile> = files
                    .map(|(path, bytes)| ChangedFile {
                        path: (*path).into(),
                        status: "M ".into(),
                        bytes,
                    })
                    .collect();
                json!(loss_token(a[0], &commits, &files))
            }
            "scan" => checkouts(self.index.scan(scan_roots(a)).await),
            "freshScan" => checkouts(CloneIndex::default().scan(scan_roots(a)).await),
            "readOrigin" => json!(files::run(move |fs| read_origin_url(fs, &owned[0])).await),
            "listFiles" => paths(&client.list_files(ctx, a[0]).await?),
            "listMatching" => paths(&client.list_files_matching(ctx, a[0], &a[1..]).await?),
            "grep" => {
                let number = |at: usize| a[at].parse().unwrap();
                let found = client.grep(ctx, a[0], a[1], number(2), number(3), number(4));
                let found = found.await?;
                let hits = found.hits.iter().map(
                    |hit| json!({"Path": text(&hit.path), "Line": hit.line, "Text": text(&hit.text)}),
                );
                json!({"Hits": hits.collect::<Vec<_>>(), "Crowded": paths(&found.crowded), "More": found.more})
            }
            "aroundMatch" => text(around_match(a[0].into(), a[1], a[2].parse().unwrap())),
            "resolveCommit" => json!(client.resolve_commit(ctx, a[0], a[1]).await?),
            "updateRef" => done(client.update_ref(ctx, a[0], a[1], a[2]).await)?,
            "snapshot" => {
                let limits = limits(&a[3..]);
                let (commit, left) = client
                    .snapshot_worktree(ctx, a[0], a[1], a[2], limits)
                    .await?;
                let left = left
                    .iter()
                    .map(|left| json!({"Path": text(&left.path), "Reason": left.reason}));
                json!({"Commit": commit, "LeftOut": left.collect::<Vec<_>>()})
            }
            "blobs" => {
                let specs: Vec<BString> = a[1..].iter().map(|spec| (*spec).into()).collect();
                let blobs = client.read_blobs(ctx, a[0], &specs).await?;
                blobs.iter().map(|blob| blob.as_deref().map(text)).collect()
            }
            "treeChanges" => file_changes(&client.tree_changes(ctx, a[0], a[1], a[2]).await?),
            "worktreeChanges" => {
                let changes = client.worktree_changes(ctx, a[0], a[1], limits(&a[2..]));
                file_changes(&changes.await?)
            }
            "parseChanges" => file_changes(&parse_changes(a[0].as_bytes())),
            "megabytes" => json!(megabytes(a[0].parse().unwrap())),
            "states" => {
                let states = client.list_worktree_states(ctx, a[0]).await?;
                let states = states.iter().map(
                    |state| json!({"Path": state.path, "Branch": state.branch, "HeadSHA": state.head_sha, "Detached": state.detached, "Locked": state.locked, "Prunable": state.prunable}),
                );
                states.collect()
            }
            "dirtyCount" => json!(client.worktree_dirty_count(ctx, a[0]).await?),
            "unsaved" => {
                let unsaved = client.unsaved_files(ctx, a[0]).await?;
                json!({"Changed": unsaved.changed, "Ignored": ignored_entries(&unsaved.ignored)})
            }
            "ignored" => ignored_entries(&client.ignored_entries(ctx, a[0]).await?),
            "setup" => {
                let setup = client.read_worktree_setup(ctx, a[0]).await?;
                let locks = setup.locks.iter();
                let locks: HashMap<&String, String> =
                    locks.map(|(name, at)| (name, instant(Some(*at)))).collect();
                json!({"AddedAt": instant(setup.added_at), "GitUsed": instant(setup.git_used), "Underway": setup.underway, "Locks": locks})
            }
            "isAncestor" => json!(client.is_ancestor(ctx, a[0], a[1], a[2]).await?),
            "ahead" => json!(client.commits_ahead(ctx, a[0], a[1], a[2]).await?),
            "treeHashes" => {
                let hashes = client.tree_hashes_on_history(ctx, a[0], a[1]).await?;
                json!(std::collections::BTreeSet::from_iter(hashes))
            }
            "treeHash" => json!(client.tree_hash(ctx, a[0], a[1]).await?),
            "stashCounts" => json!(client.stash_counts_by_branch(ctx, a[0]).await?),
            "lastCommit" => json!(instant(Some(client.last_commit_time(ctx, a[0]).await?))),
            "newest" => json!(instant(newest_tree_mod_time(ctx, a[0]).await?)),
            "traits" => {
                let traits = files::run(move |fs| read_repo_traits(fs, &owned[0])).await;
                let known = traits.is_some();
                let traits = traits.unwrap_or_default();
                json!([{"HasAgentsMD": traits.has_agents_md, "HasClaudeMD": traits.has_claude_md, "IsWorktree": traits.is_worktree, "HasRemote": traits.has_remote}, known])
            }
            "worktrees" => entries(&client.observe_worktrees(ctx, a[0]).await?),
            "liveWorktrees" => entries(&client.observe_live_worktrees(ctx, a[0]).await?),
            "prune" => done(client.prune_worktrees(ctx, a[0]).await)?,
            "forget" => done(client.forget_missing_worktree(ctx, a[0], a[1]).await)?,
            "finish" => done(client.finish_worktree_checkout(ctx, a[0]).await)?,
            "fromPoint" => {
                let made = client.create_worktree_from_point(ctx, a[0], a[1], a[2], a[3]);
                done(made.await)?
            }
            "detached" => {
                let made = client
                    .ensure_detached_worktree_at_revision(ctx, a[0], a[1], a[2], a[3])
                    .await;
                json!(made?)
            }
            "session" => {
                let persisted = a[4] == "persisted";
                let made = client
                    .ensure_automation_session_worktree(ctx, a[0], a[1], a[2], a[3], persisted)
                    .await;
                json!(made?)
            }
            "fromBranch" => done(
                client
                    .create_worktree_from_branch(ctx, a[0], a[1], a[2])
                    .await,
            )?,
            "fromRemote" => {
                let made = client.create_worktree_from_remote_branch(ctx, a[0], a[1], a[2]);
                json!(made.await?)
            }
            "deleteWorktree" => done(
                client
                    .delete_worktree(ctx, a[0], a[1], a[2] == "force")
                    .await,
            )?,
            "mainRepo" => {
                let main = files::run(move |fs| main_repo_from_worktree(fs, &owned[0])).await;
                json!(main.unwrap_or_default())
            }
            "repoWorktrees" => {
                listed_or_null(files::run(move |fs| repository_worktrees(fs, &owned[0])).await)
            }
            "isClean" => json!(client.is_worktree_clean(ctx, a[0]).await?),
            "generatePath" => json!(generate_worktree_path(a[0], a[1])),
            "resolveMain" => json!(client.resolve_main_repo_path(ctx, a[0]).await),
            "root" => json!(client.repository_root(ctx, a[0]).await?),
            "top" => json!(files::run(move |fs| repository_top(fs, &owned[0])).await),
            "redact" => json!(redact_git_arg(a[0].as_bytes())),
            "save" => {
                let saved = client.save_checkout(ctx, a[0], a[1], a[2]).await?;
                let short = saved.commit[..12].to_string();
                self.names.insert("SAVED".into(), saved.commit.clone());
                self.names.insert("SAVED12".into(), short.clone());
                self.unnamed.push((saved.commit.clone(), "{SAVED}".into()));
                self.unnamed.push((short, "{SAVED12}".into()));
                self.saved = saved.clone();
                json!({"Ref": saved.reference, "Commit": saved.commit, "Path": saved.path, "GitDir": saved.git_dir, "Branch": saved.branch, "Head": saved.head, "Ignored": paths(&saved.ignored)})
            }
            "vouch" => {
                self.saved.vouched = vouched(a[0]);
                json!("done")
            }
            "declare" => {
                self.saved.rebuildable = parse_rebuildable(a[0].as_bytes())?;
                json!("done")
            }
            "remove" => done(client.remove_saved_checkout(ctx, &self.saved).await)?,
            "restore" => done(client.restore_saved_checkout(ctx, a[0], &self.saved).await)?,
            "takeBack" => done(client.take_back_restore(ctx, a[0], a[1]).await)?,
            "matches" => {
                let with_ignored = a[1] == "ignored";
                let matches = client.matches_saved_checkout(ctx, a[0], &self.saved, with_ignored);
                done(matches.await)?
            }
            "release" => done(client.release_saved_checkout(ctx, a[0], &self.saved).await)?,
            "refCommit" => json!(client.saved_ref_commit(ctx, a[0], a[1]).await?),
            "match" => json!(
                pathmatch::matches(a[0].as_bytes(), a[1].as_bytes())
                    .map_err(|err| Error::new(err.to_string()))?
            ),
            "url" => {
                let url = Url::parse(a[0]).map_err(Error::new)?;
                json!({"Text": url.to_string(), "Scheme": url.scheme, "Host": text(&url.host), "Path": text(&url.path), "Escaped": url.escaped_path(), "Query": url.raw_query, "Fragment": text(&url.fragment), "Abs": url.is_abs()})
            }
            "isLocal" => json!(filepath::is_local(a[0])),
            _ => panic!("no call named {name:?}"),
        })
    }
}

fn git_program() -> String {
    let path = std::env::var_os("PATH").unwrap();
    let mut found = std::env::split_paths(&path).map(|folder| folder.join("git"));
    let found = found.find(|program| program.is_file()).unwrap();
    found.to_str().unwrap().into()
}

fn kind(err: &Error) -> String {
    match err.cause() {
        Cause::Refused(_) => "refused".into(),
        Cause::BareName(_) => "bare name".into(),
        Cause::AuthorizationMissing => "authorization".into(),
        Cause::Ended(CtxError::DeadlineExceeded) => "deadline".into(),
        Cause::Ended(_) => "canceled".into(),
        Cause::Exit(exit) => format!("exit {}", exit.code),
        _ => String::new(),
    }
}

fn operation(name: &str) -> Operation {
    match name {
        "metadata" => Operation::Metadata,
        "status" => Operation::Status,
        "diff" => Operation::Diff,
        "worktree" => Operation::Worktree,
        "network" => Operation::Network,
        "clone" => Operation::Clone,
        _ => panic!("no operation named {name:?}"),
    }
}

fn text(bytes: impl AsRef<[u8]>) -> Value {
    bytes.as_ref().to_str_lossy().into()
}

fn paths(paths: &[BString]) -> Value {
    listed_or_null(paths.iter().map(text).collect())
}

/// Go's answer for an empty list that it never made.
fn listed_or_null(items: Vec<impl serde::Serialize>) -> Value {
    if items.is_empty() {
        Value::Null
    } else {
        json!(items)
    }
}

fn pairs(text: &str) -> Vec<(&str, &str)> {
    let pairs = text.split(',').filter(|pair| !pair.is_empty());
    pairs.map(|pair| pair.split_once('=').unwrap()).collect()
}

fn vouched(text: &str) -> Vec<Vouched> {
    let claims = pairs(text).into_iter();
    let claims = claims.map(|(path, from)| Vouched {
        path: path.into(),
        from: from.into(),
    });
    claims.collect()
}

fn covered(rebuildable: &Rebuildable, entries: &[&str]) -> Value {
    let covered = entries
        .iter()
        .filter(|entry| rebuildable.covers((**entry).into()));
    covered.map(|entry| json!(entry)).collect()
}

/// Git says something else where the folder for temporary files is a file system of its own.
fn without_mount_point(text: String) -> String {
    let (start, end) = ("(or any parent up to mount point ", "not set).");
    let Some((before, rest)) = text.split_once(start) else {
        return text;
    };
    let after = rest.split_once(end).map_or("", |(_, after)| after);
    format!("{before}(or any of the parent directories): .git{after}")
}

fn limits(a: &[&str]) -> UntrackedLimits {
    UntrackedLimits {
        files: a[0].parse().unwrap(),
        bytes: a[1].parse().unwrap(),
        file_bytes: a[2].parse().unwrap(),
    }
}

fn scan_roots(a: &[&str]) -> Vec<ScanRoot> {
    let roots = a.iter().map(|root| root.split_once('=').unwrap());
    let roots = roots.map(|(path, depth)| ScanRoot {
        path: path.into(),
        depth: depth.parse().unwrap(),
    });
    roots.collect()
}

fn checkouts(found: Vec<Checkout>) -> Value {
    let found = found.iter().map(
        |c| json!({"Path": c.path, "MainRepo": c.main_repo, "Origin": c.origin, "OtherRemotes": c.other_remotes, "Branch": c.branch}),
    );
    found.collect()
}

fn changed_files(files: &[ChangedFile]) -> Value {
    let files = files
        .iter()
        .map(|file| json!({"Path": text(&file.path), "Status": file.status, "Bytes": file.bytes}));
    files.collect()
}

fn file_changes(changes: &[FileChange]) -> Value {
    let changes = changes.iter().map(
        |change| json!({"Status": change.status, "Path": text(&change.path), "OldPath": text(&change.old_path), "Added": change.added, "Removed": change.removed, "Binary": change.binary}),
    );
    listed_or_null(changes.collect())
}

fn ignored_entries(entries: &IgnoredEntries) -> Value {
    json!({"Replaceable": paths(&entries.replaceable), "Kept": paths(&entries.kept)})
}

fn entries(worktrees: &[WorktreeEntry]) -> Value {
    let worktrees = worktrees.iter().map(
        |entry| json!({"Path": entry.path, "Branch": entry.branch, "Prunable": entry.prunable}),
    );
    listed_or_null(worktrees.collect())
}

fn instant(at: Option<SystemTime>) -> String {
    at.map_or(String::new(), |at| {
        let seconds = at.duration_since(UNIX_EPOCH).unwrap().as_secs();
        rfc3339(UNIX_EPOCH + Duration::from_secs(seconds))
    })
}
