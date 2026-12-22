package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"net"
	"net/http"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/who"
)

type wsClient struct {
	conn         *websocket.Conn
	rawConn      net.Conn
	send         chan outboundMessage
	streamSlots  chan struct{}
	controlSlots chan struct{}
	controlRoom  chan struct{}
	recv         chan []byte
	gone         chan struct{}
	written      chan struct{}
	writing      atomic.Bool
	sendMu       sync.RWMutex
	sendClosed   bool
	closeCode    websocket.StatusCode
	closeReason  string
	connectedAt  time.Time

	relay                    *appRelay
	machineLink              bool
	webOrigin                string
	browserHostAuthenticated bool
	caller                   who.Actor

	pid             int
	attachedStreams map[protocol.TerminalID]ptybackend.Stream
	attachMu        sync.Mutex
	terminalOrder   terminalOrder

	chats *chatWatches

	admitted          sync.Once
	saidHello         bool
	clientKind        string
	clientVersion     string
	selectedProfileID string
	profileCtx        context.Context
	profileCancel     context.CancelFunc
	capabilities      map[string]struct{}
	identityMu        sync.RWMutex

	arrangementMu      sync.Mutex
	shownTiles         []desktopMarkdownTile
	asksView           *desktopMarkdownTile
	arrangementsHeld   int
	arrangementsMissed bool
	arrangementPrint   [sha256.Size]byte
	arrangementSeq     int64

	gardenMu   sync.Mutex
	gardenHeld *gardenHeld

	presence   clientPresence
	presenceMu sync.RWMutex
}

func (c *wsClient) HasCapability(cap string) bool {
	c.identityMu.RLock()
	defer c.identityMu.RUnlock()
	_, ok := c.capabilities[cap]
	return ok
}

func (c *wsClient) IsBrowserHost() bool {
	c.identityMu.RLock()
	defer c.identityMu.RUnlock()
	_, capable := c.capabilities[protocol.CapabilityBrowserHost]
	return c.trustedAppLocked() && capable
}

func (c *wsClient) setBrowserHostAuthenticated(authenticated bool) {
	c.identityMu.Lock()
	defer c.identityMu.Unlock()
	c.browserHostAuthenticated = authenticated
}

func (c *wsClient) relayedFrom() string {
	if c.relay == nil {
		return ""
	}
	return c.relay.machine
}

func (c *wsClient) isTrustedAppClient() bool {
	c.identityMu.RLock()
	defer c.identityMu.RUnlock()
	return c.trustedAppLocked()
}

func (c *wsClient) trustedAppLocked() bool {
	return c.browserHostAuthenticated && c.clientKind == protocol.ClientKindNativeApp && c.webOrigin == ""
}

func websocketReadLimit(client *wsClient) int64 {
	if client.isTrustedAppClient() {
		return maxTrustedAppWebSocketReadBytes
	}
	return defaultWebSocketReadBytes
}

func (c *wsClient) updateReadLimit() {
	if c.conn != nil {
		c.conn.SetReadLimit(websocketReadLimit(c))
	}
}

func (c *wsClient) hasSaidHello() bool {
	c.identityMu.RLock()
	defer c.identityMu.RUnlock()
	return c.saidHello
}

func (c *wsClient) setIdentity(kind, version string, caps []string) {
	c.identityMu.Lock()
	defer c.identityMu.Unlock()
	c.saidHello = true
	c.clientKind = kind
	c.clientVersion = version
	c.capabilities = make(map[string]struct{}, len(caps))
	for _, cap := range caps {
		c.capabilities[cap] = struct{}{}
	}
}

func (c *wsClient) setProcessID(pid int) {
	c.identityMu.Lock()
	defer c.identityMu.Unlock()
	c.pid = pid
}

func (c *wsClient) processID() int {
	c.identityMu.RLock()
	defer c.identityMu.RUnlock()
	return c.pid
}

func (c *wsClient) isNativeApp() bool {
	c.identityMu.RLock()
	defer c.identityMu.RUnlock()
	return c.clientKind == protocol.ClientKindNativeApp
}

func (c *wsClient) attachedTerminals() []protocol.TerminalID {
	c.attachMu.Lock()
	defer c.attachMu.Unlock()
	return slices.Collect(maps.Keys(c.attachedStreams))
}

func (c *wsClient) owed() int {
	n := len(c.send)
	if c.writing.Load() {
		n++
	}
	return n
}

func (c *wsClient) closeSendChannel() {
	c.closeSendChannelWithStatus(websocket.StatusNormalClosure, "")
}

func (c *wsClient) closeSendChannelWithStatus(code websocket.StatusCode, reason string) bool {
	c.sendMu.Lock()
	defer c.sendMu.Unlock()
	if c.closeCode == 0 {
		c.closeCode = code
		c.closeReason = reason
	}
	if c.sendClosed {
		return false
	}
	c.sendClosed = true
	close(c.send)
	return true
}

func (c *wsClient) closeStatus() (websocket.StatusCode, string) {
	c.sendMu.RLock()
	defer c.sendMu.RUnlock()
	if c.closeCode == 0 {
		return websocket.StatusNormalClosure, ""
	}
	return c.closeCode, c.closeReason
}

func (c *wsClient) lane(message outboundMessage) chan struct{} {
	if message.stream {
		return c.streamSlots
	}
	return c.controlSlots
}

func (c *wsClient) take(message outboundMessage) {
	slots := c.lane(message)
	if slots == nil {
		return
	}
	<-slots
	if slots == c.controlSlots && len(slots) <= commandControlBacklog {
		select {
		case c.controlRoom <- struct{}{}:
		default:
		}
	}
}

func (c *wsClient) awaitControlRoom() {
	for len(c.controlSlots) > commandControlBacklog {
		select {
		case <-c.controlRoom:
		case <-c.written:
			return
		}
	}
}

func (c *wsClient) offer(message outboundMessage) (queued, full bool) {
	slots := c.lane(message)
	if slots != nil {
		select {
		case slots <- struct{}{}:
		default:
			return false, !c.sendChannelClosed()
		}
	}
	return c.push(message, slots)
}

func (c *wsClient) sendStream(message outboundMessage, wait time.Duration) bool {
	message.stream = true
	if c.streamSlots != nil {
		timer := time.NewTimer(wait)
		defer timer.Stop()
		select {
		case c.streamSlots <- struct{}{}:
		case <-timer.C:
			return false
		}
	}
	queued, _ := c.push(message, c.streamSlots)
	return queued
}

func (c *wsClient) push(message outboundMessage, slots chan struct{}) (queued, full bool) {
	c.sendMu.RLock()
	defer c.sendMu.RUnlock()
	if !c.sendClosed {
		select {
		case c.send <- message:
			return true, false
		default:
			full = true
		}
	}
	if slots != nil {
		<-slots
	}
	return false, full
}

type messageKind int

const (
	messageKindText messageKind = iota
	messageKindBinary
)

type outboundMessage struct {
	kind    messageKind
	payload []byte
	stream  bool
}

type wsHub struct {
	clients     map[*wsClient]bool
	connections map[*wsClient]struct{}
	mu          sync.RWMutex
	stopped     bool
	logf        func(format string, args ...interface{})
}

const (
	streamQueueSlots                = 256
	controlQueueSlots               = 256
	slowClientCloseReason           = "client too slow"
	maxPTYDimValue                  = 65535
	maxPTYPixelValue                = 65535
	defaultWebSocketReadBytes       = protocol.MaxSocketFrameBytes
	maxTrustedAppWebSocketReadBytes = protocol.MaxTrustedAppWebSocketReadBytes
	ptyOutputSendWait               = 1 * time.Second
)

// client_hello, the command that queues the most, queues 2 control messages (2026-11-29).
const commandControlBacklog = controlQueueSlots / 2

func newWSHub() *wsHub {
	return &wsHub{
		clients:     make(map[*wsClient]bool),
		connections: make(map[*wsClient]struct{}),
		logf:        func(format string, args ...interface{}) {},
	}
}

func previewBinaryForLog(data []byte) string {
	if len(data) == 0 {
		return ""
	}
	const maxPreview = 32
	preview := string(data)
	if len(preview) > maxPreview {
		preview = preview[:maxPreview]
	}
	preview = strings.ReplaceAll(preview, "\n", "\\n")
	preview = strings.ReplaceAll(preview, "\r", "\\r")
	preview = strings.ReplaceAll(preview, "\t", "\\t")
	return preview
}

func (h *wsHub) closeAll() {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.stopped = true
	for client := range h.connections {
		delete(h.connections, client)
		delete(h.clients, client)
		client.closeSendChannel()
		if client.conn != nil {
			client.abortTransport()
		}
	}
}

func (h *wsHub) track(client *wsClient) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.stopped {
		return false
	}
	h.connections[client] = struct{}{}
	return true
}

func (h *wsHub) add(client *wsClient) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.stopped {
		return false
	}
	h.connections[client] = struct{}{}
	h.clients[client] = true
	return true
}

func (h *wsHub) remove(client *wsClient) {
	h.mu.Lock()
	delete(h.connections, client)
	delete(h.clients, client)
	client.closeSendChannel()
	h.mu.Unlock()
}

func (h *wsHub) hasClients() bool {
	if h == nil {
		return false
	}
	h.mu.RLock()
	n := len(h.clients)
	h.mu.RUnlock()
	return n > 0
}

func (h *wsHub) PublishGlobal(message any) {
	if !h.hasClients() {
		return
	}
	data, err := json.Marshal(message)
	if err != nil {
		h.logf("WebSocket broadcast marshal error: %v", err)
		return
	}
	outbound := outboundMessage{kind: messageKindText, payload: data}
	h.mu.Lock()
	defer h.mu.Unlock()
	for client := range h.clients {
		if _, evicted := h.deliver(client, outbound); evicted {
			delete(h.clients, client)
		}
	}
}

func (h *wsHub) PublishToProfile(profileID string, message any) {
	if profileID == "" {
		return
	}
	h.PublishToMatching(func(client *wsClient) bool {
		return !client.machineLink && client.selectedProfile() == profileID
	}, message)
}

func (h *wsHub) PublishToMatching(match func(*wsClient) bool, message any) {
	if h == nil || match == nil || !h.hasClients() {
		return
	}
	var targets []*wsClient
	h.ForEachClient(func(client *wsClient) {
		if match(client) {
			targets = append(targets, client)
		}
	})
	if len(targets) == 0 {
		return
	}
	data, err := json.Marshal(message)
	if err != nil {
		h.logf("WebSocket broadcast marshal error: %v", err)
		return
	}
	outbound := outboundMessage{kind: messageKindText, payload: data}
	for _, client := range targets {
		if _, evicted := h.deliver(client, outbound); evicted {
			h.forget(client)
		}
	}
}

