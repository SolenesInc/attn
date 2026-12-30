//! The `browser` commands.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use attn_foundation::command::{
    BrowserBackArgs, BrowserClickArgs, BrowserCommandArgs, BrowserCookiesArgs, BrowserFindArgs,
    BrowserForwardArgs, BrowserOpenArgs, BrowserPdfArgs, BrowserPressArgs, BrowserReloadArgs,
    BrowserScreenshotArgs, BrowserScrollArgs, BrowserSnapshotArgs, BrowserTypeArgs,
    BrowserWaitArgs, CODE_BAD_CAPTURE, CODE_WRITE_FAILED, Caller, HandlerError, Refusal, Then,
    refuse, usage,
};
use attn_protocol::{BrowserFileResult, BrowserOpenResult, BrowserResult};
use attn_rt::files::Fs;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{decode_base64, filepath};
use attn_rt::{CancelCtx, files};
use serde_json::{Map, Value, json};

use crate::browser::{BrowserControl, DEFAULT_TIMEOUT};
use crate::prelude::*;
use attnd_base::desktops_files::caller_paths::caller_destination;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const DEFAULT_WAIT_MS: i64 = 5000;

const DEFAULT_SCREENSHOT: &str = "attn-browser.png";

const DEFAULT_PDF: &str = "attn-browser.pdf";

// The most that a tool call may put as the timeout in params, so that the call answers within DEFAULT_TIMEOUT (20 s): the
// action's timeout and TIMEOUT_MARGIN (5 s). That is under the shortest tool-call limit of the harnesses that call attn's
// tools, pi-mcp 1.3.0's 30 s request default, below Claude Code's 60 s and Codex's 300 s.
const TOOL_MAX_ACTION_MS: f64 = 15000.0;

pub fn register(f: &mut Features) {
    macro_rules! plain {
        ($($name:literal, $args:ty, $action:literal, $params:expr;)*) => {
            $(f.catalog_legacy($name, |d, ctx, caller, args: $args| async move {
                let asked = BrowserControl {
                    params: $params,
                    ..action($action, args.tile)
                };
                d.browse(&ctx, &caller, asked).await
            });)*
        };
    }
    plain! {
        "browser snapshot", BrowserSnapshotArgs, "snapshot", None;
        "browser back", BrowserBackArgs, "back", None;
        "browser forward", BrowserForwardArgs, "forward", None;
        "browser reload", BrowserReloadArgs, "reload", None;
        "browser cookies", BrowserCookiesArgs, "get_all_cookies", Some("{}".into());
    }
    f.catalog_legacy("browser open", Daemon::run_browser_open);
    f.catalog_legacy("browser find", Daemon::run_browser_find);
    f.catalog_legacy("browser wait", Daemon::run_browser_wait);
    f.catalog_legacy("browser click", Daemon::run_browser_click);
    f.catalog_legacy("browser type", Daemon::run_browser_type);
    f.catalog_legacy("browser press", Daemon::run_browser_press);
    f.catalog_legacy("browser scroll", Daemon::run_browser_scroll);
    f.catalog_legacy("browser command", Daemon::run_browser_command);
    f.catalog_legacy("browser screenshot", Daemon::run_browser_screenshot);
    f.catalog_legacy("browser pdf", Daemon::run_browser_pdf);
}

/// Why a page did not open, after the name of the command.
#[derive(Debug)]
struct NotOpened(HandlerError);

impl fmt::Display for NotOpened {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "open_browser: {}", self.0)
    }
}

impl Error for NotOpened {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&*self.0)
    }
}

fn action(name: &str, tile: String) -> BrowserControl {
    BrowserControl {
        action: name.into(),
        tile,
        ..BrowserControl::default()
    }
}

fn with_params(name: &str, tile: String, params: &Value) -> BrowserControl {
    BrowserControl {
        params: Some(params.to_string()),
        ..action(name, tile)
    }
}

fn locator_params(
    using: String,
    value: String,
    name: String,
) -> Result<Map<String, Value>, Refusal> {
    if using.trim().is_empty() || value.trim().is_empty() {
        return Err(usage("{using} and {value} are required"));
    }
    let mut params = Map::new();
    params.insert("using".into(), using.into());
    params.insert("value".into(), value.into());
    if !name.is_empty() {
        params.insert("name".into(), name.into());
    }
    Ok(params)
}

fn is_blank(value: &str) -> bool {
    value.trim().is_empty()
}

