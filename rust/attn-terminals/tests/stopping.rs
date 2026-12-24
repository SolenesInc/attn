#![allow(clippy::disallowed_methods)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

use attn_rt::CancelCtx;
use attn_terminals::ptybackend::{Error, Kind, WorkerBackend, WorkerBackendConfig};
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
    let dir = tempfile::Builder::new()
        .prefix("at-")
        .tempdir_in("/tmp")
        .unwrap();
    let host = dir.path().join("attn-pty-host");
    std::fs::write(&host, script).unwrap();
    std::fs::set_permissions(&host, PermissionsExt::from_mode(0o755)).unwrap();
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
