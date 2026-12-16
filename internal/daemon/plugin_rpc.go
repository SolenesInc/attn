package daemon

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"slices"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/harness"
)

const pluginAPIVersion = 7
const pluginHealthMethod = "attn.health"
const pluginHealthInterval = 15 * time.Second
const pluginHealthTimeout = 2 * time.Second

const (
	jsonRPCParseError     = -32700
	jsonRPCInvalidRequest = -32600
	jsonRPCMethodNotFound = -32601
	jsonRPCInternalError  = -32603
)

type pluginHelloParams struct {
	Name              string           `json:"name"`
	Version           string           `json:"version"`
	AttnAPIVersion    int              `json:"attn_api_version"`
	Generation        uint64           `json:"generation"`
	Surfaces          []string         `json:"surfaces,omitempty"`
	SurfaceTimeoutsMS map[string]int64 `json:"surface_timeouts_ms,omitempty"`
}

type pluginHelloResult struct {
	OK         bool              `json:"ok"`
	ActiveRuns []activePluginRun `json:"active_runs"`
}

type pluginHealthParams struct {
	Now string `json:"now"`
}

type pluginHealthResult struct {
	OK      bool   `json:"ok"`
	Message string `json:"message,omitempty"`
}

type jsonRPCMessage struct {
	JSONRPC string          `json:"jsonrpc,omitempty"`
	ID      json.RawMessage `json:"id,omitempty"`
	Method  string          `json:"method,omitempty"`
	Params  json.RawMessage `json:"params,omitempty"`
	Result  json.RawMessage `json:"result,omitempty"`
	Error   *jsonRPCError   `json:"error,omitempty"`
}

type jsonRPCError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

type pluginRegistry struct {
	mu         sync.RWMutex
	plugins    map[string]*pluginConnection
	surfaces   map[string][]pluginSurfaceHandler
	drivers    map[string]harness.PluginDriver
	priorities map[string]int

	registered chan struct{}
}

// conversationWait is a plugin method's answer that waits until a reported conversation is recorded.
type conversationWait = func(context.Context) error

func newPluginRegistry() *pluginRegistry {
	return &pluginRegistry{
		plugins:    make(map[string]*pluginConnection),
		surfaces:   make(map[string][]pluginSurfaceHandler),
		drivers:    make(map[string]harness.PluginDriver),
		priorities: make(map[string]int),

		registered: make(chan struct{}),
	}
}

func (r *pluginRegistry) register(plugin *pluginConnection) error {
	if plugin == nil || plugin.name == "" {
		return errors.New("plugin name is required")
	}

	r.mu.Lock()
	defer r.mu.Unlock()
	if _, exists := r.plugins[plugin.name]; exists {
		return fmt.Errorf("plugin %q is already connected", plugin.name)
	}
	r.plugins[plugin.name] = plugin
	return nil
}

func (r *pluginRegistry) unregister(plugin *pluginConnection) {
	if plugin == nil || plugin.name == "" {
		return
	}

	r.mu.Lock()
	defer r.mu.Unlock()
	if r.plugins[plugin.name] == plugin {
		delete(r.plugins, plugin.name)
		r.unregisterSurfacesLocked(plugin.name)
		r.unregisterDriversLocked(plugin.name)
	}
}

func (r *pluginRegistry) get(name string) *pluginConnection {
	r.mu.RLock()
	defer r.mu.RUnlock()
	return r.plugins[name]
}

type pluginSurfaceHandler struct {
	PluginName string
	Timeout    time.Duration
}

func (r *pluginRegistry) registerSurfaces(plugin *pluginConnection, values []string, timeoutsMS map[string]int64) error {
	if plugin == nil || plugin.name == "" {
		return errors.New("plugin name is required")
	}

	surfaces, err := validatePluginSurfaces(values)
	if err != nil {
		return err
	}
	timeouts, err := parseSurfaceTimeouts(surfaces, timeoutsMS)
	if err != nil {
		return err
	}
	if len(surfaces) == 0 {
		return nil
	}

	r.mu.Lock()
	defer r.mu.Unlock()
	if r.plugins[plugin.name] != plugin {
		return fmt.Errorf("plugin %q is not connected", plugin.name)
	}

	for _, surface := range surfaces {
		r.surfaces[surface] = append(r.surfaces[surface], pluginSurfaceHandler{
			PluginName: plugin.name,
			Timeout:    timeouts[surface],
		})
		r.sortSurfaceHandlersLocked(surface)
	}
	r.announceRegistrationLocked()
	return nil
}

func (r *pluginRegistry) announceRegistrationLocked() {
	close(r.registered)
	r.registered = make(chan struct{})
}