func (h *wsHub) PublishPerProfile(build func(profileID string) (any, bool)) {
	if h == nil || build == nil || !h.hasClients() {
		return
	}
	h.PublishPerScope(func(client *wsClient) string {
		if client.machineLink {
			return ""
		}
		return client.selectedProfile()
	}, build)
}

func (h *wsHub) PublishPerScope(scope func(*wsClient) string, build func(scope string) (any, bool)) {
	if h == nil || scope == nil || build == nil || !h.hasClients() {
		return
	}
	type cachedPayload struct {
		data []byte
		send bool
	}
	cache := map[string]cachedPayload{}
	h.ForEachClient(func(client *wsClient) {
		key := scope(client)
		if key == "" {
			return
		}
		entry, ok := cache[key]
		if !ok {
			msg, want := build(key)
			if want && msg != nil {
				data, err := json.Marshal(msg)
				if err != nil {
					h.logf("WebSocket scoped broadcast marshal error: %v", err)
				} else {
					entry = cachedPayload{data: data, send: true}
				}
			}
			cache[key] = entry
		}
		if !entry.send {
			return
		}
		if _, evicted := h.deliver(client, outboundMessage{kind: messageKindText, payload: entry.data}); evicted {
			h.forget(client)
		}
	})
}

func (h *wsHub) SendArrangementToMatchingClients(data []byte, match func(*wsClient) bool, delivery *arrangementDelivery) (shownChanged bool) {
	var targets []*wsClient
	h.ForEachClient(func(client *wsClient) {
		if match(client) {
			targets = append(targets, client)
		}
	})
	for _, client := range targets {
		outcome := h.deliverArrangement(client, outboundMessage{kind: messageKindText, payload: data}, delivery)
		if outcome.evicted {
			h.forget(client)
		}
		shownChanged = shownChanged || outcome.shownChanged
	}
	return shownChanged
}

func (h *wsHub) forget(client *wsClient) {
	h.mu.Lock()
	delete(h.clients, client)
	h.mu.Unlock()
}

func (h *wsHub) deliver(client *wsClient, message outboundMessage) (queued, evicted bool) {
	queued, full := client.offer(message)
	if !full || client.conn == nil {
		return queued, false
	}
	h.logf("WebSocket client stopped draining its %d queued messages, disconnecting", len(client.send))
	h.evict(client, slowClientCloseReason)
	return false, true
}

func (h *wsHub) ForEachClient(fn func(*wsClient)) {
	if h == nil || fn == nil {
		return
	}
	h.mu.RLock()
	if len(h.clients) == 0 {
		h.mu.RUnlock()
		return
	}
	clients := make([]*wsClient, 0, len(h.clients))
	for client := range h.clients {
		clients = append(clients, client)
	}
	h.mu.RUnlock()
	for _, client := range clients {
		fn(client)
	}
}

func (h *wsHub) AnyClientMatches(match func(*wsClient) bool) bool {
	if h == nil || match == nil {
		return false
	}
	h.mu.RLock()
	defer h.mu.RUnlock()
	for client := range h.clients {
		if match(client) {
			return true
		}
	}
	return false
}

func (h *wsHub) NewestClientMatching(match func(*wsClient) bool) *wsClient {
	if match == nil {
		return nil
	}
	h.mu.RLock()
	defer h.mu.RUnlock()
	var newest *wsClient
	for client := range h.clients {
		if !match(client) {
			continue
		}
		if newest == nil || client.connectedAt.After(newest.connectedAt) {
			newest = client
		}
	}
	return newest
}

func (h *wsHub) ClientCount() int {
	h.mu.RLock()
	defer h.mu.RUnlock()
	return len(h.clients)
}

func (d *Daemon) refuseRebindableHosts(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !isUnrebindableHost(r.Host) {
			d.logf("HTTP request refused: Host %q is neither a localhost name nor an IP address", r.Host)
			http.Error(w, fmt.Sprintf("Host %q refused: attn answers only requests addressed to localhost or an IP address, such as 127.0.0.1:%s", r.Host, config.WSPort()), http.StatusForbidden)
			return
		}
		next.ServeHTTP(w, r)
	})
}

func isUnrebindableHost(hostport string) bool {
	host := strings.TrimSuffix(strings.TrimPrefix(normalizeWSHost(hostport), "["), "]")
	return host == "localhost" || strings.HasSuffix(host, ".localhost") || net.ParseIP(host) != nil
}

var localOriginPatterns = []string{
	"localhost",
	"localhost:*",
	"127.0.0.1",
	"127.0.0.1:*",
}

func normalizeWSHost(value string) string {
	trimmed := strings.TrimSpace(strings.ToLower(value))
	if trimmed == "" {
		return ""
	}
	if host, _, err := net.SplitHostPort(trimmed); err == nil {
		return host
	}
	return trimmed
}

func (d *Daemon) handleWS(w http.ResponseWriter, r *http.Request) {
	defer d.clock.Receipt(stepclock.AppDropped(r.RemoteAddr))
	relay := appRelayFrom(r.Context())
	machineLink := r.URL.Path == machineWSPath
	if relay == nil && !machineLink && d.dialsHome() {
		d.relayAppToHome(w, r)
		return
	}
	origin := r.Header.Get("Origin")
	conn, err := websocket.Accept(w, r, &websocket.AcceptOptions{
		OriginPatterns: localOriginPatterns,
	})
	if err != nil {
		d.logf("WebSocket accept error: %v", err)
		return
	}
	conn.SetReadLimit(defaultWebSocketReadBytes)

	profileCtx, profileCancel := context.WithCancel(d.daemonContext())
	client := &wsClient{
		conn:            conn,
		rawConn:         rawConnFrom(r.Context()),
		send:            make(chan outboundMessage, streamQueueSlots+controlQueueSlots),
		streamSlots:     make(chan struct{}, streamQueueSlots),
		controlSlots:    make(chan struct{}, controlQueueSlots),
		controlRoom:     make(chan struct{}, 1),
		recv:            make(chan []byte, 256),
		gone:            make(chan struct{}),
		written:         make(chan struct{}),
		connectedAt:     time.Now(),
		relay:           relay,
		machineLink:     machineLink,
		webOrigin:       origin,
		caller:          appCaller(),
		attachedStreams: make(map[protocol.TerminalID]ptybackend.Stream),
		profileCtx:      profileCtx,
		profileCancel:   profileCancel,
	}
	client.chats = d.desktopChatWatches(client)
	release, held := d.life.Hold("handleWS")
	if !held {
		client.abortTransport()
		return
	}
	defer release()
	if !d.wsHub.track(client) {
		client.abortTransport()
		return
	}

	d.logf("WebSocket connection accepted, awaiting client_hello")

	d.life.Go("wsPingLoop", func() { d.wsPingLoop(client, client.gone) })
	d.life.Go("wsWritePump", func() { d.wsWritePump(client) })
	pumped := make(chan struct{})
	if !d.life.Go("wsMsgPump", func() {
		defer close(pumped)
		d.wsMsgPump(client)
	}) {
		close(pumped)
	}
	d.wsReadPump(client)

	close(client.gone)
	d.endPhonePairingCodesHeldBy(client)
	<-pumped
}

func (d *Daemon) sendInitialState(client *wsClient, stages *commandStages) {
	selected := client.selectedProfile()
	machineWide := client.machineLink || d.enrollmentStatus().IsOutpost()
	state := d.currentStateProjection(selected, machineWide)
	outposts := d.outpostsUpdatedMessage()
	event := &protocol.InitialStateMessage{
		TerminalBindings:       d.terminalBindingsSnapshot(selected).TerminalBindings,
		Event:                  protocol.EventInitialState,
		ProtocolVersion:        protocol.Ptr(protocol.ProtocolVersion),
		SourceFingerprint:      protocol.Ptr(buildinfo.SourceFingerprint),
		HomeBuild:              protocol.Ptr(d.bridgeIdentity().Build.String()),
		DaemonInstanceID:       protocol.Ptr(d.daemonInstanceID),
		Sessions:               state.Sessions,
		Prs:                    state.Prs,
		Repos:                  state.Repos,
		Authors:                state.Authors,
		GithubHosts:            state.GithubHosts,
		GithubPollingOffReason: gitHubPollingOffReasonField(),
		Settings:               d.settingsSnapshot(selected),
		Warnings:               d.getWarnings(),
		Crew:                   state.Crew,
		Bots:                   d.botsFor(selected),
		Asks:                   d.asksSnapshot(selected, d.asks()).Asks,
		Vents:                  d.ventsSnapshot(selected).Vents,
		Outposts:               outposts.Outposts,
		HomeName:               outposts.HomeName,
		HomeGroups:             outposts.HomeGroups,
		UpdateRun:              d.latestUpdateRunForApp(),
	}
	for _, snap := range d.profileSnapshots {
		snap.Initial(selected, event)
	}
	catalog := d.harnessCatalogMessage()
	pausepoint.At(pausepoint.DaemonInitialStateBuilt)
	stages.finish("build_initial_state")
	d.sendInitialArrangement(client, event, stages)
	d.sendModuleSources(client)
	d.sendToClient(client, catalog)
	if current := d.harnessCatalogMessage(); !wireEqual(catalog, current) {
		d.sendToClient(client, current)
	}
	if !slices.Equal(state.GithubHosts, d.gitHubHosts()) {
		d.sendToClient(client, d.gitHubHostsUpdatedMessage())
	}
	d.nudgeDesktopTileContent()

	d.life.Go("fetchPRDetailsOnConnect", d.fetchPRDetailsOnConnect)
}

const defaultWSWriteTimeout = 10 * time.Second

func (d *Daemon) wsWriteTimeoutDuration() time.Duration {
	if d.wsWriteTimeout > 0 {
		return d.wsWriteTimeout
	}
	return harnessDuration("ATTN_HARNESS_WS_WRITE_TIMEOUT", defaultWSWriteTimeout)
}

func (d *Daemon) wsWritePump(client *wsClient) {
	writeTimeout := d.wsWriteTimeoutDuration()
	stalled := false
	defer func() {
		code, reason := client.closeStatus()
		if stalled {
			code, reason = websocket.StatusPolicyViolation, slowClientCloseReason
		}
		client.conn.Close(code, reason)
		close(client.written)
	}()

	for message := range client.send {
		client.take(message)
		ctx, cancel := context.WithTimeout(context.Background(), writeTimeout)
		wsType := websocket.MessageText
		if message.kind != messageKindText {
			wsType = websocket.MessageBinary
		}
		client.writing.Store(true)
		err := client.conn.Write(ctx, wsType, message.payload)
		client.writing.Store(false)
		deadlineExpired := ctx.Err() == context.DeadlineExceeded
		cancel()
		if err != nil {
			stalled = deadlineExpired
			if stalled {
				d.logf("WebSocket client took longer than %s to accept a message, giving up on it", writeTimeout)
			}
			return
		}
	}
}

