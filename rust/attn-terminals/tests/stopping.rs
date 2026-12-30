#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::buildinfo;
use attn_machine::{GO_ARCH, GO_OS};
use attn_ptyhost::ptyhost::{self, Artifact, ArtifactEnvironment, ArtifactReceipt};
use attn_ptyhost::ptyworker;
use attn_rt::CancelCtx;
use attn_rt::files::here;
use attn_terminals::ptybackend::{Error, Kind, WorkerBackend, WorkerBackendConfig};
use attn_test_programs::write_program;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

fn receipts(folder: PathBuf) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let below = entries.flat_map(|entry| match entry.path() {
        path if path.is_dir() => receipts(path),
        path => vec![path],
    });
    below
        .filter(|path| path.ends_with("receipt.json"))
        .collect()
}

struct Checking {
    dir: tempfile::TempDir,
    backend: Arc<WorkerBackend>,
    said: mpsc::UnboundedReceiver<String>,
}

/// A backend whose host build runs the script, and so never becomes ready.
async fn checking(script: &str) -> Checking {
    checking_in(data_root(), script).await
}

fn data_root() -> tempfile::TempDir {
    let mut named = tempfile::Builder::new();
    named.prefix("at-").tempdir_in("/tmp").unwrap()
}

async fn checking_in(dir: tempfile::TempDir, script: &str) -> Checking {
    let host = dir.path().join("attn-pty-host");
    write_program(&host, script, 0o755);
    let (say, said) = mpsc::unbounded_channel::<String>();
    let backend = WorkerBackend::new_shared_host(WorkerBackendConfig {
        data_root: dir.path().to_string_lossy().into_owned(),
        daemon_instance_id: "d-stopping".into(),
        binary_path: host.to_string_lossy().into_owned(),
        logf: Arc::new(move |line| drop(say.send(line))),
        known_agent: |_| false,
    })
    .await
    .unwrap();
    Checking { dir, backend, said }
}

impl Checking {
    async fn started(&mut self) -> JoinHandle<Result<(), Error>> {
        let backend = self.backend.clone();
        let mut check = tokio::spawn(async move {
            let ctx = CancelCtx::background();
            backend.validate_shared_candidate(&ctx, false).await
        });
        loop {
            tokio::select! {
                line = self.said.recv() => if line.unwrap().contains("host starting") {
                    return check;
                },
                ended = &mut check => panic!("the check started no host: {ended:?}"),
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_build_whose_check_a_stop_cut_is_not_taken_for_broken() {
    let mut checking = checking("#!/bin/sh\nexec sleep 1000\n").await;
    let check = checking.started().await;

    checking.backend.shutdown().await;

    let failed = check.await.unwrap().unwrap_err();
    assert!(!failed.is(Kind::ArtifactRejected), "{failed}");
    let found = receipts(checking.dir.path().into());
    assert_eq!(found, Vec::<PathBuf>::new());
}

/// Stores the build as one that passed its check.
fn known_good(dir: &str, source: &std::path::Path) -> Artifact {
    let source = source.to_str().unwrap();
    here(|fs| {
        let id = ptyhost::hash_artifact(fs, source).unwrap();
        let artifact = ptyhost::import_artifact(fs, dir, source, &id).unwrap();
        let receipt = ArtifactReceipt {
            environment: ArtifactEnvironment {
                os: GO_OS.into(),
                arch: GO_ARCH.into(),
                core_protocol: ptyworker::RPC_MAJOR,
                snapshot_format: buildinfo::get().snapshot_format.clone(),
                probe_contract: 1,
            },
            passed: true,
            reason: String::new(),
            checked_at: SystemTime::now(),
        };
        ptyhost::write_artifact_receipt(fs, dir, &id, &receipt).unwrap();
        artifact
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_host_build_stays_until_the_host_that_starts_on_it_has() {
    let root = data_root();
    let dir = ptyhost::artifacts_dir(root.path().to_str().unwrap(), "d-stopping");
    let source = root.path().join("old-host");
    std::fs::write(&source, "#!/bin/sh\nexit 1\n").unwrap();
    let old = known_good(&dir, &source);
    let mut checking = checking_in(root, "#!/bin/sh\nexit 2\n").await;
    let backend = checking.backend.clone();
    let ctx = CancelCtx::background();
    let starting = backend.launch_artifact(&ctx).await.unwrap();
    assert_eq!(starting.artifact, old);

    let new = known_good(&dir, &checking.dir.path().join("attn-pty-host"));
    let updated = backend.clone();
    let check = tokio::spawn(async move {
        let ctx = CancelCtx::background();
        updated.validate_shared_candidate(&ctx, false).await
    });
    while !checking
        .said
        .recv()
        .await
        .unwrap()
        .contains("artifact promoted")
    {}
    assert!(std::fs::metadata(&old.path).is_ok());
    assert!(!check.is_finished());

    drop(starting);
    check.await.unwrap().unwrap();
    assert!(std::fs::metadata(&old.path).is_err());
    let next = backend.launch_artifact(&ctx).await.unwrap();
    assert_eq!(next.artifact, new);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_whose_starter_has_left_is_asked_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let held = dir.path().join("held");
    let mut fifo = attn_rt::process::std_command("mkfifo");
    let mut making = fifo.arg(&held).spawn().unwrap();
    assert!(making.wait().unwrap().success());
    let script = format!(
        "#!/bin/sh\ntrap 'kill $!; echo asked >&3; exit' TERM\nexec 3>'{}'\nwhile :; do sleep 1000 3>&- & wait; done\n",
        held.display()
    );
    let mut checking = checking(&script).await;
    let check = checking.started().await;
    let opened = tokio::task::spawn_blocking(|| std::fs::File::open(held).unwrap());
    let held = opened.await.unwrap();

    check.abort();

    let said = tokio::task::spawn_blocking(|| std::io::read_to_string(held).unwrap());
    assert_eq!(said.await.unwrap(), "asked\n");
}