// surfaceHandler is plugin's handler of surface, if it is connected and registered one, with the
// channel that closes at the next registration.
func (r *pluginRegistry) surfaceHandler(plugin, surface string) (pluginSurfaceHandler, bool, <-chan struct{}) {
	r.mu.RLock()
	defer r.mu.RUnlock()
	for _, handler := range r.surfaces[surface] {
		if handler.PluginName == plugin {
			return handler, true, r.registered
		}
	}
	return pluginSurfaceHandler{}, false, r.registered
}

func (r *pluginRegistry) setPriorities(values map[string]int) {
	r.mu.Lock()
	defer r.mu.Unlock()

	r.priorities = make(map[string]int, len(values))
	for name, priority := range values {
		name = strings.TrimSpace(name)
		if name == "" {
			continue
		}
		r.priorities[name] = priority
	}
	for surface := range r.surfaces {
		r.sortSurfaceHandlersLocked(surface)
	}
}

func (r *pluginRegistry) sortSurfaceHandlersLocked(surface string) {
	sort.Slice(r.surfaces[surface], func(i, j int) bool {
		left := r.surfaces[surface][i]
		right := r.surfaces[surface][j]
		leftPriority := r.priorities[left.PluginName]
		rightPriority := r.priorities[right.PluginName]
		if leftPriority != rightPriority {
			return leftPriority > rightPriority
		}
		return left.PluginName < right.PluginName
	})
}

func (r *pluginRegistry) handlersForSurface(surface string) []pluginSurfaceHandler {
	surface = strings.TrimSpace(surface)
	r.mu.RLock()
	defer r.mu.RUnlock()
	handlers := r.surfaces[surface]
	if len(handlers) == 0 {
		return nil
	}
	out := make([]pluginSurfaceHandler, len(handlers))
	copy(out, handlers)
	return out
}

func (r *pluginRegistry) unregisterSurfacesLocked(pluginName string) {
	for surface, handlers := range r.surfaces {
		filtered := handlers[:0]
		for _, handler := range handlers {
			if handler.PluginName != pluginName {
				filtered = append(filtered, handler)
			}
		}
		if len(filtered) == 0 {
			delete(r.surfaces, surface)
			continue
		}
		r.surfaces[surface] = filtered
	}
}

func (r *pluginRegistry) unregisterDriversLocked(pluginName string) {
	for agent, driver := range r.drivers {
		if driver.Plugin == pluginName {
			delete(r.drivers, agent)
		}
	}
}

func normalizePluginSurfaces(values []string) []string {
	seen := make(map[string]struct{}, len(values))
	surfaces := make([]string, 0, len(values))
	for _, value := range values {
		surface := strings.TrimSpace(value)
		if surface == "" {
			continue
		}
		if _, exists := seen[surface]; exists {
			continue
		}
		seen[surface] = struct{}{}
		surfaces = append(surfaces, surface)
	}
	sort.Strings(surfaces)
	return surfaces
}

func validatePluginSurfaces(values []string) ([]string, error) {
	surfaces := normalizePluginSurfaces(values)
	for _, surface := range surfaces {
		switch surface {
		case worktreeBeforeCreateSurface,
			worktreeCreateProviderSurface,
			worktreeAfterCreateSurface,
			worktreeDeleteProviderSurface,
			worktreeCaptureSurface,
			worktreeRestoreSurface:
		default:
			return nil, fmt.Errorf("unsupported plugin surface %q", surface)
		}
	}
	if slices.Contains(surfaces, worktreeCaptureSurface) != slices.Contains(surfaces, worktreeRestoreSurface) {
		return nil, fmt.Errorf("a plugin handles %s and %s together or neither", worktreeCaptureSurface, worktreeRestoreSurface)
	}
	return surfaces, nil
}

func parseSurfaceTimeouts(surfaces []string, timeoutsMS map[string]int64) (map[string]time.Duration, error) {
	timeouts := make(map[string]time.Duration, len(surfaces))
	for _, surface := range surfaces {
		timeouts[surface] = defaultWorktreeSurfaceTimeout(surface)
	}
	for surface, ms := range timeoutsMS {
		if _, registered := timeouts[surface]; !registered {
			return nil, fmt.Errorf("surface_timeouts_ms names %q, which the plugin does not handle", surface)
		}
		if ms <= 0 || ms > maxWorktreePluginCallTimeout.Milliseconds() {
			return nil, fmt.Errorf("surface_timeouts_ms for %q is %dms, want more than 0 and at most %s", surface, ms, maxWorktreePluginCallTimeout)
		}
		timeouts[surface] = time.Duration(ms) * time.Millisecond
	}
	return timeouts, nil
}