func (d *Daemon) sendOutbound(client *wsClient, message outboundMessage) bool {
	if d.wsHub == nil {
		queued, _ := client.offer(message)
		return queued
	}
	queued, evicted := d.wsHub.deliver(client, message)
	if evicted {
		d.wsHub.forget(client)
	}
	return queued
}

func (d *Daemon) sendStream(client *wsClient, message outboundMessage) bool {
	return client.sendStream(message, ptyOutputSendWait)
}

func (d *Daemon) wsMsgPump(client *wsClient) {
	for data := range client.recv {
		if client.sendChannelClosed() && !isAppResultFrame(data) {
			continue
		}
		arrived := time.Now()
		client.awaitControlRoom()
		started := time.Now()
		stages := d.handleClientMessage(client, data)
		d.logHeldCommand(client, data, started, started.Sub(arrived), time.Since(started), stages)
	}

	d.releasePtySizes(client)
	d.forgetScriptReports(client)
	d.browserControl.failFor(client, browserControlResult{err: "the in-app browser host disconnected"})
	d.calloutRequests.failFor(client, calloutReply{err: fmt.Errorf("the attn app disconnected")})
	d.appPerformanceRequests.failFor(client, nil)
	d.viewTileRequests.failFor(client, viewTileAppGone)
	d.logf("WebSocket message pump exited")
}

// A request from a Mac app through its relaying daemon makes a round trip in at most 503 ms
// when healthy (seed s-mbmrx0); a command held twice that is one the person sees hang.
const heldCommandTripwire = time.Second

type commandStage struct {
	name string
	end  time.Time
}

type commandStages []commandStage

func (stages *commandStages) finish(name string) {
	if stages != nil {
		*stages = append(*stages, commandStage{name: name, end: time.Now()})
	}
}

func (d *Daemon) logHeldCommand(client *wsClient, data []byte, started time.Time, waited, ran time.Duration, stages commandStages) {
	if waited < heldCommandTripwire && ran < heldCommandTripwire {
		return
	}
	var peek struct {
		Cmd string `json:"cmd"`
	}
	_ = json.Unmarshal(data, &peek)
	var detail strings.Builder
	for _, stage := range stages {
		fmt.Fprintf(&detail, " %s=%s", stage.name, stage.end.Sub(started).Round(time.Millisecond))
		started = stage.end
	}
	d.logf("WebSocket command %s held: waited %s for room among the client's answers (%d of %d unsent), ran %s, %d commands queued behind it%s",
		peek.Cmd, waited.Round(time.Millisecond), len(client.controlSlots), controlQueueSlots, ran.Round(time.Millisecond), len(client.recv), detail.String())
}

func isAppResultFrame(data []byte) bool {
	var peek struct {
		Cmd string `json:"cmd"`
	}
	return json.Unmarshal(data, &peek) == nil && (peek.Cmd == protocol.CmdBrowserControlResult || peek.Cmd == protocol.CmdCalloutResult || peek.Cmd == protocol.CmdAppPerformanceResult || peek.Cmd == protocol.CmdViewTileResult)
}

func (c *wsClient) sendChannelClosed() bool {
	c.sendMu.RLock()
	defer c.sendMu.RUnlock()
	return c.sendClosed
}

const (
	defaultWSPingInterval = 30 * time.Second
	defaultWSPingTimeout  = 10 * time.Second
)

func (d *Daemon) wsPingIntervalDuration() time.Duration {
	if d.wsPingInterval > 0 {
		return d.wsPingInterval
	}
	return defaultWSPingInterval
}

func (d *Daemon) wsPingTimeoutDuration() time.Duration {
	if d.wsPingTimeout > 0 {
		return d.wsPingTimeout
	}
	return defaultWSPingTimeout
}

func (d *Daemon) wsPingLoop(client *wsClient, done <-chan struct{}) {
	pingTimeout := d.wsPingTimeoutDuration()
	ticker := time.NewTicker(d.wsPingIntervalDuration())
	defer ticker.Stop()

	for {
		select {
		case <-done:
			return
		case <-ticker.C:
			ctx, cancel := context.WithTimeout(context.Background(), pingTimeout)
			err := client.conn.Ping(ctx)
			cancel()
			if err != nil {
				d.logf("WebSocket ping failed: %v", err)
				if owed := client.owed(); owed > 0 {
					d.logf("WebSocket client stopped answering with %d messages still owed to it", owed)
				}
				client.hangUp(websocket.StatusGoingAway, "ping timeout", evictionCloseGrace)
				return
			}
		}
	}
}

func (d *Daemon) wsReadPump(client *wsClient) {
	defer func() {
		client.cancelProfileContext()
		d.dropPendingInitialState(client)
		d.dropFsWatchClient(client)
		d.dropLiveDocClient(client)
		d.dropBlockDocClient(client)
		d.detachAllSessions(client)
		client.chats.leave()
		close(client.recv)
		d.presenceDeparted(client)
		d.wsHub.remove(client)
		d.nudgeDesktopTileContent()
		client.conn.Close(websocket.StatusNormalClosure, "")
		d.logf("WebSocket client disconnected (%d remaining)", d.wsHub.ClientCount())
	}()

	for {
		_, data, err := client.conn.Read(context.Background())
		if err != nil {
			d.logf("WebSocket read error: %v", err)
			return
		}

		client.recv <- data
	}
}