fn browser_params(given: String, wait: bool) -> Result<String, Refusal> {
    let params = match given.is_empty() {
        true => "{}".into(),
        false => given,
    };
    let Ok(Value::Object(object)) = serde_json::from_str(&params) else {
        return Err(usage("{params} must be a JSON object"));
    };
    let timeout = object.get("timeout").and_then(Value::as_f64);
    if !wait && timeout.is_some_and(|timeout| timeout > TOOL_MAX_ACTION_MS) {
        let within = attn_rt::golang::duration_string(DEFAULT_TIMEOUT);
        return Err(usage(format!(
            "a tool call's {{params}} timeout is at most {TOOL_MAX_ACTION_MS} ms, so the call answers within {within}; look again with a later call"
        )));
    }
    Ok(params)
}

/// Puts the file in place at once, for its owner alone to read.
pub fn write_private_file(fs: &Fs, path: &str, data: &[u8]) -> Result<(), String> {
    let folder = filepath::dir(path);
    let prefix = format!(".{}.tmp-", filepath::base(path));
    let made = fs.create_temp(&folder, &prefix);
    let (mut to, temp) = made.map_err(|err| {
        let near = filepath::join(&[&folder, &prefix]);
        format!("open {near}: {}", os_error(&err))
    })?;
    let written = std::io::Write::write_all(&mut to, data);
    let closed = attn_rt::files::close(to);
    let shown = temp.display();
    let kept = written.and(closed);
    let kept = kept.map_err(|err| format!("write {shown}: {}", os_error(&err)));
    let kept = kept.and_then(|()| {
        let moved = fs.rename(&temp, path);
        moved.map_err(|err| format!("rename {shown} {path}: {}", os_error(&err)))
    });
    if kept.is_err() {
        let _ = fs.remove_file(&temp);
    }
    kept
}

#[methods]
impl Daemon {
    async fn refuse_browser_from_outpost(
        &self,
        ctx: &CancelCtx,
        wire: &str,
    ) -> Result<(), HandlerError> {
        let host = self.origin_host(ctx);
        if host.is_empty() {
            return Ok(());
        }
        let name = self.outpost_name(&host).await;
        Err(format!("{wire} is not supported from {name}").into())
    }

    async fn run_browser_open(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: BrowserOpenArgs,
    ) -> Result<Then, HandlerError> {
        self.refuse_browser_from_outpost(&ctx, "open_browser")
            .await?;
        let named = self.named_browser_target(&caller, &args.tile).await?;
        let opening = self.open_browser(&args.url, &caller, named);
        opening.await.map_err(NotOpened)?;
        Then::answer(&BrowserOpenResult { url: args.url })
    }

    async fn control_browser(
        &self,
        ctx: &CancelCtx,
        caller: &Caller,
        mut asked: BrowserControl,
    ) -> Result<String, HandlerError> {
        self.refuse_browser_from_outpost(ctx, "browser_control")
            .await?;
        asked.named = self.named_browser_target(caller, &asked.tile).await?;
        let controlled = self.run_browser_control(caller, asked).await;
        controlled.map_err(|err| format!("browser_control: {err}").into())
    }

    async fn browse(
        &self,
        ctx: &CancelCtx,
        caller: &Caller,
        asked: BrowserControl,
    ) -> Result<Then, HandlerError> {
        let data = self.control_browser(ctx, caller, asked).await?;
        Then::answer(&BrowserResult { data })
    }

    async fn run_browser_find(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: BrowserFindArgs,
    ) -> Result<Then, HandlerError> {
        let params = locator_params(args.using, args.value, args.name)?;
        let action = match args.all {
            true => "find_elements",
            false => "find_element",
        };
        let asked = with_params(action, args.tile, &params.into());
        self.browse(&ctx, &caller, asked).await
    }

    async fn run_browser_wait(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: BrowserWaitArgs,
    ) -> Result<Then, HandlerError> {
        let mut params = locator_params(args.using, args.value, args.name)?;
        let state = match args.state.is_empty() {
            true => "attached".into(),
            false => args.state,
        };
        params.insert("state".into(), state.into());
        let timeout = args.timeout.unwrap_or(DEFAULT_WAIT_MS);
        params.insert("timeout".into(), timeout.into());
        let asked = with_params("wait_for", args.tile, &params.into());
        self.browse(&ctx, &caller, asked).await
    }