type pluginConnection struct {
	*jsonrpcPeer

	name       string
	generation uint64

	healthMu      sync.RWMutex
	healthStatus  string
	healthMessage string
	lastHealthAt  time.Time
}

func newPluginConnection(conn net.Conn, reader *bufio.Reader, params pluginHelloParams) *pluginConnection {
	return &pluginConnection{
		jsonrpcPeer:  newJSONRPCPeer(conn, reader),
		name:         strings.TrimSpace(params.Name),
		generation:   params.Generation,
		healthStatus: "unknown",
	}
}

// send bounds every write to a plugin by the longest a driver call may take: a plugin that stops reading that long
// is gone, and a write left blocked would hold Daemon.stop until plugins are killed after its wait.
func (p *pluginConnection) send(msg jsonRPCMessage) error {
	ctx, cancel := context.WithTimeout(context.Background(), pluginDriverCallTimeout)
	defer cancel()
	return p.sendContext(ctx, msg)
}

func (p *pluginConnection) request(ctx context.Context, method string, params interface{}, result interface{}) error {
	return p.jsonrpcPeer.request(ctx, fmt.Sprintf("plugin %q", p.name), method, params, result)
}

func (p *pluginConnection) setHealth(status, message string, at time.Time) bool {
	p.healthMu.Lock()
	defer p.healthMu.Unlock()
	next := strings.TrimSpace(status)
	if next == "" {
		next = "unknown"
	}
	nextMessage := strings.TrimSpace(message)
	changed := next != p.healthStatus || nextMessage != p.healthMessage
	p.healthStatus = next
	p.healthMessage = nextMessage
	p.lastHealthAt = at
	return changed
}

func (p *pluginConnection) healthSnapshot() (string, string, time.Time) {
	p.healthMu.RLock()
	defer p.healthMu.RUnlock()
	return p.healthStatus, p.healthMessage, p.lastHealthAt
}

func readSocketFrame(reader *bufio.Reader) ([]byte, error) {
	for {
		data, err := reader.ReadBytes('\n')
		data = bytes.TrimSpace(data)
		if len(data) > 0 {
			return data, nil
		}
		if err != nil {
			return nil, err
		}
	}
}

func readInitialSocketFrame(reader *bufio.Reader, maxBytes int) ([]byte, error) {
	if maxBytes <= 0 {
		return nil, errors.New("initial socket frame size limit must be positive")
	}

	var (
		frame    []byte
		started  bool
		depth    int
		inString bool
		escaped  bool
	)

	for len(frame) < maxBytes {
		b, err := reader.ReadByte()
		if err != nil {
			return nil, err
		}
		frame = append(frame, b)

		if !started {
			if isJSONWhitespace(b) {
				continue
			}
			if b != '{' {
				return nil, errors.New("initial socket frame must be a JSON object")
			}
			started = true
			depth = 1
			continue
		}

		if inString {
			switch {
			case escaped:
				escaped = false
			case b == '\\':
				escaped = true
			case b == '"':
				inString = false
			}
			continue
		}

		switch b {
		case '"':
			inString = true
		case '{':
			depth++
		case '}':
			depth--
			if depth == 0 {
				return bytes.TrimSpace(frame), nil
			}
		}
	}

	return nil, fmt.Errorf("initial socket frame: max_socket_frame_bytes=%d, asked for more than %d bytes", maxBytes, maxBytes)
}

func isJSONWhitespace(b byte) bool {
	switch b {
	case ' ', '\t', '\r', '\n':
		return true
	default:
		return false
	}
}

func parsePluginHello(data []byte) (json.RawMessage, pluginHelloParams, bool, error) {
	var msg jsonRPCMessage
	if err := json.Unmarshal(data, &msg); err != nil {
		return nil, pluginHelloParams{}, false, nil
	}
	if msg.JSONRPC == "" && msg.Method == "" {
		return nil, pluginHelloParams{}, false, nil
	}
	if msg.JSONRPC != "2.0" {
		return msg.ID, pluginHelloParams{}, true, errors.New(`jsonrpc must be "2.0"`)
	}
	if msg.Method != "hello" {
		return msg.ID, pluginHelloParams{}, true, fmt.Errorf("first plugin method must be hello, got %q", msg.Method)
	}
	if jsonRPCIDKey(msg.ID) == "" {
		return msg.ID, pluginHelloParams{}, true, errors.New("hello requires an id")
	}

	var params pluginHelloParams
	if err := json.Unmarshal(msg.Params, &params); err != nil {
		return msg.ID, pluginHelloParams{}, true, fmt.Errorf("decode hello params: %w", err)
	}
	if strings.TrimSpace(params.Name) == "" {
		return msg.ID, pluginHelloParams{}, true, errors.New("hello params.name is required")
	}
	if params.AttnAPIVersion != pluginAPIVersion {
		return msg.ID, pluginHelloParams{}, true, fmt.Errorf("unsupported attn_api_version %d", params.AttnAPIVersion)
	}
	if params.Generation == 0 {
		return msg.ID, pluginHelloParams{}, true, errors.New("hello params.generation is required")
	}
	return msg.ID, params, true, nil
}

