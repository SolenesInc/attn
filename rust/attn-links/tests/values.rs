//! What this crate answers, against recorded values.

#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use attn_links::bridge::Build;
use attn_links::homegateway::*;
use attn_links::outpostbuild::{
    cache_dir, check_install_target, release_page_url, release_url, source_of,
};
use attn_links::outpostssh::{Client, control_path};
use attn_links::selfupdate::{
    BUILD_TIMEOUT_ENV, Facts, Install, STEP_TIMEOUT_ENV, build_timeout_from_env, is_newer,
    restart_marker_path, restart_marker_text, step_timeout_from_env, take_failure,
    write_restart_marker,
};
use attn_rt::files::here;
use attn_rt::gojson;
use attn_rt::golang::{self, duration_string};
use serde::Deserialize;
use serde::de::DeserializeOwned;

#[derive(Deserialize)]
struct Values {
    kinds: Vec<Kind>,
    newer: BTreeMap<String, String>,
    addresses: Vec<[String; 4]>,
    targets: Vec<[String; 4]>,
    folders: Vec<Folder>,
    sources: Vec<Source>,
    markers: Vec<[String; 3]>,
    failures: Vec<[String; 3]>,
    durations: Vec<[String; 3]>,
    masters: Vec<Master>,
    messages: BTreeMap<String, [String; 2]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Kind {
    facts: GoFacts,
    kind: String,
    label: String,
    gets: bool,
    refusal: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct GoFacts {
    channel: String,
    fingerprint: String,
    repository: String,
    instance: String,
    enrolled: bool,
    executable: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Folder {
    build: Build,
    platform: String,
    folder: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Source {
    text: String,
    name: String,
    found: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Master {
    instance: String,
    #[serde(rename = "ID")]
    id: String,
    destination: String,
    path: String,
    command: Vec<String>,
}

fn values() -> Values {
    serde_json::from_str(include_str!("../testdata/values.json")).unwrap()
}

#[test]
fn an_install_is_known_and_versions_are_ordered() {
    for of in values().kinds {
        let install = Install::detect(Facts {
            channel: of.facts.channel,
            fingerprint: of.facts.fingerprint,
            repository: of.facts.repository,
            instance: of.facts.instance,
            enrolled: of.facts.enrolled,
            executable: of.facts.executable,
        });
        assert_eq!(install.kind.as_str(), of.kind);
        assert_eq!(install.kind.label(), of.label);
        assert_eq!(install.gets_releases(), of.gets);
        assert_eq!(install.refusal_naming_channel(), of.refusal);
    }
    let newer = values().newer;
    let ordered = [
        "",
        "1.2.3",
        "v1.2.3",
        " 1.2.3\n",
        "1.2.3-rc.1",
        "1.2.3+x",
        "1.2.3x",
        "1.2",
        "1.2.3.4",
        "01.2.3",
        "1.10.0",
        "1.9.9",
        "2.0.0",
        "vv1.2.3",
        "1..3",
        "1.2.3-\nx",
        "9223372036854775807.0.0",
        "9223372036854775808.0.0",
        "-1.2.3",
        "1.2.3-",
        "1.2.+3",
        "１.2.3",
        "1.2.3-nightly.20261231",
        "1.2.3-nightly.20261231.2",
        "1.2.3-nightly.20270101",
    ];
    assert_eq!(newer.len(), ordered.len());
    for current in ordered {
        let than = ordered.map(|candidate| {
            if is_newer(current, candidate) {
                '1'
            } else {
                '0'
            }
        });
        assert_eq!(String::from_iter(than), newer[current], "{current:?}");
    }
}

#[test]
fn a_build_is_named_and_found_as_in_go() {
    for [source, version, release, page] in values().addresses {
        assert_eq!(release_url(&source, &version), release);
        assert_eq!(release_page_url(&source, &version), page);
    }
    for [instance, path, home, refusal] in values().targets {
        let refused = check_install_target(&instance, &path, &home).err();
        assert_eq!(refused.unwrap_or_default(), refusal);
    }
    for of in values().folders {
        assert_eq!(cache_dir("/cache/", &of.build, &of.platform), of.folder);
    }
    let dir = tempfile::tempdir().unwrap();
    let build = Build {
        version: "1".into(),
        source_fingerprint: "git:<a>".into(),
        protocol_version: "p".into(),
    };
    for of in values().sources {
        std::fs::write(dir.path().join("build-source.json"), &of.text).unwrap();
        let found = here(|fs| source_of(fs, dir.path().to_str().unwrap(), &build));
        assert_eq!(found.is_some(), of.found, "{}", of.text);
        assert_eq!(found.unwrap_or_default().name, of.name);
    }
}

#[test]
fn what_an_update_leaves_behind_is_read_as_in_go() {
    let kept = tempfile::tempdir().unwrap();
    let dir = kept.path().to_str().unwrap();
    let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for [reason, ago, text] in values().markers {
        here(|fs| write_restart_marker(fs, dir, &reason)).unwrap();
        let (sign, size) = match ago.strip_prefix('-') {
            Some(ahead) => (true, ahead),
            None => (false, &ago[..]),
        };
        let since = golang::parse_duration(size).unwrap();
        let began = if sign { now + since } else { now - since };
        let marker = std::fs::File::open(restart_marker_path(dir)).unwrap();
        marker.set_modified(began).unwrap();
        let said = here(|fs| restart_marker_text(fs, dir, now));
        assert_eq!(said.unwrap(), text, "{ago}");
    }
    for [text, run, cause] in values().failures {
        let path = kept.path().join("update-failure.json");
        std::fs::write(&path, &text).unwrap();
        let taken = here(|fs| take_failure(fs, dir, &run)).unwrap_or_default();
        assert_eq!(taken, cause, "{text} of {run:?}");
        assert!(!path.exists());
    }
}

/// The only test of this process that changes its environment, which no other test here reads.
#[test]
fn the_environment_is_read_as_in_go() {
    let set = |name, value: &str| unsafe { std::env::set_var(name, value) };
    for [text, build, step] in values().durations {
        set(BUILD_TIMEOUT_ENV, &text);
        set(STEP_TIMEOUT_ENV, &text);
        assert_eq!(duration_string(build_timeout_from_env()), build, "{text:?}");
        assert_eq!(duration_string(step_timeout_from_env()), step, "{text:?}");
    }
    set("ATTN_HARNESS_DATA_DIR", "/data");
    set("ATTN_HARNESS_CONTROL_ROOT", "/control/");
    for of in values().masters {
        let path = control_path(&of.instance, &of.id);
        assert_eq!(path, of.path);
        let client = Client::new(&of.destination, &path, &of.instance);
        assert_eq!(client.master_command(), of.command);
    }
}

fn again<T: DeserializeOwned + serde::Serialize>(text: &str) -> String {
    golang::json(&gojson::parse::<T>(text.as_bytes()).unwrap()).unwrap()
}

#[test]
#[expect(
    deprecated,
    reason = "round-trip test covers deprecated home gateway message types"
)]
fn a_phones_messages_are_read_and_written_as_in_go() {
    let mut messages = values().messages;
    macro_rules! same {
        ($($name:ident)*) => {$(
            for text in messages.remove(stringify!($name)).unwrap() {
                assert_eq!(again::<$name>(&text), text);
            }
        )*};
    }
    same! {
        HomeGatewayApprovalRule HomeGatewayApprovalRuleRevoke HomeGatewayApprovalRules
        HomeGatewayArtifactBox HomeGatewayArtifactChanged HomeGatewayArtifactChunk
        HomeGatewayArtifactClose HomeGatewayArtifactComment HomeGatewayArtifactCommentCommand
        HomeGatewayArtifactCommentResult HomeGatewayArtifactError HomeGatewayArtifactGet
        HomeGatewayArtifactOpen HomeGatewayArtifactWindow HomeGatewayAsk HomeGatewayAskAnswer
        HomeGatewayAskAnswerArtifact HomeGatewayAskAnswerCommand HomeGatewayAskAnswerResult
        HomeGatewayAskChoice HomeGatewayAskCommandBlock HomeGatewayAskCommandOpen
        HomeGatewayAskCommandOpenResult HomeGatewayAskCommandRun HomeGatewayAskDefault
        HomeGatewayAskDismissCommand HomeGatewayAskDismissResult HomeGatewayAskEvent
        HomeGatewayAskFile HomeGatewayAskImage HomeGatewayAskImageChunk HomeGatewayAskImageError
        HomeGatewayAskNumberSpec HomeGatewayAskPart HomeGatewayAskPlace HomeGatewayAskQuestion
        HomeGatewayAskReply HomeGatewayAskSeedMentions HomeGatewayAskSeedMentionsResult
        HomeGatewayAskThread HomeGatewayAskWhen HomeGatewayAsks HomeGatewayAttnData
        HomeGatewayCardConfirm HomeGatewayCardOpens HomeGatewayCardScreen HomeGatewayCardSource
        HomeGatewayCardUnwatch HomeGatewayCardWatch HomeGatewayChatApprove
        HomeGatewayChatApproveResult HomeGatewayChatBringBack HomeGatewayChatContinue HomeGatewayChatDraft
        HomeGatewayChatDraftChanged HomeGatewayChatDraftPicture HomeGatewayChatDraftSave
        HomeGatewayChatDraftSaveResult HomeGatewayChatDrafts HomeGatewayChatFileDiff HomeGatewayChatNote
        HomeGatewayChatPicture HomeGatewayChatTree
        HomeGatewayChatPictureChunk HomeGatewayChatPictureError HomeGatewayChatPointFiles HomeGatewayChatResult
        HomeGatewayChatRows HomeGatewayChatRowsResult HomeGatewayChatStop HomeGatewayChatStopTarget
        HomeGatewayChatWatch HomeGatewayCheckTally HomeGatewayCourierAck HomeGatewayCourierClose
        HomeGatewayCourierEnded HomeGatewayCrewMemberBetweenSessions HomeGatewayCrewStart
        HomeGatewayCrewStartResult HomeGatewayDataChange HomeGatewayDelegationRole
        HomeGatewayFileChunk HomeGatewayFileClose HomeGatewayFileError HomeGatewayFileOpen
        HomeGatewayFileOpened HomeGatewayFileShownBy HomeGatewayGarden HomeGatewayGardenSeeds
        HomeGatewayHello HomeGatewayLaunch HomeGatewayModule HomeGatewayModuleChanged
        HomeGatewayModuleLocalData HomeGatewayModuleResult HomeGatewayModuleRun
        HomeGatewayModuleScreen HomeGatewayModuleSources HomeGatewayModuleWrite
        HomeGatewayPairingRevoke HomeGatewayPairingRevokeResult HomeGatewayPing
        HomeGatewayPlotProgress HomeGatewayPong HomeGatewayProfile HomeGatewayPushBell
        HomeGatewayPushBellClear HomeGatewayPushBellClearResult HomeGatewayPushBellSet
        HomeGatewayPushBellSetResult HomeGatewayPushKey HomeGatewayPushPrefs
        HomeGatewayPushPrefsEvent HomeGatewayPushPrefsSet HomeGatewayPushPrefsSetResult
        HomeGatewayPushRules HomeGatewayRefused HomeGatewaySeed HomeGatewaySeedBlockToggle
        HomeGatewaySeedBodyChunk HomeGatewaySeedBodyGet HomeGatewaySeedBodyMismatch
        HomeGatewaySeedChanged HomeGatewaySeedCheck HomeGatewaySeedDetail HomeGatewaySeedError
        HomeGatewaySeedGet HomeGatewaySeedLogEntry HomeGatewaySeedLookup
        HomeGatewaySeedLookupResult HomeGatewaySeedMention HomeGatewaySeedMove
        HomeGatewaySeedNoteCommand HomeGatewaySeedResult HomeGatewaySeedWait
        HomeGatewaySeedWaitEndCommand HomeGatewaySession HomeGatewaySessions
        HomeGatewaySessionsClosed HomeGatewaySessionsClosedResult HomeGatewaySurfaceAction
        HomeGatewaySurfaceActionResult HomeGatewaySurfaceChanged HomeGatewaySurfaceClose
        HomeGatewaySurfaceOpen HomeGatewayUnserved HomeGatewayWaitCondition HomeGatewayWaitEnd
        HomeGatewayWakeCheck HomeGatewayWelcome SubmitPrompt SubmitResult TerminalAttach
        TerminalCredit TerminalDetach TerminalEnded TerminalError TerminalFocus TerminalInput
        TerminalResize TerminalResized TerminalScreen
    }
    assert!(messages.is_empty(), "{:?}", messages.keys());
}
