package main

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/creack/pty"
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/fakeclaudeapi"
)

const (
	hookCommand = "record-hook"
	// Claude Code 2.1.318-319 fired idle auto-compaction 54 min after the last main-thread request;
	// wait 2 min past that mark to confirm 2.1.353 does not compact while idle.
	idleCheckAfter = 54 * time.Minute
	skippedAfter   = idleCheckAfter + 2*time.Minute
	// Above Claude Code's 200,000-token idle-compaction minimum (docs/internal/harnesses/claude.md).
	largeContext = 245000
	bootDeadline = 60 * time.Second
	turnDeadline = 60 * time.Second
)

type hookEntry struct {
	Event   string          `json:"event"`
	At      time.Time       `json:"at"`
	Payload json.RawMessage `json:"payload"`
}

func recordHook(args []string) {
	if len(args) != 2 {
		fail("usage: fakeclaudeapi record-hook <event> <file>")
	}
	payload, err := io.ReadAll(os.Stdin)
	if err != nil || !json.Valid(payload) {
		payload = []byte("null")
	}
	line, _ := json.Marshal(hookEntry{Event: args[0], At: time.Now(), Payload: payload})
	file, err := os.OpenFile(args[1], os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		fail(err.Error())
	}
	defer file.Close()
	_, _ = file.Write(append(line, '\n'))
}

func readHooks(path string) []string {
	file, err := os.Open(path)
	if err != nil {
		return nil
	}
	defer file.Close()
	var hooks []string
	scanner := bufio.NewScanner(file)
	scanner.Buffer(nil, 1<<24)
	for scanner.Scan() {
		var entry hookEntry
		if json.Unmarshal(scanner.Bytes(), &entry) != nil {
			continue
		}
		var payload struct {
			Trigger string `json:"trigger"`
			Source  string `json:"source"`
		}
		_ = json.Unmarshal(entry.Payload, &payload)
		name := entry.Event
		if detail := payload.Trigger + payload.Source; detail != "" {
			name += ":" + detail
		}
		hooks = append(hooks, name)
	}
	return hooks
}

func hookCount(path, event string) int {
	n := 0
	for _, hook := range readHooks(path) {
		if strings.HasPrefix(hook, event) {
			n++
		}
	}
	return n
}

func awaitHook(path, event string, want int, deadline time.Duration) error {
	limit := time.Now().Add(deadline)
	for hookCount(path, event) < want {
		if time.Now().After(limit) {
			return fmt.Errorf("no %s within %s; hooks: %v", event, deadline, readHooks(path))
		}
		time.Sleep(200 * time.Millisecond)
	}
	return nil
}

func nonNotificationHooks(hooks []string) []string {
	var out []string
	for _, hook := range hooks {
		if !strings.HasPrefix(hook, "Notification") {
			out = append(out, hook)
		}
	}
	return out
}

func encodeHookSettings(self, hooksPath string) ([]byte, error) {
	hookSettings := map[string]any{}
	for _, event := range []string{"SessionStart", "UserPromptSubmit", "Stop", "StopFailure", "Notification", "PreCompact", "PostCompact"} {
		hookSettings[event] = []any{map[string]any{"hooks": []any{map[string]any{
			"type":    "command",
			"command": fmt.Sprintf("%q %s %s %q", self, hookCommand, event, hooksPath),
		}}}}
	}
	return json.Marshal(map[string]any{"hooks": hookSettings})
}

func startRefusingProxy() (*httptest.Server, []string) {
	proxy := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "egress refused", http.StatusForbidden)
	}))
	env := []string{
		"HTTPS_PROXY=" + proxy.URL, "HTTP_PROXY=" + proxy.URL,
		"https_proxy=" + proxy.URL, "http_proxy=" + proxy.URL,
		"NO_PROXY=127.0.0.1,localhost", "no_proxy=127.0.0.1,localhost",
	}
	return proxy, env
}