func jsonRPCIDKey(id json.RawMessage) string {
	return string(bytes.TrimSpace(id))
}

func jsonRPCResult(id json.RawMessage, result interface{}) jsonRPCMessage {
	payload, err := json.Marshal(result)
	if err != nil {
		return jsonRPCFailure(id, jsonRPCInternalError, "marshal JSON-RPC result")
	}
	return jsonRPCMessage{
		JSONRPC: "2.0",
		ID:      id,
		Result:  payload,
	}
}

func jsonRPCFailure(id json.RawMessage, code int, message string) jsonRPCMessage {
	return jsonRPCMessage{
		JSONRPC: "2.0",
		ID:      id,
		Error:   &jsonRPCError{Code: code, Message: message},
	}
}

func (d *Daemon) ensurePluginRegistry() *pluginRegistry {
	if d.plugins == nil {
		d.plugins = newPluginRegistry()
		d.plugins.setPriorities(d.pluginPriorities())
	}
	return d.plugins
}

// handlePluginConnection runs on a transport goroutine: its read loop ends when the plugin does, and
// everything that touches daemon state runs inside life.Hold or life.Do.
func (d *Daemon) handlePluginConnection(conn net.Conn, reader *bufio.Reader, helloID json.RawMessage, params pluginHelloParams) {
	plugin := newPluginConnection(conn, reader, params)
	registry := d.ensurePluginRegistry()
	connected := false
	var hello pluginHelloResult
	if !d.life.Do("connectPlugin", func() {
		connected = d.connectPlugin(plugin, registry, helloID, params)
		if connected {
			hello = pluginHelloResult{OK: true, ActiveRuns: d.activePluginRuns(plugin.name)}
		}
	}) {
		_ = plugin.send(jsonRPCFailure(helloID, jsonRPCInternalError, errDaemonStopping.Error()))
		return
	}
	if !connected {
		return
	}
	defer func() {
		registry.unregister(plugin)
		// Stop kills plugins after its wait; a disconnect it causes is no crash to restart.
		release, held := d.life.Hold("handlePluginConnection")
		if !held {
			plugin.closePending(io.EOF)
			return
		}
		defer release()
		d.ensurePluginSupervisor().NoteDisconnected(plugin.name, plugin.generation)
		d.pushMonitorPolicies()
		for _, run := range d.store.ListAgentDriverRuns(plugin.name) {
			d.sessionMonitor(run.SessionID).ResolveSoon()
		}
		d.armPluginDriverSilenceWatch(plugin.name)
		plugin.closePending(io.EOF)
		d.publishFact(FactPluginDisconnected, plugin.name, nil)
	}()

	if err := plugin.send(jsonRPCResult(helloID, hello)); err != nil {
		return
	}
	d.life.Do("connectPlugin", func() {
		d.publishFact(FactPluginConnected, plugin.name, nil)
		if d.pluginHealthEnabled {
			d.life.Go("monitorPluginHealth", func() { d.monitorPluginHealth(plugin) })
		}
	})

	for {
		data, err := readSocketFrame(reader)
		if err != nil {
			return
		}

		var msg jsonRPCMessage
		if err := json.Unmarshal(data, &msg); err != nil {
			_ = plugin.send(jsonRPCFailure(nil, jsonRPCParseError, "parse JSON-RPC message"))
			continue
		}
		if msg.JSONRPC != "2.0" {
			_ = plugin.send(jsonRPCFailure(msg.ID, jsonRPCInvalidRequest, `jsonrpc must be "2.0"`))
			continue
		}
		if msg.Method != "" {
			if !d.life.Do("handlePluginMethod", func() { d.handlePluginMethod(plugin, msg) }) {
				_ = plugin.send(jsonRPCFailure(msg.ID, jsonRPCInternalError, errDaemonStopping.Error()))
			}
			continue
		}
		if !plugin.routeResponse(msg) {
			_ = plugin.send(jsonRPCFailure(msg.ID, jsonRPCInvalidRequest, "response id is not pending"))
		}
	}
}

