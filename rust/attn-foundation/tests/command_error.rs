#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::time::Duration;

use attn_foundation::command::{
    self, CODE_NO_SENDER, Caller, CommandError, Handler, Layer, Refusal, RefusalCode, Reply, Then,
};
use attn_foundation::protocol::RefusedError;
use attn_protocol::go_values::{REFUSAL_CONFLICT, REFUSAL_NOT_FOUND, REFUSAL_UNCLASSIFIED};
use attn_rt::{CancelCtx, golang};
use serde::Serialize;
use serde_json::Value;

fn wait<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(work)
}

fn layer_with_agent_msg(agent_msg: Handler) -> Layer {
    let plain = command::typed(|_, _, _: Value| async {
        Err(CommandError::internal("stub", io::Error::other("unused")))
    });
    let mut handlers = HashMap::new();
    let Err(missing) = Layer::new(HashMap::new()) else {
        panic!("Layer::new succeeded with no handlers");
    };
    let missing = missing.strip_prefix("command layer: ").unwrap();
    for problem in missing.split("; ") {
        let name: String =
            serde_json::from_str(problem.strip_prefix("no handler for ").unwrap()).unwrap();
        handlers.insert(&*name.leak(), plain.clone());
    }
    handlers.insert("agent msg", agent_msg);
    Layer::new(handlers).unwrap_or_else(|err| panic!("{err}"))
}

fn reply_json(handler: Handler) -> Value {
    let layer = layer_with_agent_msg(handler);
    let ran = wait(layer.run(CancelCtx::background(), Caller::default(), "agent msg", ""));
    let raw = golang::json(&Reply::of(ran).0).unwrap();
    serde_json::from_str(&raw).unwrap()
}

#[test]
fn command_error_variants_preserve_arguments_wire_contract() {
    let arg_refusal = reply_json(command::typed(|_, _, _: Value| async {
        Err(CommandError::refuse(RefusalCode::NoSender, "no sender"))
    }));
    assert_eq!(arg_refusal.get("error"), None);
    assert_eq!(arg_refusal.get("refusal"), None);
    assert_eq!(arg_refusal["command_refusal"]["code"], CODE_NO_SENDER);
    assert_eq!(arg_refusal["command_refusal"]["message"], "no sender");
    assert!(
        arg_refusal["command_refusal"]["fix"]
            .as_str()
            .is_some_and(|fix| !fix.is_empty()),
        "catalog spec fix should populate when refusal fix is empty"
    );

    let refused_err = reply_json(command::typed(|_, _, _: Value| async {
        Err(CommandError::from(RefusedError::new(
            REFUSAL_CONFLICT,
            "see {attn ask}",
        )))
    }));
    assert_eq!(refused_err["error"], "see attn ask");
    assert_eq!(refused_err["refusal"], REFUSAL_CONFLICT);
    assert_eq!(refused_err["command_refusal"]["code"], REFUSAL_CONFLICT);
    assert_eq!(refused_err["command_refusal"]["message"], "see {attn ask}");

    let non_arg_refusal = reply_json(command::typed(|_, _, _: Value| async {
        Err(CommandError::from(Refusal {
            code: CODE_NO_SENDER.into(),
            message: "m".into(),
            fix: "own".into(),
            arguments: false,
        }))
    }));
    assert_eq!(non_arg_refusal["error"], "m");
    assert_eq!(non_arg_refusal["refusal"], CODE_NO_SENDER);
    assert_eq!(non_arg_refusal["command_refusal"]["code"], CODE_NO_SENDER);
    assert_eq!(non_arg_refusal["command_refusal"]["message"], "m");
    assert_eq!(non_arg_refusal["command_refusal"]["fix"], "own");

    let retryable = reply_json(command::typed(|_, _, _: Value| async {
        Err(CommandError::retryable(
            RefusalCode::Unclassified,
            "retry later",
            Some(Duration::from_secs(2)),
        ))
    }));
    assert_eq!(retryable["error"], "retry later");
    assert_eq!(retryable["refusal"], REFUSAL_UNCLASSIFIED);
    assert_eq!(retryable["command_refusal"]["code"], REFUSAL_UNCLASSIFIED);
    assert_eq!(retryable["command_refusal"]["message"], "retry later");

    let internal = reply_json(command::typed(|_, _, _: Value| async {
        Err(CommandError::internal(
            "save ask",
            io::Error::other("disk full"),
        ))
    }));
    assert_eq!(internal["error"], "save ask: disk full");
    assert_eq!(internal["refusal"], REFUSAL_UNCLASSIFIED);
    assert_eq!(internal["command_refusal"]["code"], REFUSAL_UNCLASSIFIED);
    assert_eq!(
        internal["command_refusal"]["message"],
        "save ask: disk full"
    );
}

