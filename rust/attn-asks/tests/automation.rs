#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::os::unix::fs::symlink;

use attn_asks::automation::{
    ContinuationContract, EffectiveLaunch, LocationSpec, parse_definition_yaml, run_guard,
};
use attn_foundation::launchcontract::{APPROVAL_AUTO, APPROVAL_AUTO_REVIEW};
use attn_rt::{CancelCtx, files};

#[test]
fn a_definition_keeps_the_folder_that_a_link_leads_to() {
    let root = tempfile::tempdir().unwrap();
    let (target, link) = (root.path().join("target"), root.path().join("configured"));
    std::fs::create_dir(&target).unwrap();
    symlink(&target, &link).unwrap();
    let resolved = target.canonicalize().unwrap();
    let head = "api_version: attn.dev/automations/v1alpha1\nname: Canonical\nprompt: Inspect.\nlaunch: {driver: codex}\n";
    let link = link.to_str().unwrap();
    let folder =
        format!("{head}trigger: {{type: manual}}\nlocation: {{type: directory, path: {link}}}\n");
    let clone = format!(
        "{head}trigger: {{type: github_review_requested, repositories: {{mode: all_accessible}}}}\nlocation: {{type: repository_worktree, repository_sources: {{default: {{type: managed_cache}}, overrides: {{github.com/Owner/Repo: {{type: local_clone, path: {link}}}}}}}}}\n"
    );
    let read = |raw: &str| files::here(|fs| parse_definition_yaml(fs, raw)).unwrap();
    let (spec, canonical) = read(&folder);
    assert_eq!(spec.location.path, resolved.to_str().unwrap());
    assert!(!canonical.contains(link), "{canonical}");
    let (spec, _) = read(&clone);
    let sources = &spec.location.repository_sources.overrides;
    assert_eq!(
        sources["github.com/owner/repo"].path,
        resolved.to_str().unwrap()
    );
}

#[tokio::test]
async fn a_cancelled_guard_says_why() {
    let ctx = CancelCtx::background();
    let (ctx, cancel) = ctx.with_cancel();
    cancel.cancel();
    let ended = run_guard(&ctx, "/", &[], "sleep 1000").await;
    assert_eq!(ended.failure, "guard cancelled: context canceled");
}

#[test]
fn a_run_that_was_kept_under_the_old_name_of_auto_goes_on() {
    let contract = |mode: &str| {
        let launch = EffectiveLaunch {
            agent: "codex".into(),
            approval_driver_mode: mode.into(),
            ..EffectiveLaunch::default()
        };
        ContinuationContract::new("Review.", &launch, &LocationSpec::default())
    };
    assert_eq!(contract(APPROVAL_AUTO_REVIEW), contract(APPROVAL_AUTO));
    assert_ne!(contract("ask"), contract(APPROVAL_AUTO));
}
