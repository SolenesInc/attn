package testworld

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net"
	"net/http"
	"net/url"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bridge/memnet"
	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/ptybackend"
)

const (
	terminalModSocketVar = "ATTN_CLAUDE_MOD_SOCKET"
	terminalModDirFlag   = "--plugin-dir"
)

type terminalModSocket struct {
	mu       sync.Mutex
	listener *memnet.Listener
	reopened chan struct{}
}

// ListenAgentSocket opens the in-memory socket on which the Claude mods of these terminals reach the daemon. A mod that
// loses the socket polls again once the next daemon opens it.
func (b *Terminals) ListenAgentSocket(string) (net.Listener, error) {
	socket := &b.modSocket
	socket.mu.Lock()
	defer socket.mu.Unlock()
	socket.listener = memnet.Listen()
	close(socket.reopened)
	socket.reopened = make(chan struct{})
	return socket.listener, nil
}

// DaemonListening tells the Claude mods of terminals that serve a daemon program that the program listens on its agent
// socket again, as ListenAgentSocket does for a daemon in the test's process. A mod that loses the socket polls again then,
// and the terminals hold the clock whenever the daemon of process pid does not have a mod's poll waiting.
func (b *Terminals) DaemonListening(pid int) {
	b.mu.Lock()
	b.daemonPID = pid
	for _, term := range b.terminals {
		if term.mod != nil {
			b.holdWhileAwayLocked(term.mod)
		}
	}
	b.mu.Unlock()
	socket := &b.modSocket
	socket.mu.Lock()
	defer socket.mu.Unlock()
	close(socket.reopened)
	socket.reopened = make(chan struct{})
}

func (b *Terminals) holdWhileAwayLocked(mod *terminalMod) {
	if b.clock == nil || b.daemonPID == 0 {
		return
	}
	mod.stopHolding()
	mod.stopHolding = b.clock.HoldBetweenReceipts("the Claude mod of terminal "+mod.terminal+" polling again", b.daemonPID, claudemod.AwayReceipt(mod.instance), claudemod.WaitingReceipt(mod.instance))
}

