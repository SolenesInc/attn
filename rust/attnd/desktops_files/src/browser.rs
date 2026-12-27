//! The browser tile, whose page an app draws and acts on for the daemon.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use attn_foundation::command::{Caller, HandlerError, refuse};
use attn_garden::layouttree::{Node, TILE_KIND_BROWSER, tile_leaves};
use attn_protocol::go_values::BROWSER_TILE_ID;
use attn_protocol::{BrowserControlRequestMessage, BrowserControlResultMessage};
use attn_rt::golang;
use attn_rt::golang::url::Url;
use attn_rt::receive::{From, Holds, Recovery, Rules, everyone};
use serde_json::{Map, Value};

use crate::ANSWERS_A_REQUEST;
use crate::prelude::*;
use attnd_base::desktops_files::agent_tiles::{AgentLocation, AgentTile};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const BROWSER_HOST_CAPABILITY: &str = "browser_host";

const CODE_NOT_A_BROWSER: &str = "not_a_browser";

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);

const TIMEOUT_MARGIN: Duration = Duration::from_secs(5);

const MAX_ACTION_TIMEOUT: Duration = Duration::from_secs(120);

// Chromium's cold start, open to the page's first answer: at most 4.5 s across 94 CI runs (p50 2.4 s) up to run 50641511906.
const PAGE_MADE_TIMEOUT: Duration = DEFAULT_TIMEOUT;

const ACTIONS: &[&str] = &[
    "accept_alert",
    "add_cookie",
    "back",
    "clear_element",
    "click",
    "click_element",
    "delete_all_cookies",
    "delete_cookie",
    "dismiss_alert",
    "element_screenshot",
    "execute_async_script",
    "execute_script",
    "find_element",
    "find_element_from_element",
    "find_element_from_shadow",
    "find_elements",
    "find_elements_from_element",
    "find_elements_from_shadow",
    "forward",
    "get_active_element",
    "get_alert_text",
    "get_all_cookies",
    "get_cookie",
    "get_element_attribute",
    "get_element_computed_label",
    "get_element_computed_role",
    "get_element_css_value",
    "get_element_property",
    "get_element_rect",
    "get_element_shadow_root",
    "get_element_tag_name",
    "get_element_text",
    "get_source",
    "get_title",
    "get_url",
    "get_window_handle",
    "get_window_handles",
    "is_element_displayed",
    "is_element_enabled",
    "is_element_selected",
    "navigate",
    "perform_actions",
    "print_page",
    "release_actions",
    "reload",
    "screenshot",
    "select_option",
    "send_alert_text",
    "send_keys_to_element",
    "snapshot",
    "switch_to_frame",
    "switch_to_parent_frame",
    "check",
    "type",
    "wait_for",
];

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::browser_control_result,
        Holds,
        everyone(ANSWERS_A_REQUEST),
        Recovery::Served,
        Rules::default(),
    );
}

/// What a page is asked, and by whom.
#[derive(Clone, Default)]
pub struct BrowserControl {
    pub action: String,
    pub params: Option<String>,
    pub selector: Option<String>,
    pub text: Option<String>,
    /// The tile that the caller named.
    pub tile: String,
    pub named: Option<BrowserTarget>,
}

#[derive(Clone)]
pub struct BrowserTarget {
    pub desktop_id: String,
    pub tile_id: String,
    location: AgentLocation,
    layout: Node,
}

impl BrowserTarget {
    pub fn is_open(&self) -> bool {
        tile_leaves(&self.layout).iter().any(|tile| {
            tile.tile_id == self.tile_id
                && tile.tile_kind == TILE_KIND_BROWSER
                && !tile.tile_params.is_empty()
        })
    }
}

fn control_timeout(params: &Map<String, Value>) -> Result<Duration, String> {
    let Some(raw) = params.get("timeout") else {
        return Ok(DEFAULT_TIMEOUT);
    };
    let milliseconds = raw.as_f64().filter(|milliseconds| *milliseconds >= 0.0);
    let milliseconds =
        milliseconds.ok_or("timeout must be a non-negative number of milliseconds")?;
    let most = MAX_ACTION_TIMEOUT.as_millis();
    if milliseconds > MAX_ACTION_TIMEOUT.as_secs_f64() * 1000.0 {
        return Err(format!("timeout cannot exceed {most} milliseconds"));
    }
    let asked = Duration::from_secs_f64(milliseconds / 1000.0);
    Ok(DEFAULT_TIMEOUT.max(asked + TIMEOUT_MARGIN))
}