func baseEnv(config, modelURL string, proxyEnv []string) []string {
	env := []string{
		"HOME=" + os.Getenv("HOME"), "USER=" + os.Getenv("USER"), "LOGNAME=" + os.Getenv("USER"),
		"PATH=/usr/bin:/bin:/usr/sbin:/sbin", "SHELL=/bin/sh", "TERM=xterm-256color", "LANG=en_US.UTF-8",
		"CLAUDE_CONFIG_DIR=" + config, "ANTHROPIC_BASE_URL=" + modelURL, "ANTHROPIC_API_KEY=" + fakeclaudeapi.APIKey,
		"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1", "DISABLE_AUTOUPDATER=1", "ENABLE_PROMPT_CACHING_1H=1",
	}
	return append(env, proxyEnv...)
}

func confirmOneHourCache(model *fakeclaudeapi.Model) error {
	for _, raw := range model.Requests(nil) {
		var req struct {
			Path    string `json:"path"`
			Headers struct {
				Beta []string `json:"anthropic-beta"`
			} `json:"headers"`
			Body json.RawMessage `json:"body"`
		}
		if json.Unmarshal(raw, &req) != nil {
			continue
		}
		if !strings.HasSuffix(req.Path, "/v1/messages") {
			continue
		}
		if slices.Contains(req.Headers.Beta, "extended-cache-ttl-2025-04-11") && strings.Contains(string(req.Body), `"ttl":"1h"`) {
			return nil
		}
	}
	return fmt.Errorf("no /v1/messages request asked for a 1h cache (extended-cache-ttl-2025-04-11 and ttl: 1h)")
}

type terminalRun struct {
	model *fakeclaudeapi.Model
	hooks string
	input *os.File
}

func (r *terminalRun) prompt(text string) error {
	submitted := hookCount(r.hooks, "UserPromptSubmit")
	if _, err := r.input.WriteString(text); err != nil {
		return err
	}
	time.Sleep(500 * time.Millisecond)
	limit := time.Now().Add(turnDeadline)
	for hookCount(r.hooks, "UserPromptSubmit") == submitted {
		if time.Now().After(limit) {
			return fmt.Errorf("the prompt was not submitted within %s", turnDeadline)
		}
		if _, err := r.input.WriteString("\r"); err != nil {
			return err
		}
		time.Sleep(3 * time.Second)
	}
	return awaitHook(r.hooks, "Stop", hookCount(r.hooks, "UserPromptSubmit"), turnDeadline)
}

func checkTerminal(root, claude, self string) error {
	dir := filepath.Join(root, "terminal")
	work, config := filepath.Join(dir, "work"), filepath.Join(dir, "config")
	if err := fakeclaudeapi.WriteClaudeConfig(claude, config, work); err != nil {
		return err
	}
	proxy, proxyEnv := startRefusingProxy()
	defer proxy.Close()
	model := fakeclaudeapi.New()
	model.Server = httptest.NewServer(model)
	defer model.Close()
	model.SetContextTokens(largeContext)
	model.RecordRequests()

	hooks := filepath.Join(dir, "hooks.jsonl")
	encoded, err := encodeHookSettings(self, hooks)
	if err != nil {
		return err
	}
	command := exec.Command(claude, "--setting-sources", "project,local", "--settings", string(encoded), "--model", "opus", "--effort", "low")
	command.Dir = work
	command.Env = baseEnv(config, model.URL, proxyEnv)
	terminal, err := pty.StartWithSize(command, &pty.Winsize{Rows: 40, Cols: 120})
	if err != nil {
		return err
	}
	go func() { _, _ = io.Copy(io.Discard, terminal) }()
	defer func() {
		_ = command.Process.Kill()
		_, _ = command.Process.Wait()
		_ = terminal.Close()
	}()

	r := &terminalRun{model: model, hooks: hooks, input: terminal}
	if err := awaitHook(r.hooks, "SessionStart:startup", 1, bootDeadline); err != nil {
		return err
	}
	time.Sleep(3 * time.Second)
	if err := r.prompt("say hello"); err != nil {
		return err
	}
	if err := confirmOneHourCache(model); err != nil {
		return err
	}
	lastRequest := model.LastRequestAt()
	before := len(readHooks(r.hooks))
	wait := time.Until(lastRequest.Add(skippedAfter))
	fmt.Printf("terminal: turn 1 done (1h cache confirmed); waiting %s\n", wait.Round(time.Second))
	time.Sleep(wait)

	if got := nonNotificationHooks(readHooks(r.hooks)[before:]); len(got) > 0 {
		return fmt.Errorf("hooks after the turn were %v; want none", got)
	}
	if count := model.CompactCount(); count != 0 {
		return fmt.Errorf("the model saw %d compact requests; want 0", count)
	}
	mark := model.Mark()
	if err := r.prompt("say hello again"); err != nil {
		return err
	}
	if !slices.ContainsFunc(model.Prompts()[mark:], func(prompt string) bool { return strings.Contains(prompt, "say hello again") }) {
		return fmt.Errorf("the model did not see the prompt after the idle wait")
	}
	return nil
}

