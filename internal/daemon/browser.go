package daemon

import (
	"encoding/json"
	"fmt"
	"net/url"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	browserTileID                  = protocol.BrowserTileID
	browserControlDefaultTimeout   = 20 * time.Second
	browserControlTimeoutMargin    = 5 * time.Second
	browserControlMaxActionTimeout = 120 * time.Second
	// Chromium's cold start, open to the page's first answer: at most 4.5 s across 94 CI runs (p50 2.4 s) up to run 50641511906.
	browserPageMadeTimeout = browserControlDefaultTimeout
)

type browserControlResult struct {
	data string
	err  string
}

type browserTarget struct {
	desktopID string
	tileID    string
	location  agentLocation
	layout    layouttree.Node
}

func browserControlTimeout(params map[string]any) (time.Duration, error) {
	raw, ok := params["timeout"]
	if !ok {
		return browserControlDefaultTimeout, nil
	}
	milliseconds, ok := raw.(float64)
	if !ok || milliseconds < 0 {
		return 0, fmt.Errorf("timeout must be a non-negative number of milliseconds")
	}
	if milliseconds > float64(browserControlMaxActionTimeout.Milliseconds()) {
		return 0, fmt.Errorf("timeout cannot exceed %d milliseconds", browserControlMaxActionTimeout.Milliseconds())
	}
	requested := time.Duration(milliseconds * float64(time.Millisecond))
	timeout := requested + browserControlTimeoutMargin
	if timeout < browserControlDefaultTimeout {
		timeout = browserControlDefaultTimeout
	}
	return timeout, nil
}

func (d *Daemon) browserHostFor(profileID string) *wsClient {
	if d.wsHub == nil {
		return nil
	}
	showing := d.wsHub.NewestClientMatching(func(client *wsClient) bool {
		return client.IsBrowserHost() && client.selectedProfile() == profileID
	})
	if showing != nil {
		return showing
	}
	return d.wsHub.NewestClientMatching(func(client *wsClient) bool {
		return client.IsBrowserHost()
	})
}

func (d *Daemon) sendBrowserHostRequest(host *wsClient, request *protocol.BrowserControlRequestMessage) bool {
	if host == nil {
		return false
	}
	payload, err := json.Marshal(request)
	if err != nil {
		d.logf("browser host request marshal failed: %v", err)
		return false
	}
	return d.sendOutbound(host, outboundMessage{kind: messageKindText, payload: payload})
}

func validateBrowserURL(raw string) (string, error) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return "", fmt.Errorf("url is required")
	}
	parsed, err := url.Parse(raw)
	if err != nil {
		return "", fmt.Errorf("invalid url: %w", err)
	}
	if parsed.Scheme != "http" && parsed.Scheme != "https" {
		return "", fmt.Errorf("only http and https urls are supported")
	}
	if parsed.Host == "" {
		return "", fmt.Errorf("url host is required")
	}
	return parsed.String(), nil
}

func (d *Daemon) browserTargetFor(c command.Caller) (browserTarget, error) {
	profileID := ""
	if c.Profile != "" {
		profile, err := d.resolveGardenProfile(c.Session, c.Profile, "")
		if err != nil {
			return browserTarget{}, err
		}
		profileID = profile.ID
	}
	location, err := d.currentAgentInProfile(c.Session, profileID)
	if err != nil {
		return browserTarget{}, err
	}
	if location.desktopID == "" {
		return browserTarget{}, fmt.Errorf("profile %s has no current desktop to open the browser on", location.profileID)
	}
	desktop, err := d.profileStore(location.profileID).GetDesktop(location.desktopID)
	if err != nil {
		return browserTarget{}, err
	}
	return browserTarget{
		desktopID: desktop.ID,
		tileID:    browserTileID,
		location:  location,
		layout:    desktop.Tree,
	}, nil
}