pub fn validate_browser_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("url is required".into());
    }
    let parsed = Url::parse(raw).map_err(|err| format!("invalid url: {err}"))?;
    if parsed.scheme != "http" && parsed.scheme != "https" {
        return Err("only http and https urls are supported".into());
    }
    if parsed.host.is_empty() {
        return Err("url host is required".into());
    }
    Ok(parsed.to_string())
}

fn browser_action(action: &str) -> Result<String, String> {
    let action = action.trim().to_lowercase();
    match ACTIONS.contains(&action.as_str()) {
        true => Ok(action),
        false => Err(format!("unsupported action {}", golang::quote(&action))),
    }
}

#[methods]
impl Daemon {
    /// The newest window that shows the profile. Without one the newest of all, which may keep a page of the profile.
    pub(super) fn browser_host_for(&self, profile: &str) -> Option<Arc<WsClient>> {
        let is_host = |client: &WsClient| {
            client.is_trusted() && client.has_capability(BROWSER_HOST_CAPABILITY)
        };
        let shows = |client: &WsClient| is_host(client) && client.selected_profile() == profile;
        #[expect(
            clippy::disallowed_methods,
            reason = "it picks the app that shows the profile"
        )]
        let showing = self.hub.newest_client_matching(|client| shows(client));
        #[expect(
            clippy::disallowed_methods,
            reason = "with no app on the profile, any app of the home can host its browser"
        )]
        let host = showing.or_else(|| self.hub.newest_client_matching(|client| is_host(client)));
        host
    }

    async fn browser_target_for(&self, caller: &Caller) -> Result<BrowserTarget, HandlerError> {
        let profile = match caller.profile.is_empty() {
            true => String::new(),
            false => {
                let asked = self.resolve_garden_profile(&caller.session, &caller.profile, "");
                asked.await?.id
            }
        };
        let locating = self.current_agent_in_profile(&caller.session, &profile);
        let location = locating.await?;
        if location.desktop.is_empty() {
            let profile = &location.profile;
            let reason = format!("profile {profile} has no current desktop to open the browser on");
            return Err(reason.into());
        }
        let store = self.store.for_profile(&location.profile);
        let desktop = store.get_desktop(&location.desktop).await?;
        Ok(BrowserTarget {
            desktop_id: desktop.id,
            tile_id: BROWSER_TILE_ID.into(),
            location,
            layout: desktop.tree,
        })
    }

    pub(super) async fn named_browser_target(
        &self,
        caller: &Caller,
        name: &str,
    ) -> Result<Option<BrowserTarget>, HandlerError> {
        if name.is_empty() {
            return Ok(None);
        }
        let profile = self.tiles_profile(caller).await?;
        let tile = self.named_tile(&profile.id, name).await?;
        if tile.kind != TILE_KIND_BROWSER {
            let reason = format!("{} is a {} tile, not a browser", tile.name, tile.kind);
            return Err(refuse(CODE_NOT_A_BROWSER, reason).into());
        }
        let store = self.store.for_profile(&profile.id);
        let desktop = store.get_desktop(&tile.desktop_id).await?;
        Ok(Some(BrowserTarget {
            tile_id: tile.tile_id,
            location: AgentLocation {
                profile: profile.id,
                desktop: desktop.id.clone(),
                ..AgentLocation::default()
            },
            desktop_id: desktop.id,
            layout: desktop.tree,
        }))
    }

    async fn browser_target_of(
        &self,
        caller: &Caller,
        named: Option<BrowserTarget>,
    ) -> Result<BrowserTarget, HandlerError> {
        match named {
            Some(named) => Ok(named),
            None => self.browser_target_for(caller).await,
        }
    }

    pub(super) async fn open_browser(
        &self,
        url: &str,
        caller: &Caller,
        named: Option<BrowserTarget>,
    ) -> Result<(), HandlerError> {
        let url = validate_browser_url(url)?;
        let target = self.browser_target_of(caller, named).await?;
        let tile = AgentTile {
            id: target.tile_id.clone(),
            kind: TILE_KIND_BROWSER.into(),
            params: url.clone(),
            session: String::new(),
        };
        self.open_agent_tile(target.location.clone(), &tile, false)
            .await?;
        if target.is_open() {
            self.send_browser_navigation(&target, &url);
        }
        let desktop = &target.desktop_id;
        self.logf(&format!("open_browser: {url} on desktop {desktop}"));
        let asked = BrowserControl {
            action: "get_url".into(),
            ..BrowserControl::default()
        };
        let made = self.ask_browser_page(&target, asked, PAGE_MADE_TIMEOUT);
        if let Err(err) = made.await {
            self.logf(&format!(
                "open_browser: no page answered on desktop {desktop}: {err}"
            ));
        }
        Ok(())
    }

    fn send_browser_navigation(&self, target: &BrowserTarget, url: &str) {
        let Some(host) = self.browser_host_for(&target.location.profile) else {
            return;
        };
        let now = self.clock.wall().duration_since(UNIX_EPOCH);
        let request = BrowserControlRequestMessage {
            request_id: format!("browser-open-{}", now.unwrap_or_default().as_nanos()),
            desktop_id: target.desktop_id.clone(),
            tile_id: target.tile_id.clone(),
            action: "navigate".into(),
            text: Some(url.into()),
            ..BrowserControlRequestMessage::default()
        };
        self.send_to_client(&host, &request);
    }

    pub(super) async fn run_browser_control(
        &self,
        caller: &Caller,
        mut asked: BrowserControl,
    ) -> Result<String, String> {
        asked.action = browser_action(&asked.action)?;
        let selector = asked.selector.as_deref().unwrap_or_default().trim();
        let selector = (!selector.is_empty()).then(|| selector.to_owned());
        if ["click", "type"].contains(&asked.action.as_str()) && selector.is_none() {
            return Err(format!("{} requires --selector", asked.action));
        }
        if asked.action == "type" && asked.text.is_none() {
            return Err("type requires --text".into());
        }
        asked.selector = selector;
        let mut params = match &asked.params {
            None => Map::new(),
            Some(params) => {
                let read: Option<Map<String, Value>> = serde_json::from_str(params)
                    .map_err(|err| format!("params must be a JSON object: {err}"))?;
                read.ok_or("params must be a JSON object")?
            }
        };
        let timeout = control_timeout(&params)?;
        if asked.action == "navigate" {
            let url = params.get("url").and_then(Value::as_str);
            let url = url.or(asked.text.as_deref()).unwrap_or_default();
            let url = validate_browser_url(url).map_err(|err| format!("navigate: {err}"))?;
            if asked.params.is_some() {
                params.insert("url".into(), url.clone().into());
                let normal = golang::json(&params).map_err(|err| format!("navigate: {err}"))?;
                asked.params = Some(normal);
            }
            asked.text = Some(url);
        }
        let named = asked.named.take();
        let shows_nothing = match named.is_some() {
            true => "that browser tile shows no page yet; open one in it first",
            false => "no browser tile is open for that session",
        };
        let target = self.browser_target_of(caller, named).await;
        let target = target.map_err(|err| err.to_string())?;
        if !target.is_open() {
            return Err(shows_nothing.into());
        }
        self.ask_browser_page(&target, asked, timeout).await
    }

    async fn ask_browser_page(
        &self,
        target: &BrowserTarget,
        asked: BrowserControl,
        timeout: Duration,
    ) -> Result<String, String> {
        let request = BrowserControlRequestMessage {
            desktop_id: target.desktop_id.clone(),
            tile_id: target.tile_id.clone(),
            action: asked.action,
            params: asked.params,
            selector: asked.selector,
            text: asked.text,
            ..BrowserControlRequestMessage::default()
        };
        let profile = &target.location.profile;
        self.ask_browser_host(profile, request, timeout).await
    }

    pub(super) async fn ask_browser_host(
        &self,
        profile: &str,
        mut request: BrowserControlRequestMessage,
        timeout: Duration,
    ) -> Result<String, String> {
        let host = self.browser_host_for(profile);
        let host = host.ok_or("no in-app browser host is connected")?;
        let pages = &self.desktops_files.browser_pages;
        let send = |id: &str| {
            request.request_id = id.into();
            self.send_to_client(&host, &request)
        };
        let unavailable = Err("in-app browser host is unavailable".into());
        let timed_out = Err("timed out waiting for the in-app browser".into());
        let asking = pages.ask(&host, timeout, send, unavailable, timed_out);
        asking.await
    }

    async fn browser_control_result(
        self: Arc<Self>,
        from: From<Self>,
        msg: BrowserControlResultMessage,
    ) {
        let client = &from.client;
        if !client.is_trusted() || !client.has_capability(BROWSER_HOST_CAPABILITY) {
            self.send_command_error(client, &msg.cmd, "trusted browser host required");
            return;
        }
        let result = match msg.error.filter(|err| !err.is_empty()) {
            Some(err) => Err(err),
            None if !msg.success => Err("browser host action failed".into()),
            None => Ok(msg.data.unwrap_or_default()),
        };
        let id = msg.request_id.trim();
        self.desktops_files.browser_pages.answer(client, id, result);
    }
}
