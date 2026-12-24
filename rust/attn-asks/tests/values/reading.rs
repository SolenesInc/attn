use std::collections::HashMap;
use std::sync::LazyLock;

use attn_asks::reading::{Guide, handlers};
use attn_foundation::command::{Caller, Handler, as_refusal};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;

use super::{Answers, Go};

static PAGES: LazyLock<Answers> =
    LazyLock::new(|| Go::read("reading").values.remove("reading pages").unwrap());

const GUIDE: Guide = Guide {
    index: || PAGES[""].clone(),
    topic: |name| match PAGES[name].strip_prefix("failed: ") {
        Some(missing) => Err(missing.into()),
        None => Ok(PAGES[name].clone()),
    },
};

#[test]
fn reading() {
    let mut go = Go::read("reading");
    go.values.remove("reading pages");
    let rules = |name: &str| (name == "seed").then(|| "rules of seed".into());
    let handlers: HashMap<_, _> = handlers(rules, GUIDE).into();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let run = |handler: &Handler, args: &str, through_tools| {
        let caller = Caller {
            through_tools,
            ..Caller::default()
        };
        match runtime.block_on(handler(CancelCtx::background(), caller, args)) {
            Ok(then) => format!("{} {}", then.teaching, quote(then.result.as_str().unwrap())),
            Err(err) => {
                let refusal = as_refusal(err.as_ref());
                format!("{}: {}", refusal.code, refusal.message)
            }
        }
    };
    go.agrees("reading skill", |args| {
        run(&handlers["skill"], args, false) + "\n" + &run(&handlers["skill"], args, true)
    });
    go.agrees("reading guide", |args| run(&handlers["guide"], args, false));
    go.all_asked();
}