func (s *terminalModSocket) dialPath(ctx context.Context, path string) (net.Conn, error) {
	for {
		s.mu.Lock()
		reopened := s.reopened
		s.mu.Unlock()
		conn, err := (&net.Dialer{}).DialContext(ctx, "unix", path)
		if err == nil || ctx.Err() != nil {
			return conn, err
		}
		select {
		case <-reopened:
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	}
}

func (s *terminalModSocket) dial(ctx context.Context) (net.Conn, error) {
	for {
		s.mu.Lock()
		listener, reopened := s.listener, s.reopened
		s.mu.Unlock()
		if listener != nil {
			conn, err := listener.Dial(ctx)
			if !errors.Is(err, net.ErrClosed) {
				return conn, err
			}
		}
		select {
		case <-reopened:
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	}
}

type terminalMod struct {
	ctx         context.Context
	unload      context.CancelFunc
	stopHolding func()
	client      *http.Client
	terminal    string
	instance    string
	working     bool
	turn        int
	holdEnded   bool
	held        []terminalModMessage
	back        []terminalModMessage
}

type terminalModMessage struct {
	ID        string          `json:"id"`
	Kind      string          `json:"kind"`
	Text      string          `json:"text"`
	UserWords bool            `json:"user_words"`
	Turn      string          `json:"turn,omitempty"`
	Ring      json.RawMessage `json:"ring,omitempty"`
}

func terminalModSocketOf(opts ptybackend.SpawnOptions) string {
	for _, pair := range opts.AgentEnv {
		if socket, ok := strings.CutPrefix(pair, terminalModSocketVar+"="); ok {
			return socket
		}
	}
	return ""
}

func launchedWithClaudeMod(opts ptybackend.SpawnOptions) bool {
	return slices.Contains(opts.AgentArgv, terminalModDirFlag) && slices.ContainsFunc(opts.AgentEnv, func(pair string) bool {
		return strings.HasPrefix(pair, terminalModSocketVar+"=")
	})
}

func (b *Terminals) loadModLocked(term *Terminal) {
	if term.mod != nil || !term.running || !launchedWithClaudeMod(term.Options) {
		return
	}
	ctx, unload := context.WithCancel(context.Background())
	mod := &terminalMod{ctx: ctx, unload: unload, stopHolding: func() {}, terminal: string(term.Options.ID), instance: uuid.NewString()}
	dial := func(context.Context, string, string) (net.Conn, error) { return b.modSocket.dial(ctx) }
	if b.served {
		path := terminalModSocketOf(term.Options)
		dial = func(context.Context, string, string) (net.Conn, error) { return b.modSocket.dialPath(ctx, path) }
	}
	mod.client = &http.Client{Transport: &http.Transport{DisableKeepAlives: true, DialContext: dial}}
	term.mod = mod
	b.holdWhileAwayLocked(mod)
	go term.pollAsMod(mod)
}

// StartNextClaudeLate keeps the Claude of the next terminal spawned from running its mod until ClaudeStarted, for a test
// of the time between a terminal's start and its Claude Code's. Every other Claude runs its mod from the spawn.
func (b *Terminals) StartNextClaudeLate() {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.nextClaudeLate = true
}

// ClaudeStarted starts the mod of a terminal spawned after StartNextClaudeLate.
func (t *Terminal) ClaudeStarted() {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	t.owner.loadModLocked(t)
}

func (t *Terminal) unloadModLocked() {
	if t.mod != nil {
		t.mod.unload()
		t.mod.stopHolding()
		t.mod = nil
	}
}

func (t *Terminal) pollAsMod(mod *terminalMod) {
	for mod.ctx.Err() == nil {
		t.sendGivenBackAsMod(mod)
		query := url.Values{"terminal": {mod.terminal}, "instance": {mod.instance}}
		t.owner.mu.Lock()
		if mod.working {
			query.Set("turn", strconv.Itoa(mod.turn))
		}
		t.owner.mu.Unlock()
		request, err := http.NewRequestWithContext(mod.ctx, http.MethodGet, "http://attn/claude/next?"+query.Encode(), nil)
		if err != nil {
			return
		}
		response, err := mod.client.Do(request)
		if err != nil {
			continue
		}
		var message terminalModMessage
		given := response.StatusCode == http.StatusOK && json.NewDecoder(response.Body).Decode(&message) == nil
		response.Body.Close()
		if response.StatusCode == http.StatusConflict {
			return
		}
		if given {
			t.takeAsMod(mod, message)
		}
	}
}

func (t *Terminal) takeAsMod(mod *terminalMod, message terminalModMessage) {
	switch message.Kind {
	case "compact":
		mod.post("/claude/compacted", map[string]any{"id": message.ID, "outcome": "compacted"})
	case "end_hold":
		t.endHoldAsMod(mod, message.Turn)
	default:
		t.takeInputAsMod(mod, message)
	}
}

func (t *Terminal) takeInputAsMod(mod *terminalMod, message terminalModMessage) {
	t.owner.mu.Lock()
	working, forTyping := mod.working, mod.working && mod.holdEnded && message.UserWords
	if working && !forTyping {
		mod.held = append(mod.held, message)
	}
	t.owner.mu.Unlock()
	switch {
	case forTyping:
		mod.ack(message, "for_typing")
	case working:
		mod.ack(message, "held")
	default:
		t.submitAsMod(mod, message)
	}
}

func (t *Terminal) endHoldAsMod(mod *terminalMod, turn string) {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	if !mod.working || turn != strconv.Itoa(mod.turn) {
		return
	}
	mod.holdEnded = true
	var kept []terminalModMessage
	for _, message := range mod.held {
		if message.UserWords {
			message.Turn = "steer"
			mod.back = append(mod.back, message)
		} else {
			kept = append(kept, message)
		}
	}
	mod.held = kept
}

func (t *Terminal) sendGivenBackAsMod(mod *terminalMod) {
	t.owner.mu.Lock()
	back := slices.Clone(mod.back)
	t.owner.mu.Unlock()
	if len(back) == 0 {
		return
	}
	var answer struct {
		Settled []string `json:"settled"`
	}
	if !mod.postFor("/claude/return", map[string]any{"returns": back}, &answer) {
		return
	}
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	mod.back = slices.DeleteFunc(mod.back, func(message terminalModMessage) bool { return slices.Contains(answer.Settled, message.ID) })
}

func (t *Terminal) submitAsMod(mod *terminalMod, messages ...terminalModMessage) {
	texts := make([]string, 0, len(messages))
	for _, message := range messages {
		texts = append(texts, message.Text)
	}
	prompt := strings.Join(texts, "\n\n")
	t.owner.mu.Lock()
	t.submitted = append(t.submitted, prompt)
	t.paintLocked(terminalComposer + prompt)
	notify := t.onSubmit
	t.owner.mu.Unlock()
	if notify != nil {
		notify(prompt)
	}
	for _, message := range messages {
		mod.ack(message, "submitted")
	}
}

// HeldByMod is the text of each input the terminal's Claude mod holds for the end of its Claude's turn.
func (t *Terminal) HeldByMod() []string {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	if t.mod == nil {
		return nil
	}
	held := make([]string, 0, len(t.mod.held))
	for _, message := range t.mod.held {
		held = append(held, message.Text)
	}
	return held
}

// TurnStarted tells the terminal's Claude mod that its Claude took a prompt. Until TurnEnded, the mod holds what the
// daemon gives it, as the mod inside Claude Code holds input during a turn, and gives the user's words back for typing
// once the daemon tells it to end that hold. A prompt Claude takes during a turn joins that turn.
func (t *Terminal) TurnStarted() {
	t.owner.mu.Lock()
	mod := t.mod
	if mod == nil || mod.working {
		t.owner.mu.Unlock()
		return
	}
	mod.working = true
	mod.turn++
	turn := mod.turn
	t.owner.mu.Unlock()
	mod.reportTurn(turn, true)
}

// ReportTurnEnd has the terminal's Claude mod report the end of its Claude's turn, as the mod inside Claude Code does at
// a Stop no hook refused: with the transcript Claude named, its background tasks as Claude lists them, and its crons.
func (t *Terminal) ReportTurnEnd(transcript string, backgroundTasks []map[string]string, sessionCrons int) {
	t.owner.mu.Lock()
	mod := t.mod
	t.owner.mu.Unlock()
	if mod == nil {
		return
	}
	mod.post("/claude/stop", map[string]any{
		"transcript_path": transcript, "background_tasks": backgroundTasks, "session_crons": make([]struct{}, sessionCrons),
	})
}

// TurnEnded tells the terminal's Claude mod that its Claude reported its Stop. The mod submits what it held as the next
// prompt, the user's words before the rest.
func (t *Terminal) TurnEnded() {
	t.owner.mu.Lock()
	mod := t.mod
	if mod == nil {
		t.owner.mu.Unlock()
		return
	}
	asUser := slices.ContainsFunc(mod.held, func(message terminalModMessage) bool { return message.UserWords })
	var prompt, rest []terminalModMessage
	for _, message := range mod.held {
		if message.UserWords == asUser {
			prompt = append(prompt, message)
		} else {
			rest = append(rest, message)
		}
	}
	turn, ended := mod.turn, mod.working
	mod.held, mod.working, mod.holdEnded = rest, false, false
	t.owner.mu.Unlock()
	if ended {
		mod.reportTurn(turn, false)
	}
	if len(prompt) > 0 {
		t.submitAsMod(mod, prompt...)
	}
}

func (mod *terminalMod) ack(message terminalModMessage, outcome string) {
	mod.post("/claude/ack", map[string]any{"id": message.ID, "outcome": outcome, "ring": message.Ring})
}

func (mod *terminalMod) reportTurn(turn int, running bool) {
	mod.post("/claude/turn", map[string]any{"turn": strconv.Itoa(turn), "running": running})
}

func (mod *terminalMod) post(path string, body map[string]any) {
	mod.postFor(path, body, nil)
}

func (mod *terminalMod) postFor(path string, body map[string]any, answer any) bool {
	body["terminal"], body["instance"] = mod.terminal, mod.instance
	data, err := json.Marshal(body)
	if err != nil {
		return false
	}
	request, err := http.NewRequestWithContext(mod.ctx, http.MethodPost, "http://attn"+path, bytes.NewReader(data))
	if err != nil {
		return false
	}
	request.Header.Set("Content-Type", "application/json")
	response, err := mod.client.Do(request)
	if err != nil {
		return false
	}
	defer response.Body.Close()
	return answer == nil || json.NewDecoder(response.Body).Decode(answer) == nil
}
