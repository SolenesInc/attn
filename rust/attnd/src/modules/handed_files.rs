//! Files that a caller hands to a module's command by their path.

use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, as_refusal};
use attn_markdown::json::Value;
use attn_modules::modules::{Command, codes};
use attn_rt::CancelCtx;
use serde_json::json;

use crate::daemon::Daemon;
use crate::desktops_files::caller_paths::caller_file;

impl Daemon {
    /// Puts in the place of each path in the arguments the file it leads to from where the caller is, at a path that a
    /// program at the home can read.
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
                refusal.message = format!("{at}: {}", refusal.message);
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
        let found = self.placed_file(ctx, profile, &host, &path).await?;
        let path = match found.host.is_empty() {
            true => found.path,
            false => {
                let brought = self.bring_file(ctx, profile, found.at, "", |_, _| {});
                brought.await?
            }
        };
        Ok(json!({ "path": path }).into())
    }
}