func (d *Daemon) handleClientMessage(client *wsClient, data []byte) (stages commandStages) {
	cmd, msg, err := protocol.ParseMessage(data)
	if err != nil {
		var peek struct {
			Cmd string `json:"cmd"`
		}
		_ = json.Unmarshal(data, &peek)
		d.logf("WebSocket parse error for cmd=%s: %v", peek.Cmd, err)
		d.sendCommandError(client, peek.Cmd, err.Error())
		return
	}
	if d.shouldLogWSCommand(cmd) {
		d.logf("WebSocket parsed cmd: %s", cmd)
	}
	if cmd != protocol.CmdClientHello && !client.hasSaidHello() {
		errMsg := "client must send client_hello first"
		d.logf("rejecting websocket command %s: %s", cmd, errMsg)
		d.sendCommandError(client, cmd, errMsg)
		if client.conn != nil {
			_ = client.conn.Close(websocket.StatusPolicyViolation, errMsg)
		}
		return
	}
	if client.machineLink {
		if err := machineLinkRefusal(cmd, msg); err != nil {
			d.sendCommandError(client, cmd, err.Error())
			return
		}
	}
	if d.isRecovering() && d.blocksDuringRecovery(cmd) {
		d.sendCommandError(client, cmd, "daemon_recovering")
		if unregister, ok := msg.(*protocol.UnregisterMessage); ok {
			d.answerSessionClose(client, unregister.ID, errors.New("daemon_recovering"))
		}
		return
	}
	if err := d.authorizeWSCommand(client, cmd, msg); err != nil {
		d.sendWSProfileRefusal(client, cmd, msg, err)
		return
	}
	if err := d.scopeGardenRequest(cmd, msg, client.selectedProfile()); err != nil {
		d.sendGardenScopeError(client, cmd, msg, err)
		return
	}

	switch cmd {
	case protocol.CmdProfileCreate:
		d.handleProfileCreate(client, msg.(*protocol.ProfileCreateMessage))
	case protocol.CmdProfileRename:
		d.handleProfileRename(client, msg.(*protocol.ProfileRenameMessage))
	case protocol.CmdProfileDelete:
		d.handleProfileDelete(client, msg.(*protocol.ProfileDeleteMessage))
	case protocol.CmdProfileSelect:
		d.handleProfileSelect(client, msg.(*protocol.ProfileSelectMessage))
	case protocol.CmdLaunchDesktopGet:
		d.handleLaunchDesktopGet(client, msg.(*protocol.LaunchDesktopGetMessage))
	case protocol.CmdLaunchDesktopSet:
		d.handleLaunchDesktopSet(client, msg.(*protocol.LaunchDesktopSetMessage))
	case protocol.CmdDesktopCreate:
		d.handleDesktopCreate(client, msg.(*protocol.DesktopCreateMessage))
	case protocol.CmdDesktopClose:
		d.handleDesktopClose(client, msg.(*protocol.DesktopCloseMessage))
	case protocol.CmdDesktopRename:
		d.handleDesktopRename(client, msg.(*protocol.DesktopRenameMessage))
	case protocol.CmdDesktopSetOrder:
		d.handleDesktopSetOrder(client, msg.(*protocol.DesktopSetOrderMessage))
	case protocol.CmdDesktopResetHome:
		d.handleDesktopResetHome(client, msg.(*protocol.DesktopResetHomeMessage))
	case protocol.CmdDesktopReorder:
		d.handleDesktopReorder(client, msg.(*protocol.DesktopReorderMessage))
	case protocol.CmdDesktopSetCurrent:
		d.handleDesktopSetCurrent(client, msg.(*protocol.DesktopSetCurrentMessage))
	case protocol.CmdDesktopSetActivePane:
		d.handleDesktopSetActivePane(client, msg.(*protocol.DesktopSetActivePaneMessage))
	case protocol.CmdDesktopShowSession:
		d.handleDesktopShowSession(client, msg.(*protocol.DesktopShowSessionMessage))
	case protocol.CmdDesktopShowLeaf:
		d.handleDesktopShowLeaf(client, msg.(*protocol.DesktopShowLeafMessage))
	case protocol.CmdForkOfferOpen:
		d.handleForkOfferOpen(client, msg.(*protocol.ForkOfferOpenMessage))
	case protocol.CmdForkOfferDismiss:
		d.handleForkOfferDismiss(msg.(*protocol.ForkOfferDismissMessage))
	case protocol.CmdDesktopMoveLeaf:
		d.handleDesktopMoveLeaf(client, msg.(*protocol.DesktopMoveLeafMessage))
	case protocol.CmdDesktopRemoveLeaf:
		d.handleDesktopRemoveLeaf(client, msg.(*protocol.DesktopRemoveLeafMessage))
	case protocol.CmdDesktopCloseTile:
		d.handleDesktopCloseTile(client, msg.(*protocol.DesktopCloseTileMessage))
	case protocol.CmdDesktopSetSplitRatio:
		d.handleDesktopSetSplitRatio(client, msg.(*protocol.DesktopSetSplitRatioMessage))
	case protocol.CmdDesktopMoveInStack:
		d.handleDesktopMoveInStack(client, msg.(*protocol.DesktopMoveInStackMessage))
	case protocol.CmdDesktopSetAccordion:
		d.handleDesktopSetAccordion(client, msg.(*protocol.DesktopSetAccordionMessage))
	case protocol.CmdDesktopSetWantedCols:
		d.handleDesktopSetWantedCols(client, msg.(*protocol.DesktopSetWantedColsMessage))
	case protocol.CmdDesktopSetNarrowestCols:
		d.handleDesktopSetNarrowestCols(client, msg.(*protocol.DesktopSetNarrowestColsMessage))
	case protocol.CmdDesktopPopOutLeaf:
		d.handleDesktopPopOutLeaf(client, msg.(*protocol.DesktopPopOutLeafMessage))
	case protocol.CmdDesktopBringBackLeaf:
		d.handleDesktopBringBackLeaf(client, msg.(*protocol.DesktopBringBackLeafMessage))
	case protocol.CmdDesktopDockTile:
		d.handleDesktopDockTile(client, msg.(*protocol.DesktopDockTileMessage))
	case protocol.CmdDesktopUpdateTile:
		d.handleDesktopUpdateTile(client, msg.(*protocol.DesktopUpdateTileMessage))
	case protocol.CmdViewStart:
		d.handleViewStart(client, msg.(*protocol.ViewStartMessage))
	case protocol.CmdViewRun:
		d.handleViewRun(client, msg.(*protocol.ViewRunMessage))
	case protocol.CmdClientHello:
		return d.handleClientHello(client, msg.(*protocol.ClientHelloMessage))
	case protocol.CmdDelegate:
		request := msg.(*protocol.DelegateMessage)
		profile, err := d.resolveGardenProfile(protocol.Deref(request.SourceSessionID), protocol.Deref(request.ProfileID), client.selectedProfile())
		if err == nil && profile.ID != client.selectedProfile() {
			selected, readErr := d.store.GetProfile(client.selectedProfile())
			if readErr != nil {
				err = readErr
			} else {
				err = fmt.Errorf("source session belongs to profile %q; app belongs to profile %q", profile.Name, selected.Name)
			}
		}
		if err != nil {
			d.sendToClient(client, protocol.DelegateResultMessage{Event: protocol.EventDelegateResult, RequestID: protocol.Ptr(request.RequestID), Error: protocol.Ptr(err.Error())})
			break
		}
		request.ProfileID = protocol.Ptr(profile.ID)
		d.life.Go("handleDelegateWS", func() { d.handleDelegateWS(client, request) })
	case protocol.CmdHarnessLogo:
		d.handleHarnessLogo(client, msg.(*protocol.HarnessLogoMessage))
	case protocol.CmdHarnessModels:
		d.life.Go("handleHarnessModels", func() { d.handleHarnessModels(client, msg.(*protocol.HarnessModelsMessage)) })
	case protocol.CmdMachinesRead:
		d.life.Go("handleMachinesRead", func() { d.handleMachinesRead(client, msg.(*protocol.MachinesReadMessage)) })
	case protocol.CmdRepositoryResolve:
		d.life.Go("handleRepositoryResolve", func() { d.handleRepositoryResolve(client, msg.(*protocol.RepositoryResolveMessage)) })
	case protocol.CmdRepositoriesRead:
		d.life.Go("handleRepositoriesRead", func() { d.handleRepositoriesRead(client, msg.(*protocol.RepositoriesReadMessage)) })
	case protocol.CmdRepositoryPin:
		d.handleRepositoryPin(client, msg.(*protocol.RepositoryPinMessage))
	case protocol.CmdRepositoryDefaultClone:
		d.handleRepositoryDefaultClone(client, msg.(*protocol.RepositoryDefaultCloneMessage))
	case protocol.CmdSetSessionRouting:
		d.handleSetSessionRouting(client, msg.(*protocol.SetSessionRoutingMessage))
	case protocol.CmdSetMachineGroups:
		d.handleSetMachineGroups(client, msg.(*protocol.SetMachineGroupsMessage))
	case protocol.CmdMachineProcesses:
		d.life.Go("handleMachineProcesses", func() { d.handleMachineProcesses(client, msg.(*protocol.MachineProcessesMessage)) })
	case protocol.CmdMachineSignal:
		d.life.Go("handleMachineSignal", func() { d.handleMachineSignal(client, msg.(*protocol.MachineSignalMessage)) })
	case protocol.CmdDelegationPreferencesGet:
		d.handleDelegationPreferencesGet(client, msg.(*protocol.DelegationPreferencesGetMessage))
	case protocol.CmdDelegationPreferencesSave:
		d.handleDelegationPreferencesSave(client, msg.(*protocol.DelegationPreferencesSaveMessage))
	case protocol.CmdDelegateStatus:
		d.life.Go("handleDelegateStatusWS", func() { d.handleDelegateStatusWS(client, msg.(*protocol.DelegateStatusMessage)) })
	case protocol.CmdNotebookBacklinks:
		nbBack := msg.(*protocol.NotebookBacklinksMessage)
		d.life.Go("sendNotebookBacklinksWSResult", func() { d.sendNotebookBacklinksWSResult(client, protocol.Deref(nbBack.RequestID), nbBack.Path) })
	case protocol.CmdTaskList:
		nbTaskList := msg.(*protocol.TaskListMessage)
		d.life.Go("sendTaskListWSResult", func() { d.sendTaskListWSResult(client, protocol.Deref(nbTaskList.RequestID)) })
	case protocol.CmdTaskRetry:
		nbTaskRetry := msg.(*protocol.TaskRetryMessage)
		d.life.Go("sendTaskRetryWSResult", func() { d.sendTaskRetryWSResult(client, protocol.Deref(nbTaskRetry.RequestID), nbTaskRetry.TaskID) })
	case protocol.CmdSessionList:
		d.life.Go("sendSessionListWSResult", func() { d.sendSessionListWSResult(client, msg.(*protocol.SessionListMessage)) })
	case protocol.CmdSessionShow:
		d.life.Go("sendSessionShowWSResult", func() { d.sendSessionShowWSResult(client, msg.(*protocol.SessionShowMessage)) })
	case protocol.CmdResolveSessions:
		d.life.Go("sendResolveSessionsWSResult", func() { d.sendResolveSessionsWSResult(client, msg.(*protocol.ResolveSessionsMessage)) })
	case protocol.CmdTerminalReadText:
		d.life.Go("sendTerminalReadTextWSResult", func() { d.sendTerminalReadTextWSResult(client, msg.(*protocol.TerminalReadTextMessage)) })
	case protocol.CmdSessionReopen:
		d.life.Go("sendSessionReopenWSResult", func() { d.sendSessionReopenWSResult(client, msg.(*protocol.SessionReopenMessage)) })
	case protocol.CmdNotificationList:
		notifList := msg.(*protocol.NotificationListMessage)
		d.life.Go("sendNotificationListWSResult", func() { d.sendNotificationListWSResult(client, protocol.Deref(notifList.RequestID)) })
	case protocol.CmdListAnalyticsRecords:
		d.life.Go("sendAnalyticsRecordsWSResult", func() { d.sendAnalyticsRecordsWSResult(client, msg.(*protocol.ListAnalyticsRecordsMessage)) })
	case protocol.CmdGetAnalyticsStatus:
		d.life.Go("sendAnalyticsStatusWSResult", func() { d.sendAnalyticsStatusWSResult(client, msg.(*protocol.GetAnalyticsStatusMessage)) })
	case protocol.CmdClearAnalyticsRecords:
		d.life.Go("sendClearAnalyticsRecordsWSResult", func() { d.sendClearAnalyticsRecordsWSResult(client, msg.(*protocol.ClearAnalyticsRecordsMessage)) })
	case protocol.CmdForgetAnalyticsInstall:
		d.life.Go("handleForgetAnalyticsInstall", func() { d.handleForgetAnalyticsInstall(client, msg.(*protocol.ForgetAnalyticsInstallMessage)) })
	case protocol.CmdSetVentSend:
		d.life.Go("handleSetVentSend", func() { d.handleSetVentSend(client, msg.(*protocol.SetVentSendMessage)) })
	case protocol.CmdSendersGet:
		d.life.Go("sendSendersSnapshot", func() { d.sendToClient(client, d.sendersSnapshot(client.selectedProfile())) })
	case protocol.CmdSenderPairDecide:
		d.life.Go("handleSenderPairDecide", func() { d.handleSenderPairDecide(client, msg.(*protocol.SenderPairDecideMessage)) })
	case protocol.CmdSenderUnpair:
		d.life.Go("handleSenderUnpairWS", func() { d.handleSenderUnpairWS(client, msg.(*protocol.SenderUnpairMessage)) })
	case protocol.CmdPhonesGet:
		d.life.Go("handlePhonesGet", func() { d.handlePhonesGet(client) })
	case protocol.CmdPhonePairBegin:
		d.life.Go("handlePhonePairBegin", func() { d.handlePhonePairBegin(client, msg.(*protocol.PhonePairBeginMessage)) })
	case protocol.CmdPhonePairCancel:
		d.life.Go("handlePhonePairCancel", func() { d.handlePhonePairCancel(client, msg.(*protocol.PhonePairCancelMessage)) })
	case protocol.CmdPhonePairingRevoke:
		d.life.Go("handlePhonePairingRevoke", func() { d.handlePhonePairingRevoke(client, msg.(*protocol.PhonePairingRevokeMessage)) })
	case protocol.CmdPhonePairingPushPrefsSet:
		d.life.Go("handlePhonePairingPushPrefsSet", func() { d.handlePhonePairingPushPrefsSet(client, msg.(*protocol.PhonePairingPushPrefsSetMessage)) })
	case protocol.CmdSessionPushBellSet:
		d.life.Go("handleSessionPushBellSet", func() { d.handleSessionPushBellSet(client, msg.(*protocol.SessionPushBellSetMessage)) })
	case protocol.CmdSessionPushBellClear:
		d.life.Go("handleSessionPushBellClear", func() { d.handleSessionPushBellClear(client, msg.(*protocol.SessionPushBellClearMessage)) })
	case protocol.CmdSetVentKind:
		d.life.Go("handleSetVentKind", func() { d.handleSetVentKind(client, msg.(*protocol.SetVentKindMessage)) })
	case protocol.CmdNotificationMarkRead:
		notifMark := msg.(*protocol.NotificationMarkReadMessage)
		d.life.Go("sendNotificationMarkReadWSResult", func() {
			d.sendNotificationMarkReadWSResult(client, protocol.Deref(notifMark.RequestID), notifMark.NotificationID)
		})

	case protocol.CmdSeedFileTransfer:
		d.life.Go("handleSeedFileTransferWS", func() { d.handleSeedFileTransferWS(client, msg.(*protocol.SeedFileTransferMessage)) })
	case protocol.CmdSeedFileTarget:
		d.life.Go("handleSeedFileTarget", func() { d.handleSeedFileTarget(client, msg.(*protocol.SeedFileTargetMessage)) })
	case protocol.CmdSeedResume:
		d.life.Go("handleSeedResume", func() { d.handleSeedResume(client, msg.(*protocol.SeedResumeMessage)) })
	case protocol.CmdSeedSendToChief:
		d.life.Go("handleSeedSendToChiefWS", func() { d.handleSeedSendToChiefWS(client, msg.(*protocol.SeedSendToChiefMessage)) })
	case protocol.CmdQuickCaptureSend, protocol.CmdQuickCaptureGet, protocol.CmdQuickCaptureList:
		selected := client.selectedProfile()
		d.life.Go("handleQuickCaptureWS", func() { d.handleQuickCaptureWS(client, selected, msg) })
	case protocol.CmdAttachmentPut, protocol.CmdAttachmentGet, protocol.CmdAttachmentDiscard:
		selected := client.selectedProfile()
		d.life.Go("handleAttachmentWS", func() { d.handleAttachmentWS(client, selected, msg) })
	case protocol.CmdBroutApply, protocol.CmdBroutTest:
		d.life.Go("handleBroutWS", func() { d.handleBroutWS(client, msg) })
	case protocol.CmdCrewStart:
		start := msg.(*protocol.CrewStartMessage)
		start.ProfileID = protocol.Ptr(client.selectedProfile())
		d.life.Go("handleCrewStartWS", func() { d.handleCrewStartWS(client, start) })
	case protocol.CmdCrewCharterGet:
		asked := msg.(*protocol.CrewCharterGetMessage)
		asked.ProfileID = protocol.Ptr(client.selectedProfile())
		d.life.Go("handleCrewCharterGetWS", func() { d.handleCrewCharterGetWS(client, asked) })
	case protocol.CmdCrewCharterSet:
		asked := msg.(*protocol.CrewCharterSetMessage)
		asked.ProfileID = protocol.Ptr(client.selectedProfile())
		d.life.Go("handleCrewCharterSetWS", func() { d.handleCrewCharterSetWS(client, asked) })
	case protocol.CmdCrewHandoffsGet:
		asked := msg.(*protocol.CrewHandoffsGetMessage)
		asked.ProfileID = protocol.Ptr(client.selectedProfile())
		d.life.Go("handleCrewHandoffsGetWS", func() { d.handleCrewHandoffsGetWS(client, asked) })
	case protocol.CmdCrewHandoffGet:
		asked := msg.(*protocol.CrewHandoffGetMessage)
		asked.ProfileID = protocol.Ptr(client.selectedProfile())
		d.life.Go("handleCrewHandoffGetWS", func() { d.handleCrewHandoffGetWS(client, asked) })
	case protocol.CmdCrewClose:
		asked := msg.(*protocol.CrewCloseMessage)
		asked.ProfileID = protocol.Ptr(client.selectedProfile())
		d.life.Go("handleCrewCloseWS", func() { d.handleCrewCloseWS(client, asked) })
	case protocol.CmdCrewApply:
		asked := msg.(*protocol.CrewApplyMessage)
		asked.ProfileID = protocol.Ptr(client.selectedProfile())
		d.life.Go("handleCrewApplyWS", func() { d.handleCrewApplyWS(client, asked) })
	case protocol.CmdCrewRename:
		asked := msg.(*protocol.CrewRenameMessage)
		asked.ProfileID = protocol.Ptr(client.selectedProfile())
		d.life.Go("handleCrewRenameWS", func() { d.handleCrewRenameWS(client, asked) })
	case protocol.CmdCrewSet:
		asked := msg.(*protocol.CrewSetMessage)
		asked.ProfileID = protocol.Ptr(client.selectedProfile())
		d.life.Go("handleCrewSetWS", func() { d.handleCrewSetWS(client, asked) })
	case protocol.CmdFsList:
		fsList := msg.(*protocol.FsListMessage)
		d.life.Go("sendFsListWSResult", func() {
			d.sendFsListWSResult(client, protocol.Deref(fsList.RequestID), protocol.Deref(fsList.Path), protocol.Deref(fsList.Root))
		})
	case protocol.CmdFsRead:
		fsRead := msg.(*protocol.FsReadMessage)
		d.life.Go("sendFsReadWSResult", func() {
			d.sendFsReadWSResult(client, protocol.Deref(fsRead.RequestID), fsRead.Path, protocol.Deref(fsRead.Root))
		})
	case protocol.CmdFsReadAsset:
		fsReadAsset := msg.(*protocol.FsReadAssetMessage)
		d.life.Go("sendFsReadAssetWSResult", func() {
			d.sendFsReadAssetWSResult(client, protocol.Deref(fsReadAsset.RequestID), fsReadAsset.Path, protocol.Deref(fsReadAsset.Root))
		})
	case protocol.CmdFsWrite:
		fsWrite := msg.(*protocol.FsWriteMessage)
		d.life.Go("sendFsWriteWSResult", func() {
			d.sendFsWriteWSResult(client, protocol.Deref(fsWrite.RequestID), fsWrite.Path, fsWrite.Content, protocol.Deref(fsWrite.BaseHash), protocol.Deref(fsWrite.Root))
		})
	case protocol.CmdFsExists:
		fsExists := msg.(*protocol.FsExistsMessage)
		d.life.Go("sendFsExistsWSResult", func() {
			d.sendFsExistsWSResult(client, protocol.Deref(fsExists.RequestID), fsExists.Path, protocol.Deref(fsExists.Root))
		})
	case protocol.CmdFsExistsMany:
		fsExistsMany := msg.(*protocol.FsExistsManyMessage)
		d.life.Go("sendFsExistsManyWSResult", func() {
			d.sendFsExistsManyWSResult(client, protocol.Deref(fsExistsMany.RequestID), fsExistsMany.Paths, protocol.Deref(fsExistsMany.Root))
		})
	case protocol.CmdFsWatch:
		fsWatch := msg.(*protocol.FsWatchMessage)
		d.life.Go("handleFsWatch", func() {
			d.handleFsWatch(client, protocol.Deref(fsWatch.RequestID), protocol.Deref(fsWatch.Root), protocol.Deref(fsWatch.Path))
		})
	case protocol.CmdFsUnwatch:
		fsUnwatch := msg.(*protocol.FsUnwatchMessage)
		d.life.Go("handleFsUnwatch", func() {
			d.handleFsUnwatch(client, protocol.Deref(fsUnwatch.RequestID), protocol.Deref(fsUnwatch.Root), protocol.Deref(fsUnwatch.Path))
		})
	case protocol.CmdFsIndex:
		fsIndex := msg.(*protocol.FsIndexMessage)
		d.life.Go("handleFsIndex", func() {
			d.handleFsIndex(client, protocol.Deref(fsIndex.RequestID), protocol.Deref(fsIndex.Root), fsIndex.Extensions)
		})
	case protocol.CmdLiveDocOpen:
		d.handleLiveDocOpen(client, msg.(*protocol.LiveDocOpenMessage))
	case protocol.CmdLiveDocClose:
		d.handleLiveDocClose(client, msg.(*protocol.LiveDocCloseMessage))
	case protocol.CmdLiveDocOp:
		d.handleLiveDocOp(client, msg.(*protocol.LiveDocOpMessage))
	case protocol.CmdLiveDocReview:
		d.handleLiveDocReview(client, msg.(*protocol.LiveDocReviewMessage))
	case protocol.CmdLiveDocRevert:
		d.handleLiveDocRevert(client, msg.(*protocol.LiveDocRevertMessage))
	case protocol.CmdLiveDocRefine:
		d.handleLiveDocRefine(client, msg.(*protocol.LiveDocRefineMessage))
	case protocol.CmdLiveDocSuggestion:
		d.handleLiveDocSuggestion(client, msg.(*protocol.LiveDocSuggestionMessage))
	case protocol.CmdDocumentRefine:
		d.handleDocumentRefine(client, msg.(*protocol.DocumentRefineMessage))
	case protocol.CmdDocCollabGet:
		d.handleDocCollabGet(client, msg.(*protocol.DocCollabGetMessage))
	case protocol.CmdDocCollabSet:
		d.handleDocCollabSet(client, msg.(*protocol.DocCollabSetMessage))
	case protocol.CmdDocThreadAct:
		d.handleDocThreadAct(client, msg.(*protocol.DocThreadActMessage))
	case protocol.CmdDocBlockOpen:
		d.handleDocBlockOpen(client, msg.(*protocol.DocBlockOpenMessage))
	case protocol.CmdDocBlockClose:
		d.handleDocBlockClose(client, msg.(*protocol.DocBlockCloseMessage))
	case protocol.CmdDocBlockOp:
		d.handleDocBlockOp(client, msg.(*protocol.DocBlockOpMessage))
	case protocol.CmdDocBlockComment:
		d.handleDocBlockComment(client, msg.(*protocol.DocBlockCommentMessage))
	case protocol.CmdDocBlockReply:
		d.handleDocBlockReply(client, msg.(*protocol.DocBlockReplyMessage))
	case protocol.CmdDocConvert:
		d.handleDocConvert(client, msg.(*protocol.DocConvertMessage))
	case protocol.CmdDocCopyToNotebook:
		d.handleDocCopyToNotebook(client, msg.(*protocol.DocCopyToNotebookMessage))
	case protocol.CmdDocExportMarkdown:
		d.handleDocExportMarkdown(client, msg.(*protocol.DocExportMarkdownMessage))
	case protocol.CmdApprovePR:
		d.handleApprovePRWS(client, msg.(*protocol.ApprovePRMessage))
	case protocol.CmdMergePR:
		d.handleMergePRWS(client, msg.(*protocol.MergePRMessage))
	case protocol.CmdMutePR:
		d.handleMutePRWS(msg.(*protocol.MutePRMessage))
	case protocol.CmdMuteRepo:
		d.handleMuteRepoWS(msg.(*protocol.MuteRepoMessage))
	case protocol.CmdMuteAuthor:
		d.handleMuteAuthorWS(msg.(*protocol.MuteAuthorMessage))
	case protocol.CmdSetSessionContextWindowCap:
		d.handleSetSessionContextWindowCap(client, msg.(*protocol.SetSessionContextWindowCapMessage))
	case protocol.CmdRefreshPRs:
		d.handleRefreshPRsWS(client)
	case protocol.CmdFetchPRDetails:
		d.handleFetchPRDetailsWS(client, msg.(*protocol.FetchPRDetailsMessage))
	case protocol.CmdClearWarnings:
		d.handleClearWarningsWS()
	case protocol.CmdSetSessionPriority:
		priority := msg.(*protocol.SetSessionPriorityMessage)
		err := d.setSessionPriority(priority)
		if !d.answerCommand(client, priority.RequestID, err) && err != nil {
			d.sendCommandError(client, protocol.CmdSetSessionPriority, err.Error())
		}
	case protocol.CmdSettleTurn:
		settle := msg.(*protocol.SettleTurnMessage)
		d.inSessionOrder(client, settle.SessionID, func() {
			err := d.handleSettleTurn(settle)
			if err != nil {
				d.logf("settle rejected: %v", err)
			}
			if !d.answerCommand(client, settle.RequestID, err) && err != nil && d.sessionHost(settle.SessionID) != "" {
				d.sendCommandError(client, protocol.CmdSettleTurn, err.Error())
			}
		})
	case protocol.CmdSnoozeTurn:
		snooze := msg.(*protocol.SnoozeTurnMessage)
		d.inSessionOrder(client, snooze.SessionID, func() {
			err := d.handleSnoozeTurn(snooze)
			if err != nil {
				d.logf("snooze rejected: %v", err)
			}
			if !d.answerCommand(client, snooze.RequestID, err) && err != nil && d.sessionHost(snooze.SessionID) != "" {
				d.sendCommandError(client, protocol.CmdSnoozeTurn, err.Error())
			}
		})
	case protocol.CmdWakeTurn:
		wake := msg.(*protocol.WakeTurnMessage)
		d.inSessionOrder(client, wake.SessionID, func() {
			err := d.handleWakeTurn(wake)
			if err != nil {
				d.logf("unsnooze rejected: %v", err)
			}
			if !d.answerCommand(client, wake.RequestID, err) && err != nil && d.sessionHost(wake.SessionID) != "" {
				d.sendCommandError(client, protocol.CmdWakeTurn, err.Error())
			}
		})
	case protocol.CmdWaitSession:
		wait := msg.(*protocol.WaitSessionMessage)
		d.offPumpInSessionOrder(client, protocol.TrimID(wait.SessionID), func() {
			err := d.handleWaitSession(wait)
			if err != nil {
				d.logf("wait request rejected: %v", err)
			}
			if !d.answerCommand(client, wait.RequestID, err) && err != nil {
				d.sendCommandError(client, protocol.CmdWaitSession, err.Error())
			}
		})
	case protocol.CmdCancelCountdown:
		cancel := msg.(*protocol.CancelCountdownMessage)
		d.inSessionOrder(client, cancel.SessionID, func() {
			err := d.handleCancelCountdown(cancel)
			if err != nil {
				d.logf("cancel countdown rejected: %v", err)
			}
			if !d.answerCommand(client, cancel.RequestID, err) && err != nil && d.sessionHost(cancel.SessionID) != "" {
				d.sendCommandError(client, protocol.CmdCancelCountdown, err.Error())
			}
		})

	case protocol.CmdPRVisited:
		d.handlePRVisitedWS(msg.(*protocol.PRVisitedMessage))
	case protocol.CmdCreateWorktree:
		d.handleCreateWorktreeWS(client, msg.(*protocol.CreateWorktreeMessage))
	case protocol.CmdDeleteWorktree:
		d.handleDeleteWorktreeWS(client, msg.(*protocol.DeleteWorktreeMessage))
	case protocol.CmdKeptConversationList:
		d.handleKeptConversationListWS(client, msg.(*protocol.KeptConversationListMessage))
	case protocol.CmdModelCosts:
		d.life.Go("handleModelCostsWS", func() { d.handleModelCostsWS(client, msg.(*protocol.ModelCostsMessage)) })
	case protocol.CmdKeptConversationKeep:
		d.handleKeptConversationKeepWS(client, msg.(*protocol.KeptConversationKeepMessage))
	case protocol.CmdKeptConversationForget:
		d.handleKeptConversationForgetWS(client, msg.(*protocol.KeptConversationForgetMessage))
	case protocol.CmdModuleProgramSet:
		d.life.Go("moduleProgramSetWS", func() { d.handleModuleProgramSet(client, msg.(*protocol.ModuleProgramSetMessage)) })
	case protocol.CmdRunModuleCommand:
		d.life.Go("runModuleCommandWS", func() { d.handleRunModuleCommand(client, msg.(*protocol.RunModuleCommandMessage)) })
	case protocol.CmdChangeModuleData:
		d.handleChangeModuleData(client, msg.(*protocol.ChangeModuleDataMessage))
	case protocol.CmdModulePictureRead:
		d.handleModulePictureRead(client, msg.(*protocol.ModulePictureReadMessage))
	case protocol.CmdSurfaceAction:
		d.life.Go("surfaceActionWS", func() { d.handleSurfaceAction(client, msg.(*protocol.SurfaceActionMessage)) })
	case protocol.CmdWorktreeList:
		d.handleWorktreeListWS(client, msg.(*protocol.WorktreeListMessage))
	case protocol.CmdWorktreeKeep:
		d.handleWorktreeKeepWS(client, msg.(*protocol.WorktreeKeepMessage))
	case protocol.CmdWorktreeSweepLog:
		d.handleWorktreeSweepLogWS(client, msg.(*protocol.WorktreeSweepLogMessage))
	case protocol.CmdWorktreeRefresh:
		d.handleWorktreeRefreshWS(client, msg.(*protocol.WorktreeRefreshMessage))
	case protocol.CmdWorktreeRestore:
		d.handleWorktreeRestoreWS(client, msg.(*protocol.WorktreeRestoreMessage))
	case protocol.CmdWorktreeDiscard:
		d.handleWorktreeDiscardWS(client, msg.(*protocol.WorktreeDiscardMessage))
	case protocol.CmdWorktreeRemovalPreview:
		d.handleWorktreeRemovalPreviewWS(client, msg.(*protocol.WorktreeRemovalPreviewMessage))
	case protocol.CmdGetSettings:
		d.handleGetSettingsWS(client, msg.(*protocol.GetSettingsMessage))
	case protocol.CmdSetSetting:
		d.handleSetSettingWS(client, msg.(*protocol.SetSettingMessage))
	case protocol.CmdUpdateOutpost:
		d.handleUpdateOutpost(client, msg.(*protocol.UpdateOutpostMessage).ID)
	case protocol.CmdAddOutpost:
		m := msg.(*protocol.AddOutpostMessage)
		d.handleOutpostCommand(client, "add", "", m.Name, m.Destination)
	case protocol.CmdRemoveOutpost:
		m := msg.(*protocol.RemoveOutpostMessage)
		d.handleOutpostCommand(client, "remove", m.ID, "", "")
	case protocol.CmdConnectOutpostInTerminal:
		d.handleConnectOutpostInTerminal(client, msg.(*protocol.ConnectOutpostInTerminalMessage))
	case protocol.CmdRepairOutpost:
		m := msg.(*protocol.RepairOutpostMessage)
		d.handleOutpostCommand(client, "repair", m.ID, "", "")
	case protocol.CmdHomeMove:
		m := msg.(*protocol.HomeMoveMessage)
		requestID := protocol.Deref(m.RequestID)
		report := func(progress protocol.HomeMoveProgress) {
			d.sendToClient(client, protocol.HomeMoveProgressMessage{Event: protocol.EventHomeMoveProgress, RequestID: requestID, ID: progress.ID, Step: progress.Step, Bytes: progress.Bytes, Total: progress.Total, Waiting: progress.Waiting})
		}
		d.handleHomeMoveWS(client, requestID, func(ctx context.Context) (protocol.HomeMove, bool, error) { return d.homeMoveCommand(ctx, m, report) })
	case protocol.CmdHomeMoveStatus:
		m := msg.(*protocol.HomeMoveStatusMessage)
		d.handleHomeMoveWS(client, protocol.Deref(m.RequestID), func(ctx context.Context) (protocol.HomeMove, bool, error) {
			if protocol.Deref(m.Wait) {
				move, err := d.homeMoveStatusOnceEnded(ctx)
				return move, false, err
			}
			move, err := d.homeMoveStatus()
			return move, false, err
		})
	case protocol.CmdHomeMoveRollback:
		d.handleHomeMoveWS(client, protocol.Deref(msg.(*protocol.HomeMoveRollbackMessage).RequestID), d.rollbackHomeMove)
	case protocol.CmdHomePaths:
		d.life.Go("handleHomePathsWS", func() { d.handleHomePathsWS(client, msg.(*protocol.HomePathsMessage)) })
	case protocol.CmdHomePathSet:
		d.life.Go("handleHomePathSetWS", func() { d.handleHomePathSetWS(client, msg.(*protocol.HomePathSetMessage)) })
	case protocol.CmdHomeFix:
		d.life.Go("handleHomeFixWS", func() { d.handleHomeFixWS(client, msg.(*protocol.HomeFixMessage)) })
	case protocol.CmdListPlugins:
		d.handleListPluginsWS(client)
	case protocol.CmdInstallPlugin:
		d.life.Go("handleInstallPluginWS", func() { d.handleInstallPluginWS(client, msg.(*protocol.InstallPluginMessage)) })
	case protocol.CmdReloadPlugin:
		d.life.Go("handleReloadPluginWS", func() { d.handleReloadPluginWS(client, msg.(*protocol.ReloadPluginMessage)) })
	case protocol.CmdUpdatePlugin:
		d.life.Go("handleUpdatePluginWS", func() { d.handleUpdatePluginWS(client, msg.(*protocol.UpdatePluginMessage)) })
	case protocol.CmdUninstallPlugin:
		d.life.Go("handleUninstallPluginWS", func() { d.handleUninstallPluginWS(client, msg.(*protocol.UninstallPluginMessage)) })
	case protocol.CmdRemovePlugin:
		d.life.Go("handleRemovePluginWS", func() { d.handleRemovePluginWS(client, msg.(*protocol.RemovePluginMessage)) })
	case protocol.CmdSetPluginPriority:
		d.life.Go("handleSetPluginPriorityWS", func() { d.handleSetPluginPriorityWS(client, msg.(*protocol.SetPluginPriorityMessage)) })
	case protocol.CmdSetPluginEnabled:
		d.life.Go("handleSetPluginEnabledWS", func() { d.handleSetPluginEnabledWS(client, msg.(*protocol.SetPluginEnabledMessage)) })
	case protocol.CmdRetryLaunch:
		d.handleRetryLaunchWS(client, msg.(*protocol.RetryLaunchMessage))
	case protocol.CmdUnregister:
		close := msg.(*protocol.UnregisterMessage)
		if d.sessionHost(close.ID) != "" {
			d.offPumpInTerminalOrder(client, d.primaryTerminal(close.ID), func() { d.handleUnregisterWS(client, close) })
		} else {
			d.handleUnregisterWS(client, close)
		}
	case protocol.CmdGetRecentLocations:
		d.handleGetRecentLocationsWS(client, msg.(*protocol.GetRecentLocationsMessage))
	case protocol.CmdGetCommandUsage:
		d.handleGetCommandUsage(client, msg.(*protocol.GetCommandUsageMessage))
	case protocol.CmdRecordCommandUsage:
		d.handleRecordCommandUsage(client, msg.(*protocol.RecordCommandUsageMessage))
	case protocol.CmdRecordAnalytics:
		d.handleRecordAnalytics(msg.(*protocol.RecordAnalyticsMessage), "")
	case protocol.CmdRecentFiles:
		d.life.Go("handleRecentFiles", func() {
			d.handleRecentFilesWS(client, msg.(*protocol.RecentFilesMessage))
		})
	case protocol.CmdBrowseDirectory:
		d.handleBrowseDirectoryWS(client, msg.(*protocol.BrowseDirectoryMessage))
	case protocol.CmdInspectPath:
		d.handleInspectPathWS(client, msg.(*protocol.InspectPathMessage))
	case protocol.CmdCreateWorktreeFromBranch:
		d.handleCreateWorktreeFromBranchWS(client, msg.(*protocol.CreateWorktreeFromBranchMessage))
	case protocol.CmdGetRepoInfo:
		d.handleGetRepoInfoWS(client, msg.(*protocol.GetRepoInfoMessage))
	case protocol.CmdTileAssetRead:
		d.handleTileAssetReadWS(client, msg.(*protocol.TileAssetReadMessage))
	case protocol.CmdTileDocumentRead:
		d.handleTileDocumentReadWS(client, msg.(*protocol.TileDocumentReadMessage))
	case protocol.CmdTileDocumentWrite:
		d.handleTileDocumentWriteWS(client, msg.(*protocol.TileDocumentWriteMessage))
	case protocol.CmdViewAnswer:
		d.handleViewAnswer(client, msg.(*protocol.ViewAnswerMessage))
	case protocol.CmdViewSend:
		d.handleViewSend(client, msg.(*protocol.ViewSendMessage))
	case protocol.CmdArtifactComment:
		d.handleArtifactComment(client, msg.(*protocol.ArtifactCommentMessage))
	case protocol.CmdViewScriptReport:
		d.handleViewScriptReport(client, msg.(*protocol.ViewScriptReportMessage))
	case protocol.CmdModuleScreenReport:
		d.handleModuleScreenReport(client, msg.(*protocol.ModuleScreenReportMessage))
	case protocol.CmdAsksViewShow:
		d.handleAsksViewShow(client, msg.(*protocol.AsksViewShowMessage))
	case protocol.CmdReviewFile:
		d.handleReviewFileWS(client, msg.(*protocol.ReviewFileMessage))
	case protocol.CmdReviewSearch:
		d.handleReviewSearchWS(client, msg.(*protocol.ReviewSearchMessage))
	case protocol.CmdCodeNav:
		d.handleCodeNavWS(client, msg.(*protocol.CodeNavMessage))
	case protocol.CmdCodeNavSetup:
		d.handleCodeNavSetupWS(client, msg.(*protocol.CodeNavSetupMessage))
	case protocol.CmdReviewEdit:
		d.handleReviewEditWS(client, msg.(*protocol.ReviewEditMessage))
	case protocol.CmdAgentCatalog:
		d.handleAgentCatalogWS(client, msg.(*protocol.AgentCatalogMessage))
	case protocol.CmdAskImage:
		d.life.Go("handleAskImage", func() { d.handleAskImage(client, msg.(*protocol.AskImageMessage)) })
	case protocol.CmdAskSeedMentions:
		d.life.Go("handleAskSeedMentions", func() { d.handleAskSeedMentions(client, msg.(*protocol.AskSeedMentionsMessage)) })
	case protocol.CmdAskAnswer:
		answer := msg.(*protocol.AskAnswerMessage)
		if stored, err := d.clientStore(client).GetOpenAsk(strings.TrimSpace(answer.AskID)); err == nil {
			if holder := d.inboxHolder(d.replyAddress(stored)); holder != nil {
				d.inSessionOrder(client, holder.ID, func() { d.handleAskAnswer(client, answer) })
				return
			}
		}
		d.handleAskAnswer(client, answer)
	case protocol.CmdAskDismiss:
		dismiss := msg.(*protocol.AskDismissMessage)
		if stored, err := d.clientStore(client).GetOpenAsk(strings.TrimSpace(dismiss.AskID)); err == nil {
			d.inSessionOrder(client, stored.SessionID, func() { d.handleAskDismiss(client, dismiss) })
			return
		}
		d.handleAskDismiss(client, dismiss)
	case protocol.CmdAskFollowUp:
		followUp := msg.(*protocol.AskFollowUpMessage)
		if stored, err := d.clientStore(client).GetAsk(strings.TrimSpace(followUp.AskID)); err == nil {
			if holder := d.inboxHolder(d.replyAddress(stored)); holder != nil {
				d.inSessionOrder(client, holder.ID, func() { d.handleAskFollowUp(client, followUp) })
				return
			}
		}
		d.handleAskFollowUp(client, followUp)
	case protocol.CmdAskDraftSave:
		d.handleAskDraftSave(client, msg.(*protocol.AskDraftSaveMessage))
	case protocol.CmdSetVentDismissed:
		d.handleSetVentDismissed(client, msg.(*protocol.SetVentDismissedMessage))
	case protocol.CmdPlantVentSeed:
		d.handlePlantVentSeed(client, msg.(*protocol.PlantVentSeedMessage))
	case protocol.CmdUnplantVentSeed:
		d.handleUnplantVentSeed(client, msg.(*protocol.UnplantVentSeedMessage))
	case protocol.CmdAutomationDefinitionsGet:
		d.handleAutomationDefinitionsGetWS(client, msg.(*protocol.AutomationDefinitionsGetMessage))
	case protocol.CmdAutomationDefinitionGet:
		d.handleAutomationDefinitionGetWS(client, msg.(*protocol.AutomationDefinitionGetMessage))
	case protocol.CmdAutomationRunsGet:
		d.handleAutomationRunsGetWS(client, msg.(*protocol.AutomationRunsGetMessage))
	case protocol.CmdAutomationSetEnabled:
		d.handleAutomationSetEnabledWS(client, msg.(*protocol.AutomationSetEnabledMessage))
	case protocol.CmdAutomationApply:
		apply := msg.(*protocol.AutomationApplyMessage)
		apply.ProfileID = protocol.Ptr(client.selectedProfile())
		d.handleAutomationApplyWS(client, apply)
	case protocol.CmdAutomationValidate:
		d.handleAutomationValidateWS(client, msg.(*protocol.AutomationValidateMessage))
	case protocol.CmdAutomationSchedulePreview:
		d.handleAutomationSchedulePreviewWS(client, msg.(*protocol.AutomationSchedulePreviewMessage))
	case protocol.CmdAutomationDelete:
		d.handleAutomationDeleteWS(client, msg.(*protocol.AutomationDeleteMessage))
	case protocol.CmdAutomationCleanup:
		d.handleAutomationCleanupWS(client, msg.(*protocol.AutomationCleanupMessage))
	case protocol.CmdAutomationRun:
		d.handleAutomationRunWS(client, msg.(*protocol.AutomationRunMessage))
	case protocol.CmdSpawnSession:
		spawn := msg.(*protocol.SpawnSessionMessage)
		if strings.TrimSpace(spawn.ProfileID) == "" {
			spawn.ProfileID = client.selectedProfile()
		}
		d.life.Go("handleSpawnSession", func() { d.handleSpawnSession(client, spawn) })
	case protocol.CmdAttachSession:
		attach := msg.(*protocol.AttachSessionMessage)
		attachCtx := d.clientTerminalContext(client, attach.ID)
		attachNow := func() { d.handleAttachSession(client, attach, attachCtx) }
		if protocol.Deref(attach.AttachPolicy) == protocol.AttachPolicyRevive {
			d.offPumpInTerminalOrder(client, attach.ID, attachNow)
		} else {
			d.inTerminalOrder(client, attach.ID, attachNow)
		}
	case protocol.CmdChatWatch:
		d.handleChatWatch(client, msg.(*protocol.ChatWatchMessage))
	case protocol.CmdCourierAck:
		ack := msg.(*protocol.CourierAckMessage)
		client.chats.ack(ack.Courier, ack.Applied)
	case protocol.CmdCourierClose:
		client.chats.close(msg.(*protocol.CourierCloseMessage).Courier)
	case protocol.CmdChatRows:
		d.handleChatRowsWS(client, msg.(*protocol.ChatRowsMessage))
	case protocol.CmdChatSend:
		d.handleChatSend(client, msg.(*protocol.ChatSendMessage))
	case protocol.CmdChatStop:
		stop := msg.(*protocol.ChatStopMessage)
		d.answerChat(client, stop.SessionID, stop.RequestID, *stop)
	case protocol.CmdChatApprove:
		approve := msg.(*protocol.ChatApproveMessage)
		d.inChatProfile(client, approve.SessionID, approve.RequestID, func(ctx context.Context) (chatAnswer, error) {
			return d.answerChatCall(ctx, *approve)
		})
	case protocol.CmdApprovalRules:
		d.handleApprovalRules(client, msg.(*protocol.ApprovalRulesMessage))
	case protocol.CmdApprovalRuleRevoke:
		d.handleApprovalRuleRevoke(client, msg.(*protocol.ApprovalRuleRevokeMessage))
	case protocol.CmdChatContinue:
		next := msg.(*protocol.ChatContinueMessage)
		d.answerChat(client, next.SessionID, next.RequestID, *next)
	case protocol.CmdChatModel:
		model := msg.(*protocol.ChatModelMessage)
		d.answerChat(client, model.SessionID, model.RequestID, *model)
	case protocol.CmdChatPermissionMode:
		mode := msg.(*protocol.ChatPermissionModeMessage)
		d.answerChat(client, mode.SessionID, mode.RequestID, *mode)
	case protocol.CmdChatProviders:
		m := *msg.(*protocol.ChatProvidersMessage)
		d.handleChatProviders(client, m, m.RequestID, m.Host, m.Agent)
	case protocol.CmdChatSignOut:
		m := *msg.(*protocol.ChatSignOutMessage)
		d.handleChatProviders(client, m, m.RequestID, m.Host, m.Agent)
	case protocol.CmdChatRemove:
		m := *msg.(*protocol.ChatRemoveMessage)
		d.handleChatProviders(client, m, m.RequestID, m.Host, m.Agent)
	case protocol.CmdChatSignIn:
		m := *msg.(*protocol.ChatSignInMessage)
		d.handleChatSignIn(client, m, m.RequestID)
	case protocol.CmdChatSignInAnswer:
		m := *msg.(*protocol.ChatSignInAnswerMessage)
		d.handleChatSignIn(client, m, m.RequestID)
	case protocol.CmdChatInstall:
		d.handleChatInstall(client, *msg.(*protocol.ChatInstallMessage))
	case protocol.CmdDetachSession:
		detach := msg.(*protocol.DetachSessionMessage)
		d.inTerminalOrder(client, detach.ID, func() { d.handleDetachSessionWS(client, detach) })
	case protocol.CmdGetScreenSnapshot:
		snapshot := msg.(*protocol.GetScreenSnapshotMessage)
		d.inTerminalOrder(client, snapshot.ID, func() { d.handleGetScreenSnapshot(client, snapshot) })
	case protocol.CmdGetKittyImage:
		image := msg.(*protocol.GetKittyImageMessage)
		d.inTerminalOrder(client, image.ID, func() { d.handleGetKittyImage(client, image) })
	case protocol.CmdPtyInput:
		d.handlePtyInput(client, msg.(*protocol.PtyInputMessage))
	case protocol.CmdSupportSnapshot:
		d.handleSupportSnapshot(client, msg.(*protocol.SupportSnapshotMessage))
	case protocol.CmdTerminalPointerActivity:
		pointer := msg.(*protocol.TerminalPointerActivityMessage)
		d.handleTerminalPointerActivity(client, pointer)
	case protocol.CmdTerminalFocus:
		d.handleTerminalFocus(client, msg.(*protocol.TerminalFocusMessage))
	case protocol.CmdBusStatusGet:
		d.handleBusStatusGet(client, msg.(*protocol.BusStatusGetMessage))
	case protocol.CmdBusSetConsumerEnabled:
		d.handleBusSetConsumerEnabled(client, msg.(*protocol.BusSetConsumerEnabledMessage))
	case protocol.CmdPtyResize:
		resize := msg.(*protocol.PtyResizeMessage)
		d.handlePtyResize(client, resize)
	case protocol.CmdKillSession:
		kill := msg.(*protocol.KillSessionMessage)
		if d.sessionHost(kill.ID) != "" {
			d.offPumpInTerminalOrder(client, d.primaryTerminal(kill.ID), func() { d.handleKillSession(client, kill) })
		} else {
			d.handleKillSession(client, kill)
		}
	case protocol.CmdReloadSession:
		reload := msg.(*protocol.ReloadSessionMessage)
		if d.sessionHost(reload.ID) != "" {
			d.offPumpInTerminalOrder(client, d.primaryTerminal(reload.ID), func() { d.handleReloadSession(client, reload) })
		} else {
			d.life.Go("handleReloadSession", func() { d.handleReloadSession(client, reload) })
		}
	case protocol.CmdStartUpdate:
		d.handleStartUpdate(client, msg.(*protocol.StartUpdateMessage))
	case protocol.CmdDeclineUpdate:
		d.handleDeclineUpdate(client, msg.(*protocol.DeclineUpdateMessage))
	case protocol.CmdSetTerminalTheme:
		d.handleSetTerminalTheme(client, msg.(*protocol.SetTerminalThemeMessage))
	case protocol.CmdSetClientPresence:
		return d.handleSetClientPresence(client, msg.(*protocol.SetClientPresenceMessage))
	case protocol.CmdOpenMarkdown:
		d.handleOpenMarkdownWS(client, msg.(*protocol.OpenMarkdownMessage))
	case protocol.CmdOpenSeed:
		d.handleOpenSeedWS(client, msg.(*protocol.OpenSeedMessage))
	case protocol.CmdSeedDocumentGet:
		d.handleSeedDocumentGet(client, msg.(*protocol.SeedDocumentGetMessage))
	case protocol.CmdSeedTransition:
		transition := msg.(*protocol.SeedTransitionMessage)
		if harvestWhenRequested(transition) {
			d.inSessionOrder(client, protocol.Deref(transition.SourceSessionID), func() { d.handleSeedTransitionWS(client, transition) })
		} else {
			d.handleSeedTransitionWS(client, transition)
		}
	case protocol.CmdSeedNote:
		d.handleSeedNoteWS(client, msg.(*protocol.SeedNoteMessage))
	case protocol.CmdSeedAuthorization:
		d.handleSeedAuthorizationWS(client, msg.(*protocol.SeedAuthorizationMessage))
	case protocol.CmdSeedCheck:
		d.handleSeedCheckWS(client, msg.(*protocol.SeedCheckMessage))
	case protocol.CmdGardenBedSave:
		d.handleGardenBedSaveWS(client, msg.(*protocol.GardenBedSaveMessage))
	case protocol.CmdGardenBedDelete:
		d.handleGardenBedDeleteWS(client, msg.(*protocol.GardenBedDeleteMessage))
	case protocol.CmdGardenSeedsPage:
		selected := client.selectedProfile()
		page := msg.(*protocol.GardenSeedsPageMessage)
		d.life.Go("handleGardenSeedsPage", func() { d.handleGardenSeedsPage(client, selected, page) })
	case protocol.CmdGardenSearch:
		selected := client.selectedProfile()
		search := msg.(*protocol.GardenSearchMessage)
		d.life.Go("handleGardenSearch", func() { d.handleGardenSearch(client, selected, search) })
	case protocol.CmdGardenSeedsLookup:
		selected := client.selectedProfile()
		lookup := msg.(*protocol.GardenSeedsLookupMessage)
		d.life.Go("handleGardenSeedsLookup", func() { d.handleGardenSeedsLookup(client, selected, lookup) })
	case protocol.CmdSeedBedSet:
		d.handleSeedBedSetWS(client, msg.(*protocol.SeedBedSetMessage))
	case protocol.CmdSeedWaitEnd:
		waitEnd := msg.(*protocol.SeedWaitEndMessage)
		d.life.Go("handleSeedWaitEndWS", func() { d.handleSeedWaitEndWS(client, waitEnd) })
	case protocol.CmdSessionMessagesGet:
		messages := msg.(*protocol.SessionMessagesGetMessage)
		d.inSessionOrder(client, messages.SessionID, func() { d.handleSessionMessagesGet(client, messages) })
	case protocol.CmdSessionAnnotationsGet:
		d.handleSessionAnnotationsGet(client, msg.(*protocol.SessionAnnotationsGetMessage))
	case protocol.CmdSessionAnnotationsSave:
		d.handleSessionAnnotationsSave(client, msg.(*protocol.SessionAnnotationsSaveMessage))
	case protocol.CmdSessionAnnotationsClear:
		d.handleSessionAnnotationsClear(client, msg.(*protocol.SessionAnnotationsClearMessage))
	case protocol.CmdSessionAnnotationsSubmit:
		submit := msg.(*protocol.SessionAnnotationsSubmitMessage)
		d.offPumpInSessionOrder(client, protocol.TrimID(submit.SessionID), func() { d.handleSessionAnnotationsSubmit(client, submit) })
	case protocol.CmdMarkdownAnnotationsGet:
		d.handleMarkdownAnnotationsGet(client, msg.(*protocol.MarkdownAnnotationsGetMessage))
	case protocol.CmdMarkdownAnnotationsSave:
		d.handleMarkdownAnnotationsSave(client, msg.(*protocol.MarkdownAnnotationsSaveMessage))
	case protocol.CmdMarkdownAnnotationsSubmit:
		submit := msg.(*protocol.MarkdownAnnotationsSubmitMessage)
		if target := protocol.TrimID(protocol.SessionID(protocol.Deref(submit.TargetSessionID))); target != "" {
			d.offPumpInSessionOrder(client, target, func() { d.handleMarkdownAnnotationsSubmit(client, submit) })
		} else {
			d.handleMarkdownAnnotationsSubmit(client, submit)
		}
	case protocol.CmdCalloutResult:
		d.handleCalloutResult(client, msg.(*protocol.CalloutResultMessage))
	case protocol.CmdAppPerformanceResult:
		d.handleAppPerformanceResult(client, msg.(*protocol.AppPerformanceResultMessage))
	case protocol.CmdBrowserControlResult:
		d.handleBrowserControlResult(client, msg.(*protocol.BrowserControlResultMessage))
	case protocol.CmdViewTileResult:
		d.handleViewTileResult(client, msg.(*protocol.ViewTileResultMessage))
	case protocol.CmdRenameSession:
		rename := msg.(*protocol.RenameSessionMessage)
		d.inSessionOrder(client, rename.SessionID, func() { d.handleRenameSession(client, rename) })
	case protocol.CmdAutomationStatesGet:
		d.life.Go("handleAutomationStatesGet", func() { d.handleAutomationStatesGet(client, msg.(*protocol.AutomationStatesGetMessage)) })
	case protocol.CmdAutomationVersionsGet:
		d.life.Go("handleAutomationVersionsGet", func() {
			d.handleAutomationVersionsGet(client, msg.(*protocol.AutomationVersionsGetMessage))
		})
	case protocol.CmdBotVersionsGet:
		d.life.Go("handleBotVersionsGet", func() { d.handleBotVersionsGet(client, msg.(*protocol.BotVersionsGetMessage)) })
	case protocol.CmdBotNew, protocol.CmdBotSet, protocol.CmdBotRevert, protocol.CmdBotRemove:
		d.life.Go("handleBotMessage", func() { d.handleBotMessage(client, msg) })
	case protocol.CmdRoutineNew, protocol.CmdRoutineSet, protocol.CmdRoutineRemove, protocol.CmdRoutineRun, protocol.CmdRoutineRevert:
		d.life.Go("handleRoutineMessage", func() { d.handleRoutineMessage(client, msg) })
	default:
		if h, ok := d.clientCommands[cmd]; ok {
			d.life.Go("handleClientCommand:"+cmd, func() {
				if reply := h.run(client.selectedProfile(), msg); reply != nil {
					d.sendToClient(client, reply)
				}
			})
			return
		}
		d.sendCommandError(client, cmd, "unsupported command")
	}
	return nil
}

