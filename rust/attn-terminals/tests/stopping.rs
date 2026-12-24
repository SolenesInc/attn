#![allow(clippy::disallowed_methods)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

use attn_rt::CancelCtx;
use attn_terminals::ptybackend::{Kind, WorkerBackend, WorkerBackendConfig};
use tokio::sync::mpsc;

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

#[tokio::test(flavor = "multi_thread")]
async fn a_host_build_whose_check_a_stop_cut_is_not_taken_for_broken() {
    let dir = tempfile::Builder::new()
        .prefix("at-")
        .tempdir_in("/tmp")
        .unwrap();
    let host = dir.path().join("attn-pty-host");
    std::fs::write(&host, "#!/bin/sh\nexec sleep 1000\n").unwrap();
    std::fs::set_permissions(&host, PermissionsExt::from_mode(0o755)).unwrap();
    let (say, mut said) = mpsc::unbounded_channel::<String>();
    let backend = WorkerBackend::new_shared_host(WorkerBackendConfig {
        data_root: dir.path().to_string_lossy().into_owned(),
        daemon_instance_id: "d-stopping".into(),
        binary_path: host.to_string_lossy().into_owned(),
        logf: Arc::new(move |line| drop(say.send(line))),
        known_agent: |_| false,
    })
    .await
    .unwrap();
    let checking = tokio::spawn({
        let backend = backend.clone();
        async move {
            let ctx = CancelCtx::background();
            backend.validate_shared_candidate(&ctx, false).await
        }
    });
    while !said.recv().await.unwrap().contains("host starting") {}

    backend.shutdown().await;

    let failed = checking.await.unwrap().unwrap_err();
    assert!(!failed.is(Kind::ArtifactRejected), "{failed}");
    assert_eq!(receipts(dir.path().into()), Vec::<PathBuf>::new());
}
