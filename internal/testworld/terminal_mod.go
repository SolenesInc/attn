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
	"strings"
	"sync"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bridge/memnet"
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
	ctx      context.Context
	unload   context.CancelFunc
	client   *http.Client
	terminal string
	instance string
	working  bool
	held     []terminalModMessage
}

type terminalModMessage struct {
	ID        string          `json:"id"`
	Kind      string          `json:"kind"`
	Text      string          `json:"text"`
	UserWords bool            `json:"user_words"`
	Ring      json.RawMessage `json:"ring,omitempty"`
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
	mod := &terminalMod{ctx: ctx, unload: unload, terminal: string(term.Options.ID), instance: uuid.NewString()}
	mod.client = &http.Client{Transport: &http.Transport{DisableKeepAlives: true, DialContext: func(context.Context, string, string) (net.Conn, error) {
		return b.modSocket.dial(ctx)
	}}}
	term.mod = mod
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
		t.mod = nil
	}
}

func (t *Terminal) pollAsMod(mod *terminalMod) {
	next := "http://attn/claude/next?" + url.Values{"terminal": {mod.terminal}, "instance": {mod.instance}}.Encode()
	for mod.ctx.Err() == nil {
		request, err := http.NewRequestWithContext(mod.ctx, http.MethodGet, next, nil)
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
		switch {
		case response.StatusCode == http.StatusConflict:
			return
		case !given:
		case message.Kind == "compact":
			mod.post("/claude/compacted", map[string]any{"id": message.ID, "outcome": "compacted"})
		default:
			t.takeAsMod(mod, message)
		}
	}
}

func (t *Terminal) takeAsMod(mod *terminalMod, message terminalModMessage) {
	t.owner.mu.Lock()
	working := mod.working
	if working {
		mod.held = append(mod.held, message)
	}
	t.owner.mu.Unlock()
	if working {
		mod.ack(message, "held")
		return
	}
	t.submitAsMod(mod, message)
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
// daemon gives it, as the mod inside Claude Code holds input during a turn.
func (t *Terminal) TurnStarted() {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	if t.mod != nil {
		t.mod.working = true
	}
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
	mod.held, mod.working = rest, false
	t.owner.mu.Unlock()
	if len(prompt) > 0 {
		t.submitAsMod(mod, prompt...)
	}
}

func (mod *terminalMod) ack(message terminalModMessage, outcome string) {
	mod.post("/claude/ack", map[string]any{"id": message.ID, "outcome": outcome, "ring": message.Ring})
}

func (mod *terminalMod) post(path string, body map[string]any) {
	body["terminal"], body["instance"] = mod.terminal, mod.instance
	data, err := json.Marshal(body)
	if err != nil {
		return
	}
	request, err := http.NewRequestWithContext(mod.ctx, http.MethodPost, "http://attn"+path, bytes.NewReader(data))
	if err != nil {
		return
	}
	request.Header.Set("Content-Type", "application/json")
	if response, err := mod.client.Do(request); err == nil {
		response.Body.Close()
	}
}