// answerCommand tells the client that sent a command with a request_id how it
// ended: ok, or refused with err. It reports whether the command carried one,
// so the caller sends no command_error the client would match by name.
func (d *Daemon) answerCommand(client *wsClient, requestID *string, err error) bool {
	if requestID == nil || *requestID == "" {
		return false
	}
	answer := &protocol.CommandOutcomeEvent{
		Event:     protocol.EventCommandOutcome,
		RequestID: *requestID,
		Outcome:   protocol.CommandOutcomeOk,
	}
	if err != nil {
		answer.Outcome = protocol.CommandOutcomeRefused
		answer.Reason = protocol.Ptr(protocol.CLIText(err.Error()))
	}
	d.sendToClient(client, answer)
	return true
}

func (d *Daemon) sendCommandError(client *wsClient, cmd, errMsg string) {
	event := &protocol.WebSocketEvent{
		Event:   protocol.EventCommandError,
		Cmd:     protocol.Ptr(cmd),
		Success: protocol.Ptr(false),
		Error:   protocol.Ptr(errMsg),
	}
	d.sendToClient(client, event)
}

func (d *Daemon) sendTerminalRefusal(client terminalClient, cmd string, terminal protocol.TerminalID, err error) {
	switch client := client.(type) {
	case *wsClient:
		d.sendToClient(client, &protocol.CommandErrorMessage{Event: protocol.EventCommandError, Cmd: protocol.Ptr(cmd), Error: err.Error(), TerminalID: protocol.Ptr(string(terminal))})
	case *homeGatewayConn:
		d.homeGatewayTerminalError(client, terminal, err.Error())
	}
}

func (d *Daemon) sendToClient(client *wsClient, message interface{}) bool {
	data, err := json.Marshal(message)
	if err != nil {
		return false
	}
	return d.sendOutbound(client, outboundMessage{
		kind:    messageKindText,
		payload: data,
	})
}