type streamCollector struct {
	mu      sync.Mutex
	kinds   []string
	results int
	err     error
	changed chan struct{}
}

func newStreamCollector() *streamCollector {
	return &streamCollector{changed: make(chan struct{})}
}

func (c *streamCollector) record(kind string) {
	c.mu.Lock()
	c.kinds = append(c.kinds, kind)
	if kind == "result" {
		c.results++
	}
	close(c.changed)
	c.changed = make(chan struct{})
	c.mu.Unlock()
}

func (c *streamCollector) finish(err error) {
	c.mu.Lock()
	c.err = err
	close(c.changed)
	c.changed = make(chan struct{})
	c.mu.Unlock()
}

func (c *streamCollector) count() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return len(c.kinds)
}

func (c *streamCollector) since(n int) []string {
	c.mu.Lock()
	defer c.mu.Unlock()
	if n >= len(c.kinds) {
		return nil
	}
	return append([]string(nil), c.kinds[n:]...)
}

func (c *streamCollector) awaitResult(want int, done <-chan struct{}, deadline time.Duration) error {
	timer := time.NewTimer(deadline)
	defer timer.Stop()
	for {
		c.mu.Lock()
		got, err, ch := c.results, c.err, c.changed
		c.mu.Unlock()
		if got >= want {
			return nil
		}
		if err != nil {
			return err
		}
		select {
		case <-ch:
		case <-done:
			c.mu.Lock()
			err = c.err
			c.mu.Unlock()
			if err != nil {
				return err
			}
			return fmt.Errorf("stream ended before result %d", want)
		case <-timer.C:
			return fmt.Errorf("no result %d within %s", want, deadline)
		}
	}
}

func messageKind(m claudesdk.Message) (string, bool) {
	var head struct {
		Type      string `json:"type"`
		Subtype   string `json:"subtype"`
		HookEvent string `json:"hook_event"`
	}
	if json.Unmarshal(m.Raw, &head) != nil {
		return "unknown", true
	}
	if head.Type == "system" && (head.Subtype == "hook_started" || head.Subtype == "hook_response") && head.HookEvent == "Notification" {
		return "", false
	}
	if head.Subtype != "" && head.Type != "result" {
		return head.Type + "/" + head.Subtype, true
	}
	return head.Type, true
}