#[test]
fn then_answer_and_teach_work_with_command_error() {
    let answered =
        command::typed(|_, _, _: Value| async { Then::answer(&BTreeMap::from([("a", "<b>")])) });
    let done = reply_json(answered);
    assert_eq!(done["ok"], true);
    assert_eq!(done["command_result"]["a"], "<b>");

    let taught = command::typed(|_, _, _: Value| async { Then::teach("read the guide") });
    let ran = wait(taught(CancelCtx::background(), Caller::default(), "")).unwrap();
    assert!(ran.teaching);
    assert_eq!(ran.text().as_deref(), Some("read the guide"));

    let with_after = command::typed(|_, _, _: Value| async {
        Ok(Then {
            shown_once: true,
            ..Then::answer::<CommandError>(&"once")?
        })
    });
    let ran = wait(with_after(CancelCtx::background(), Caller::default(), "")).unwrap();
    assert!(ran.shown_once);
    assert_eq!(ran.text().as_deref(), Some("once"));

    struct BadJson;
    impl Serialize for BadJson {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("cannot encode"))
        }
    }

    let failed = reply_json(command::typed(|_, _, _: Value| async {
        Then::answer(&BadJson)
    }));
    assert_eq!(failed["refusal"], REFUSAL_UNCLASSIFIED);
    assert_eq!(failed["error"], "encode command result: cannot encode");
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "tests CommandError::from_legacy conversion behavior"
)]
fn from_legacy_preserves_structured_errors_and_wraps_plain_ones() {
    let arg = CommandError::from_legacy("op", command::refuse(CODE_NO_SENDER, "bad arg"));
    let arg_refusal = arg.to_refusal();
    assert_eq!(arg_refusal.code, CODE_NO_SENDER);
    assert_eq!(arg_refusal.message, "bad arg");
    assert!(arg_refusal.arguments);

    let refused = CommandError::from_legacy(
        "op",
        RefusedError::new(REFUSAL_NOT_FOUND, "missing {attn seed}"),
    );
    let refused_refusal = refused.to_refusal();
    assert_eq!(refused_refusal.code, REFUSAL_NOT_FOUND);
    assert_eq!(refused_refusal.message, "missing {attn seed}");
    assert!(!refused_refusal.arguments);

    let plain = CommandError::from_legacy("ask list", "bare failure");
    let plain_refusal = plain.to_refusal();
    assert_eq!(plain_refusal.code, REFUSAL_UNCLASSIFIED);
    assert_eq!(plain_refusal.message, "ask list: bare failure");
    assert!(!plain_refusal.arguments);
}

#[test]
fn server_fixes_populate_retryable_refusals_and_unknown_remote_codes_stay_intact() {
    let unreachable = reply_json(command::typed(|_, _, _: Value| async {
        Err(CommandError::retryable(
            RefusalCode::HomeUnreachable,
            "home is unreachable",
            None,
        ))
    }));
    assert_eq!(unreachable["refusal"], "home_unreachable");
    assert_eq!(unreachable["command_refusal"]["code"], "home_unreachable");
    assert_eq!(
        unreachable["command_refusal"]["fix"],
        "Nothing ran. Make the same call again once the home is reachable."
    );

    let forwarded = reply_json(command::typed(|_, _, _: Value| async {
        Err(CommandError::from(Refusal {
            code: "future_remote_code".into(),
            message: "from newer home".into(),
            fix: "upgrade".into(),
            arguments: false,
        }))
    }));
    assert_eq!(forwarded["refusal"], "future_remote_code");
    assert_eq!(forwarded["command_refusal"]["code"], "future_remote_code");
    assert_eq!(forwarded["command_refusal"]["fix"], "upgrade");
}
