//! The answers recorded in internal/daemon/internal/checkout/testdata.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fmt::Display;
use std::path::Path;
use std::sync::{Arc, Mutex};

use attn_git::Error;
use attn_git::checkout::{
    Admission, Inspector, LocalPath, Ready, Resolver, Target, Verdict, with_ready,
};
use attn_protocol::{CheckoutInspectMessage, CheckoutInspection, PathPresence, SavedPath};
use attn_rt::CancelCtx;
use attn_rt::golang::json;
use serde_json::{Value, json as value};

const CORPUS: &str =
    include_str!("../../../internal/daemon/internal/checkout/testdata/corpus.jsonl");

struct Record {
    root: String,
    lines: Vec<Value>,
}

impl Record {
    fn got(&mut self, name: &str, got: impl serde::Serialize) {
        let got: Value = serde_json::from_str(&json(&got).unwrap()).unwrap();
        self.lines.push(value!({"name": name, "got": got}));
    }

    fn outcome(&mut self, name: &str, outcome: Result<&str, impl Display>) {
        match outcome {
            Ok(got) => self.got(name, got),
            Err(err) => {
                let err = err.to_string().replace(&self.root, "{ROOT}");
                self.lines.push(value!({"name": name, "error": err}));
            }
        }
    }
}

type Asked = Arc<Mutex<Vec<CheckoutInspectMessage>>>;

fn inspector(asked: &Asked, presence: PathPresence, down: bool) -> Inspector {
    let asked = asked.clone();
    Arc::new(move |_, message| {
        let cwd = SavedPath::new(format!("{}/", message.cwd));
        asked.lock().unwrap().push(message);
        Box::pin(async move {
            if down {
                return Err(Error::new("bridge down"));
            }
            Ok(CheckoutInspection::new(cwd, presence))
        })
    })
}

async fn started(cwd: &str) -> Result<&'static str, Error> {
    with_ready(cwd, async |_: Ready| Ok("started")).await
}

async fn looks(record: &mut Record, root: &Path) {
    for name in ["", ".", "gone", "file", "file/under", "dangling", "loop"] {
        let path = format!("{}/{name}", root.display());
        let local = Verdict::local(&LocalPath::here(&path)).await;
        let inspection = local.inspection();
        let (exists, is_directory) = match inspection.presence() {
            PathPresence::Missing => (false, false),
            PathPresence::NotDirectory => (true, false),
            PathPresence::Directory => (true, true),
        };
        record.got(
            &format!("local {name}"),
            [
                local.present(),
                local.missing(),
                local.error().is_some(),
                exists,
                is_directory,
            ],
        );
        record.outcome(&format!("require {name}"), local.require().map(|_| ""));
        let ready = started(&format!(" {path}\n")).await;
        record.outcome(&format!("ready {name}"), ready);
    }
    record.outcome("ready nothing", started(" ").await);
    let never = Verdict::default().require();
    record.outcome("never inspected", never.map(|_| ""));
}

async fn admissions(record: &mut Record) {
    let target = Target {
        machine: "studio".into(),
        cwd: "/work/web".into(),
        refs: vec!["main".into()],
        worktree_branch: Some("topic".into()),
        ..Target::default()
    };
    let asked = Asked::default();
    let there = inspector(&asked, PathPresence::Directory, false);
    let gone = inspector(&asked, PathPresence::Missing, false);
    let found = Resolver::new(there, gone);
    let unreachable = inspector(&asked, PathPresence::Directory, true);
    let down = Resolver::new(
        unreachable,
        inspector(&asked, PathPresence::NotDirectory, false),
    );
    let ctx = &CancelCtx::background();
    let mut admitted = |name: &str, admission: Result<Admission, Error>| {
        let asked = std::mem::take(&mut *asked.lock().unwrap());
        record.got(&format!("{name}: asked"), asked);
        record.outcome(name, admission.as_ref().map(|_| "admitted"));
        let Ok(admission) = admission else { return };
        for (subject, machine) in [("a", "studio"), ("b", "studio"), ("a", "")] {
            let directory = admission.directory(subject, machine);
            record.outcome(&format!("{name}: {subject} on {machine}"), directory);
        }
    };
    admitted("found", found.admit(ctx, "a", target.clone()).await);
    let no_start = found.admit(ctx, "", target.clone()).await;
    admitted("found for no start", no_start);
    let present = found.admit_present(ctx, "a", "studio", "/work/web").await;
    admitted("gone", present);
    admitted("down", down.admit(ctx, "a", target).await);
    let present = down.admit_present(ctx, "a", "studio", "/work/web").await;
    admitted("a file", present);
    let recorded = |subject| Admission::recorded(subject, "studio", "/work/gone");
    admitted("recorded", recorded("a"));
    admitted("recorded for no start", recorded(""));
}

#[tokio::test]
async fn each_folder_is_admitted_or_refused_as_in_go() {
    let made = tempfile::tempdir().unwrap();
    let root = made.path();
    std::fs::write(root.join("file"), "").unwrap();
    std::os::unix::fs::symlink("gone", root.join("dangling")).unwrap();
    std::os::unix::fs::symlink("loop", root.join("loop")).unwrap();
    let mut record = Record {
        root: root.to_str().unwrap().into(),
        lines: Vec::new(),
    };
    looks(&mut record, root).await;
    admissions(&mut record).await;
    let lines = CORPUS
        .lines()
        .map(|line| serde_json::from_str(line).unwrap());
    let recorded: Vec<Value> = lines.collect();
    for (gave, want) in record.lines.iter().zip(&recorded) {
        assert_eq!(gave, want);
    }
    assert_eq!(record.lines.len(), recorded.len());
}