func (d *Daemon) connectPlugin(plugin *pluginConnection, registry *pluginRegistry, helloID json.RawMessage, params pluginHelloParams) bool {
	if err := registry.register(plugin); err != nil {
		_ = plugin.send(jsonRPCFailure(helloID, jsonRPCInvalidRequest, err.Error()))
		return false
	}
	if err := registry.registerSurfaces(plugin, params.Surfaces, params.SurfaceTimeoutsMS); err != nil {
		registry.unregister(plugin)
		_ = plugin.send(jsonRPCFailure(helloID, jsonRPCInvalidRequest, err.Error()))
		return false
	}
	if !d.ensurePluginSupervisor().NoteConnected(plugin.name, plugin.generation) {
		registry.unregister(plugin)
		_ = plugin.send(jsonRPCFailure(helloID, jsonRPCInvalidRequest, "plugin generation is no longer current"))
		return false
	}
	return true
}

func (d *Daemon) handlePluginMethod(plugin *pluginConnection, msg jsonRPCMessage) {
	if jsonRPCIDKey(msg.ID) == "" {
		_ = plugin.send(jsonRPCFailure(msg.ID, jsonRPCInvalidRequest, "plugin method calls require an id"))
		return
	}

	if msg.Method == "attn.classify_stop" {
		d.handlePluginClassifyStop(plugin, msg)
		return
	}

	result, handled, err := d.handlePluginDriverMethod(plugin, msg)
	if handled {
		if wait, pending := result.(conversationWait); pending && err == nil {
			if !d.life.Go("acknowledgePluginConversation", func() {
				d.replyPluginMethod(plugin, msg, struct{}{}, wait(d.life.Context()))
			}) {
				d.replyPluginMethod(plugin, msg, nil, errDaemonStopping)
			}
			return
		}
		d.replyPluginMethod(plugin, msg, result, err)
		return
	}

	unknown := fmt.Errorf("unknown method %q", msg.Method)
	d.logf("plugin request %s from plugin %s failed: %v", msg.Method, plugin.name, unknown)
	_ = plugin.send(jsonRPCFailure(msg.ID, jsonRPCMethodNotFound, unknown.Error()))
}

func (d *Daemon) replyPluginMethod(plugin *pluginConnection, msg jsonRPCMessage, result any, err error) {
	if err != nil {
		d.logf("plugin request %s from plugin %s failed: %v", msg.Method, plugin.name, err)
		_ = plugin.send(jsonRPCFailure(msg.ID, jsonRPCInvalidRequest, err.Error()))
		return
	}
	_ = plugin.send(jsonRPCResult(msg.ID, result))
}

func (d *Daemon) callPlugin(ctx context.Context, name, method string, params interface{}, result interface{}) error {
	plugin := d.ensurePluginRegistry().get(strings.TrimSpace(name))
	if plugin == nil {
		return fmt.Errorf("plugin %q is not connected", name)
	}
	return plugin.request(ctx, method, params, result)
}

func (d *Daemon) monitorPluginHealth(plugin *pluginConnection) {
	timer := time.NewTimer(500 * time.Millisecond)
	defer timer.Stop()
	for {
		select {
		case <-d.life.Done():
			return
		case <-timer.C:
		}

		if d.ensurePluginRegistry().get(plugin.name) != plugin {
			return
		}
		d.checkPluginHealth(plugin)
		timer.Reset(pluginHealthInterval)
	}
}

func (d *Daemon) checkPluginHealth(plugin *pluginConnection) {
	now := time.Now().UTC()
	ctx, cancel := context.WithTimeout(context.Background(), pluginHealthTimeout)
	defer cancel()

	var result pluginHealthResult
	err := plugin.request(ctx, pluginHealthMethod, pluginHealthParams{
		Now: now.Format(time.RFC3339Nano),
	}, &result)
	if err != nil {
		d.reportPluginHealth(plugin, now, "unhealthy", err.Error())
		return
	}
	if !result.OK {
		message := strings.TrimSpace(result.Message)
		if message == "" {
			message = "plugin reported unhealthy"
		}
		d.reportPluginHealth(plugin, now, "unhealthy", message)
		return
	}

	d.reportPluginHealth(plugin, now, "healthy", result.Message)
}

func (d *Daemon) reportPluginHealth(plugin *pluginConnection, at time.Time, status, message string) {
	if !plugin.setHealth(status, message, at) {
		return
	}
	if status == "healthy" {
		d.logf("plugin health plugin=%s status=healthy", plugin.name)
	} else {
		d.logf("plugin health plugin=%s status=%s error=%s", plugin.name, status, providerLogValue(message))
	}
	d.publishFact(FactPluginHealthChanged, plugin.name, nil)
}