func (d *Daemon) namedBrowserTarget(c command.Caller, name string) (*browserTarget, error) {
	if name == "" {
		return nil, nil
	}
	profile, err := d.tilesProfile(c)
	if err != nil {
		return nil, err
	}
	tile, err := d.namedTile(profile.ID, name)
	if err != nil {
		return nil, err
	}
	if tile.kind != string(layouttree.TileKindBrowser) {
		return nil, command.Refuse(codeNotABrowser, "%s is a %s tile, not a browser", tile.name, tile.kind)
	}
	desktop, err := d.profileStore(profile.ID).GetDesktop(tile.key.desktopID)
	if err != nil {
		return nil, err
	}
	return &browserTarget{
		desktopID: desktop.ID,
		tileID:    tile.key.tileID,
		location:  agentLocation{profileID: profile.ID, desktopID: desktop.ID},
		layout:    desktop.Tree,
	}, nil
}

func (d *Daemon) browserTargetOf(c command.Caller, named *browserTarget) (browserTarget, error) {
	if named != nil {
		return *named, nil
	}
	return d.browserTargetFor(c)
}

func (d *Daemon) openBrowser(rawURL string, c command.Caller, named *browserTarget) error {
	targetURL, err := validateBrowserURL(rawURL)
	if err != nil {
		return err
	}
	target, err := d.browserTargetOf(c, named)
	if err != nil {
		return err
	}
	alreadyOpen := target.open()
	if _, _, err := d.openAgentTile(target.location, agentTile{
		tileID:   target.tileID,
		tileKind: string(layouttree.TileKindBrowser),
		params:   targetURL,
	}, false); err != nil {
		return err
	}
	if alreadyOpen {
		d.sendBrowserNavigation(target, targetURL)
	}
	d.logf("open_browser: %s on desktop %s", targetURL, target.desktopID)
	d.awaitBrowserPage(target)
	return nil
}

func (d *Daemon) awaitBrowserPage(target browserTarget) {
	if made := d.runLocalBrowserControl(target, "get_url", "", &browserControl{}, browserPageMadeTimeout); made.err != "" {
		d.logf("open_browser: no page answered on desktop %s: %s", target.desktopID, made.err)
	}
}

type browserControl struct {
	action   string
	params   *string
	selector *string
	text     *string
	caller   command.Caller
	tile     string
	named    *browserTarget
}

func (d *Daemon) sendBrowserNavigation(target browserTarget, targetURL string) {
	if d.wsHub == nil {
		return
	}
	request := &protocol.BrowserControlRequestMessage{
		Event:     protocol.EventBrowserControlRequest,
		RequestID: fmt.Sprintf("browser-open-%d", time.Now().UnixNano()),
		DesktopID: target.desktopID,
		TileID:    target.tileID,
		Action:    "navigate",
		Text:      protocol.Ptr(targetURL),
	}
	d.sendBrowserHostRequest(d.browserHostFor(target.location.profileID), request)
}

func (target browserTarget) open() bool {
	for _, tile := range layouttree.TileLeaves(target.layout) {
		if tile.TileID == target.tileID && tile.TileKind == string(layouttree.TileKindBrowser) && tile.TileParams != "" {
			return true
		}
	}
	return false
}

func normalizeBrowserAction(action string) (string, error) {
	action = strings.ToLower(strings.TrimSpace(action))
	switch action {
	case "accept_alert", "add_cookie", "back", "clear_element", "click",
		"click_element", "delete_all_cookies", "delete_cookie", "dismiss_alert",
		"element_screenshot", "execute_async_script", "execute_script", "find_element",
		"find_element_from_element", "find_element_from_shadow", "find_elements",
		"find_elements_from_element", "find_elements_from_shadow", "forward",
		"get_active_element", "get_alert_text", "get_all_cookies", "get_cookie",
		"get_element_attribute", "get_element_computed_label", "get_element_computed_role",
		"get_element_css_value", "get_element_property", "get_element_rect",
		"get_element_shadow_root", "get_element_tag_name", "get_element_text",
		"get_source", "get_title", "get_url", "get_window_handle", "get_window_handles",
		"is_element_displayed", "is_element_enabled", "is_element_selected", "navigate",
		"perform_actions", "print_page", "release_actions", "reload", "screenshot",
		"select_option", "send_alert_text", "send_keys_to_element", "snapshot", "switch_to_frame",
		"switch_to_parent_frame", "check", "type", "wait_for":
		return action, nil
	default:
		return "", fmt.Errorf("unsupported action %q", action)
	}
}

