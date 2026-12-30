use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, as_refusal};
use attn_markdown::json::Value;
use attn_modules::modules::{Command, codes};
use attn_rt::CancelCtx;
use serde_json::json;

use crate::prelude::*;
use attnd_base::desktops_files::caller_paths::caller_file;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub(super) async fn hand_over_files(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        profile: &str,
        command: &Command,
        args: &mut Value,
    ) -> Result<(), HandlerError> {
        let Some(declared) = &command.args else {
            return Ok(());
        };
        for (at, given) in declared.files_in("args", args) {
            let handed = self.handed_file(ctx, caller, profile, given);
            *given = handed.await.map_err(|err| {
                let mut refusal = as_refusal(&*err);
                refusal.code = codes::BAD_VALUE.into();
                let message = refusal
                    .message
                    .strip_prefix("{args} ")
                    .unwrap_or(&refusal.message);
                refusal.message = format!("{at}: {message}");
                refusal
            })?;
        }
        Ok(())
    }

    async fn handed_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        profile: &str,
        given: &Value,
    ) -> Result<Value, HandlerError> {
        let text = |name: &str| given.get(name).and_then(Value::as_str).unwrap_or_default();
        let (host, path) = match given.as_str() {
            Some(path) => {
                let asked = caller_file("args", path);
                let (path, _) = self.caller_path(ctx, caller, asked).await?;
                (self.origin_host(ctx), path)
            }
            None => (text("machine").to_owned(), text("path").to_owned()),
        };
        let (host, path) = self.placed_file(ctx, profile, &host, &path).await?;
        let file = match host.is_empty() {
            true => json!({ "path": path }),
            false => json!({ "path": path, "machine": host }),
        };
        Ok(file.into())
    }
}