    async fn run_browser_click(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: BrowserClickArgs,
    ) -> Result<Then, HandlerError> {
        let asked = match (is_blank(&args.selector), is_blank(&args.element)) {
            (true, true) => {
                return Err(usage("{selector} <css> or {element} <id> is required").into());
            }
            (false, true) => BrowserControl {
                selector: Some(args.selector.trim().into()),
                ..action("click", args.tile)
            },
            (_, false) => {
                let params = json!({"element": args.element});
                with_params("click_element", args.tile, &params)
            }
        };
        self.browse(&ctx, &caller, asked).await
    }

    async fn run_browser_type(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: BrowserTypeArgs,
    ) -> Result<Then, HandlerError> {
        let is_nowhere = is_blank(&args.selector) && is_blank(&args.element);
        let text = args.text.filter(|_| !is_nowhere).ok_or_else(|| {
            usage("{selector} <css> or {element} <id>, plus {text}, are required")
        })?;
        if is_blank(&args.element) {
            let asked = BrowserControl {
                selector: Some(args.selector.trim().into()),
                text: Some(text),
                ..action("type", args.tile)
            };
            return self.browse(&ctx, &caller, asked).await;
        }
        let (tile, element) = (args.tile, args.element);
        let clearing = with_params("clear_element", tile.clone(), &json!({"element": element}));
        self.control_browser(&ctx, &caller, clearing).await?;
        let params = json!({"element": element, "text": text});
        let asked = with_params("send_keys_to_element", tile, &params);
        self.browse(&ctx, &caller, asked).await
    }

    async fn run_browser_press(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: BrowserPressArgs,
    ) -> Result<Then, HandlerError> {
        if args.text.is_empty() {
            return Err(usage("{text} <key> is required").into());
        }
        let params = json!({"actions": [{"type": "key", "id": "keyboard", "actions": [
            {"type": "keyDown", "value": args.text},
            {"type": "keyUp", "value": args.text},
        ]}]});
        let asked = with_params("perform_actions", args.tile, &params);
        self.browse(&ctx, &caller, asked).await
    }

    async fn run_browser_scroll(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: BrowserScrollArgs,
    ) -> Result<Then, HandlerError> {
        let (x, y) = (args.x.unwrap_or_default(), args.y.unwrap_or_default());
        let params = json!({"actions": [{"type": "wheel", "id": "wheel", "actions": [
            {"type": "scroll", "deltaX": x, "deltaY": y},
        ]}]});
        let asked = with_params("perform_actions", args.tile, &params);
        self.browse(&ctx, &caller, asked).await
    }

    async fn run_browser_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: BrowserCommandArgs,
    ) -> Result<Then, HandlerError> {
        let asked = BrowserControl {
            params: Some(browser_params(args.params, args.wait)?),
            ..action(&args.action, args.tile)
        };
        self.browse(&ctx, &caller, asked).await
    }

    async fn run_browser_screenshot(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: BrowserScreenshotArgs,
    ) -> Result<Then, HandlerError> {
        let path = match args.path.is_empty() {
            true => DEFAULT_SCREENSHOT.into(),
            false => args.path,
        };
        let asked = action("screenshot", args.tile);
        self.capture_browser(&ctx, &caller, asked, "PNG", &path)
            .await
    }

    async fn run_browser_pdf(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: BrowserPdfArgs,
    ) -> Result<Then, HandlerError> {
        let path = match args.path.is_empty() {
            true => DEFAULT_PDF.into(),
            false => args.path,
        };
        let asked = BrowserControl {
            params: Some(browser_params(args.params, args.wait)?),
            ..action("print_page", args.tile)
        };
        self.capture_browser(&ctx, &caller, asked, "PDF", &path)
            .await
    }

    async fn capture_browser(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        asked: BrowserControl,
        kind: &str,
        path: &str,
    ) -> Result<Then, HandlerError> {
        let to = caller_destination("path", path);
        let (path, _) = self.caller_path(ctx, caller, to).await?;
        let data = self.control_browser(ctx, caller, asked).await?;
        let bytes = decode_base64(&data)
            .map_err(|err| refuse(CODE_BAD_CAPTURE, format!("decode {kind}: {err}")))?;
        let to = path.clone();
        let written = files::outside(move |fs| write_private_file(fs, &to, &bytes)).await;
        written.map_err(|err| refuse(CODE_WRITE_FAILED, format!("write {path}: {err}")))?;
        Then::answer(&BrowserFileResult { path })
    }
}