func (d *Daemon) runBrowserControl(msg *browserControl) browserControlResult {
	action, err := normalizeBrowserAction(msg.action)
	if err != nil {
		return browserControlResult{err: err.Error()}
	}
	selector := strings.TrimSpace(protocol.Deref(msg.selector))
	if (action == "click" || action == "type") && selector == "" {
		return browserControlResult{err: action + " requires --selector"}
	}
	if action == "type" && msg.text == nil {
		return browserControlResult{err: "type requires --text"}
	}
	var params map[string]any
	if msg.params != nil {
		if err := json.Unmarshal([]byte(*msg.params), &params); err != nil {
			return browserControlResult{err: "params must be a JSON object: " + err.Error()}
		}
		if params == nil {
			return browserControlResult{err: "params must be a JSON object"}
		}
	}
	controlTimeout, err := browserControlTimeout(params)
	if err != nil {
		return browserControlResult{err: err.Error()}
	}
	if action == "navigate" {
		target := protocol.Deref(msg.text)
		if value, ok := params["url"].(string); ok {
			target = value
		}
		targetURL, err := validateBrowserURL(target)
		if err != nil {
			return browserControlResult{err: "navigate: " + err.Error()}
		}
		msg.text = protocol.Ptr(targetURL)
		if msg.params != nil {
			params["url"] = targetURL
			normalized, marshalErr := json.Marshal(params)
			if marshalErr != nil {
				return browserControlResult{err: "navigate: " + marshalErr.Error()}
			}
			msg.params = protocol.Ptr(string(normalized))
		}
	}

	target, err := d.browserTargetOf(msg.caller, msg.named)
	if err != nil {
		return browserControlResult{err: err.Error()}
	}
	if !target.open() {
		if msg.named != nil {
			return browserControlResult{err: "that browser tile shows no page yet; open one in it first"}
		}
		return browserControlResult{err: "no browser tile is open for that session"}
	}

	return d.runLocalBrowserControl(target, action, selector, msg, controlTimeout)
}

func (d *Daemon) runLocalBrowserControl(
	target browserTarget,
	action string,
	selector string,
	msg *browserControl,
	controlTimeout time.Duration,
) browserControlResult {
	host := d.browserHostFor(target.location.profileID)
	if host == nil {
		return browserControlResult{err: "no in-app browser host is connected"}
	}

	request := &protocol.BrowserControlRequestMessage{
		Event:     protocol.EventBrowserControlRequest,
		DesktopID: target.desktopID,
		TileID:    target.tileID,
		Action:    action,
		Params:    msg.params,
	}
	if selector != "" {
		request.Selector = protocol.Ptr(selector)
	}
	if msg.text != nil {
		request.Text = msg.text
	}
	result, err := d.browserControl.ask(host, controlTimeout, func(requestID string) bool {
		request.RequestID = requestID
		return d.sendBrowserHostRequest(host, request)
	}, browserControlResult{err: "in-app browser host is unavailable"}, browserControlResult{err: "timed out waiting for the in-app browser"})
	if err != nil {
		return browserControlResult{err: fmt.Sprintf("generate browser control request id: %v", err)}
	}
	return result
}

func (d *Daemon) handleBrowserControlResult(client *wsClient, msg *protocol.BrowserControlResultMessage) {
	if !client.IsBrowserHost() {
		d.sendCommandError(client, protocol.CmdBrowserControlResult, "trusted browser host required")
		return
	}
	requestID := strings.TrimSpace(msg.RequestID)
	result := browserControlResult{
		data: protocol.Deref(msg.Data),
		err:  protocol.Deref(msg.Error),
	}
	if !msg.Success && result.err == "" {
		result.err = "browser host action failed"
	}
	d.browserControl.answer(client, requestID, result)
}
