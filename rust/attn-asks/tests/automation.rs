#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::symlink;
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use attn_asks::automation::{
    ContinuationContract, EffectiveLaunch, LocationSpec, ScheduleSpec, compile_schedule,
    parse_definition_yaml, run_guard,
};
use attn_foundation::launchcontract::{APPROVAL_AUTO, APPROVAL_AUTO_REVIEW};
use attn_rt::{CancelCtx, CtxError, files};
use jiff::Timestamp;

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

#[test]
fn a_command_runs_in_a_folder_for_half_an_hour_and_takes_nothing_of_an_agent() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().canonicalize().unwrap();
    let head = "api_version: attn.dev/automations/v1alpha1\nname: Tidy\n";
    let manual = "trigger: {type: manual}\n";
    let location = format!(
        "location: {{type: directory, path: {}}}\n",
        folder.display()
    );
    let command = "command: {run: \"make tidy\"}\n";
    let read = |raw: &str| files::here(|fs| parse_definition_yaml(fs, raw));
    let whole = format!("{head}{manual}{command}{location}");
    let (spec, canonical) = read(&whole).unwrap();
    let kept = spec.command.unwrap();
    assert_eq!((&*kept.run, &*kept.time_limit), ("make tidy", "30m"));
    assert!(read(&canonical).is_ok(), "{canonical}");

    let refused = [
        (format!("{whole}prompt: Tidy up.\n"), "prompt"),
        (format!("{whole}launch: {{driver: codex}}\n"), "launch"),
        (format!("{whole}join_queue: false\n"), "join_queue"),
        (format!("{whole}member: vesta\n"), "member"),
        (whole.replace("manual", "github_review_requested"), "github_review_requested"),
        (
            whole.replace(manual, "trigger: {type: scheduled, schedule: {cron: \"@daily\", time_zone: UTC}, catch_up: latest, continuity: fresh}\n"),
            "trigger.continuity",
        ),
        (
            whole.replace(manual, "trigger: {type: scheduled, schedule: {cron: \"@daily\", time_zone: UTC}}\n"),
            "catch_up",
        ),
        (whole.replace("make tidy", " "), "command.run"),
        (whole.replace(&location, ""), "location"),
        (whole.replace("tidy\"}", "tidy\", time_limit: 25h}"), "24h"),
        (whole.replace("tidy\"}", "tidy\", time_limit: soon}"), "time_limit"),
    ];
    for (definition, named) in refused {
        let refusal = read(&definition).unwrap_err().to_string();
        assert!(refusal.contains(named), "{named}: {refusal}");
    }
}

#[tokio::test]
async fn a_cancelled_guard_says_why_and_ends_what_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let held = dir.path().join("held");
    assert!(
        Command::new("mkfifo")
            .arg(&held)
            .status()
            .unwrap()
            .success()
    );
    let (ctx, cancel) = CancelCtx::background().with_cancel();
    let heard = tokio::task::spawn_blocking(move || {
        let mut held = BufReader::new(File::open(held).unwrap());
        let mut heard = String::new();
        held.read_line(&mut heard).unwrap();
        cancel.cancel_cause(CtxError::DeadlineExceeded);
        held.read_to_string(&mut heard).unwrap();
        heard
    });
    let command = "exec 3>held; (echo started >&3; (sleep 2; echo late >&3); :) & wait";
    let ended = run_guard(&ctx, dir.path().to_str().unwrap(), None, command).await;
    assert_eq!(ended.failure, "guard cancelled: context deadline exceeded");
    assert_eq!(heard.await.unwrap(), "started\n");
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

/// Go never ends here: robfig's walk goes round the day that is missing.
#[test]
fn a_schedule_goes_on_after_a_day_that_its_zone_skipped() {
    let after = UNIX_EPOCH + Duration::from_secs(1_324_740_800);
    for (zone, cron, want) in [
        (
            "Pacific/Apia",
            "0 0 28-31 12 *",
            "2011-12-28T10:00:00Z 2011-12-29T10:00:00Z 2011-12-30T10:00:00Z 2012-12-27T10:00:00Z",
        ),
        (
            "Pacific/Apia",
            "0 0 30 12 *",
            "2012-12-29T10:00:00Z 2013-12-29T10:00:00Z",
        ),
        (
            "Pacific/Fakaofo",
            "59 23 31 12 *",
            "2011-12-31T10:59:00Z 2012-12-31T10:59:00Z",
        ),
    ] {
        let spec = ScheduleSpec {
            cron: cron.into(),
            time_zone: zone.into(),
            ..ScheduleSpec::default()
        };
        let compiled = files::here(|fs| compile_schedule(fs, &spec)).unwrap();
        let next = compiled.upcoming(after, want.split(' ').count());
        let next = next.into_iter().map(|at| Timestamp::try_from(at).unwrap());
        let next: Vec<String> = next.map(|at| at.to_string()).collect();
        assert_eq!(next.join(" "), want, "{cron} in {zone}");
    }
}