func checkStreamJSON(root, claude, self string) error {
	dir := filepath.Join(root, "stream-json")
	work, config := filepath.Join(dir, "work"), filepath.Join(dir, "config")
	if err := fakeclaudeapi.WriteClaudeConfig(claude, config, work); err != nil {
		return err
	}
	proxy, proxyEnv := startRefusingProxy()
	defer proxy.Close()
	model := fakeclaudeapi.New()
	model.Server = httptest.NewServer(model)
	defer model.Close()
	model.SetContextTokens(largeContext)
	model.RecordRequests()

	hooks := filepath.Join(dir, "hooks.jsonl")
	encoded, err := encodeHookSettings(self, hooks)
	if err != nil {
		return err
	}
	env := append(baseEnv(config, model.URL, proxyEnv),
		"CLAUDE_CODE_ENTRYPOINT=attn",
		"CLAUDE_CODE_ARTIFACT=0",
	)
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	warm, err := query.Startup(ctx, query.StartupParams{
		Options: claudesdk.Options{
			PathToClaudeCodeExecutable: claudesdk.Value(claude),
			Cwd:                        claudesdk.Value(work),
			Env:                        env,
			Model:                      claudesdk.Value("opus"),
			Effort:                     claudesdk.Value("low"),
			IncludePartialMessages:     claudesdk.Value(true),
			SettingSources:             claudesdk.Value([]claudesdk.SettingSource{claudesdk.SettingSourceProject, claudesdk.SettingSourceLocal}),
			Settings:                   claudesdk.Value(claudesdk.SettingsOption(encoded)),
		},
		InitializeTimeout: bootDeadline,
	})
	if err != nil {
		return fmt.Errorf("startup: %w", err)
	}
	prompts := make(chan claudesdk.UserMessage, 2)
	q := warm.Query(query.Messages(prompts))
	defer func() {
		q.Close()
		<-q.Done()
	}()

	collector := newStreamCollector()
	go func() {
		var readErr error
		for msg, err := range q.Messages() {
			if err != nil {
				readErr = err
				break
			}
			if kind, keep := messageKind(msg); keep {
				collector.record(kind)
			}
		}
		collector.finish(readErr)
	}()

	prompts <- claudesdk.StringPrompt("say hello")
	if err := collector.awaitResult(1, q.Done(), turnDeadline); err != nil {
		return fmt.Errorf("turn 1: %w", err)
	}
	if err := awaitHook(hooks, "Stop", 1, turnDeadline); err != nil {
		return err
	}
	if err := confirmOneHourCache(model); err != nil {
		return err
	}
	lastRequest := model.LastRequestAt()
	beforeHooks := len(readHooks(hooks))
	beforeMsgs := collector.count()
	wait := time.Until(lastRequest.Add(skippedAfter))
	fmt.Printf("stream-json: turn 1 done (1h cache confirmed); waiting %s\n", wait.Round(time.Second))

	timer := time.NewTimer(wait)
	defer timer.Stop()
	select {
	case <-q.Done():
		return fmt.Errorf("stream-json process exited while idle: %v", q.Err())
	case <-timer.C:
	}

	if got := nonNotificationHooks(readHooks(hooks)[beforeHooks:]); len(got) > 0 {
		return fmt.Errorf("hooks after the turn were %v; want none", got)
	}
	if got := collector.since(beforeMsgs); len(got) > 0 {
		return fmt.Errorf("stdout frames while idle were %v; want none", got)
	}
	if count := model.CompactCount(); count != 0 {
		return fmt.Errorf("the model saw %d compact requests; want 0", count)
	}
	mark := model.Mark()
	prompts <- claudesdk.StringPrompt("say hello again")
	if err := collector.awaitResult(2, q.Done(), turnDeadline); err != nil {
		return fmt.Errorf("turn 2: %w", err)
	}
	if !slices.ContainsFunc(model.Prompts()[mark:], func(prompt string) bool { return strings.Contains(prompt, "say hello again") }) {
		return fmt.Errorf("the model did not see the prompt after the idle wait")
	}
	close(prompts)
	return nil
}

type idleCheck struct {
	name string
	run  func(root, claude, self string) error
}

var idleChecks = []idleCheck{
	{name: "terminal", run: checkTerminal},
	{name: "stream-json", run: checkStreamJSON},
}

func checkIdle() {
	claude, err := exec.LookPath("claude")
	if err != nil {
		fail("claude is not on PATH")
	}
	version, err := exec.Command(claude, "--version").Output()
	if err != nil {
		fail(err.Error())
	}
	self, err := os.Executable()
	if err != nil {
		fail(err.Error())
	}
	root, err := os.MkdirTemp("", "claude-idle-check-")
	if err != nil {
		fail(err.Error())
	}
	defer os.RemoveAll(root)
	fmt.Printf("claude %s: checking idle compaction; this takes about %s\n", strings.TrimSpace(string(version)), skippedAfter+2*time.Minute)
	results := make([]error, len(idleChecks))
	var wg sync.WaitGroup
	for i, c := range idleChecks {
		wg.Add(1)
		go func() {
			defer wg.Done()
			results[i] = c.run(root, claude, self)
		}()
	}
	wg.Wait()
	failed := false
	for i, c := range idleChecks {
		if results[i] != nil {
			failed = true
			fmt.Printf("FAIL %s: %v\n", c.name, results[i])
			continue
		}
		fmt.Printf("ok   %s\n", c.name)
	}
	if failed {
		fmt.Println("Real Claude no longer matches docs/internal/harnesses/claude.md. Update the doc, the fake API and attn's handling together.")
		os.RemoveAll(root)
		os.Exit(1)
	}
}
