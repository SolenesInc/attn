package chat

import (
	"context"
	"path/filepath"
	"slices"
	"strconv"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

type reconcileTestHost struct {
	*stubHost
	settings   map[string]string
	loginEnv   []string
	chatTools  *harness.AgentTools
	pluginMCP  []harness.MCPServer
	replied    []harness.SessionID
	prompts    []harness.Prompt
	usageCalls int
}

func (h *reconcileTestHost) Setting(s *setting.Setting) string {
	if v, ok := h.settings[s.Key]; ok {
		return v
	}
	return h.stubHost.Setting(s)
}

func (h *reconcileTestHost) LoginEnv() []string { return slices.Clone(h.loginEnv) }

func (h *reconcileTestHost) ChatTools(harness.SessionID) (harness.AgentTools, bool) {
	if h.chatTools == nil {
		return harness.AgentTools{}, false
	}
	return *h.chatTools, true
}

func (h *reconcileTestHost) PluginMCPServers() []harness.MCPServer {
	return slices.Clone(h.pluginMCP)
}

func (h *reconcileTestHost) Events() harness.Events { return reconcileTestEvents{h: h} }

type reconcileTestEvents struct {
	*stubEvents
	h *reconcileTestHost
}

func (e reconcileTestEvents) Replied(s harness.SessionID) {
	e.h.replied = append(e.h.replied, s)
}

func (e reconcileTestEvents) Prompt(_ harness.Reporter, _ time.Time, p harness.Prompt) {
	e.h.prompts = append(e.h.prompts, p)
}

func (e reconcileTestEvents) Usage(harness.SessionID, string, bool, []sessioncost.Observation) {
	e.h.usageCalls++
}

func TestCanonicalToolsAssemblyAndHashEnvExpansionParity(t *testing.T) {
	dir := t.TempDir()
	log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	base := &stubHost{clock: stepclock.New(), life: stubLife{ctx: ctx}, events: &stubEvents{}}
	host := &reconcileTestHost{
		stubHost: base,
		settings: map[string]string{},
		loginEnv: []string{"API_TOKEN=secret-v1", "STDIO_SECRET=local-v1"},
		chatTools: &harness.AgentTools{
			Name:       "attn",
			URL:        "http://127.0.0.1:9999/mcp",
			Credential: "cred-1",
		},
		pluginMCP: []harness.MCPServer{
			{Name: "zebra", Command: "/bin/zebra", Args: []string{"--stdio"}, Env: map[string]string{"KEY": "${STDIO_SECRET}", "STATIC": "ok"}},
			{Name: "attn", URL: "https://ignored.example"},
			{Name: "", URL: "https://ignored-empty.example"},
			{Name: "alpha", URL: "https://alpha.example/mcp", Headers: map[string]string{"Authorization": "Bearer ${API_TOKEN}", "X-Static": "1"}},
			{Name: "incomplete"},
		},
	}

	def := chatdef.Definition{
		Protocol:  chatdef.ACP,
		Harness:   harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
		HTTPTools: true,
	}
	h := New(def, host, Deps{Log: func() (*chatlog.Log, error) { return log, nil }}, func(*Chat) Mapper { return &stubMapper{} })
	c, err := h.chat("s-tools")
	if err != nil {
		t.Fatal(err)
	}

	tools := c.Tools()
	if !tools.HasAttn() || tools.Attn.URL != "http://127.0.0.1:9999/mcp" {
		t.Fatalf("Attn tools = %+v, want attn HTTP server", tools.Attn)
	}
	if len(tools.Plugins) != 2 || tools.Plugins[0].Name != "alpha" || tools.Plugins[1].Name != "zebra" {
		t.Fatalf("plugins = %+v, want sorted [alpha, zebra]", tools.Plugins)
	}
	if got := tools.Plugins[0].Headers["Authorization"]; got != "Bearer ${API_TOKEN}" {
		t.Fatalf("alpha raw header = %q, want unexpanded template", got)
	}
	if got := tools.Plugins[0].ExpandedHeaders["Authorization"]; got != "Bearer secret-v1" {
		t.Fatalf("alpha expanded header = %q, want Bearer secret-v1", got)
	}
	if got := tools.Plugins[1].Env["KEY"]; got != "${STDIO_SECRET}" {
		t.Fatalf("zebra raw env = %q, want unexpanded template", got)
	}
	if got := tools.Plugins[1].ExpandedEnv["KEY"]; got != "local-v1" {
		t.Fatalf("zebra expanded env = %q, want local-v1", got)
	}

	hash1 := c.toolsHash()
	if hash1 == "" {
		t.Fatal("toolsHash = empty, want non-empty hash")
	}
	if hash1Again := c.toolsHash(); hash1Again != hash1 {
		t.Fatalf("toolsHash drifted with unchanged inputs: %q != %q", hash1Again, hash1)
	}

	host.loginEnv = []string{"API_TOKEN=secret-v2", "STDIO_SECRET=local-v1"}
	hash2 := c.toolsHash()
	if hash2 == hash1 {
		t.Fatalf("toolsHash did not change when expanded HTTP header env value changed (%q)", hash2)
	}

	host.loginEnv = []string{"API_TOKEN=secret-v2", "STDIO_SECRET=local-v2"}
	hash3 := c.toolsHash()
	if hash3 == hash2 {
		t.Fatalf("toolsHash did not change when expanded stdio env value changed (%q)", hash3)
	}

	noHTTPDef := def
	noHTTPDef.HTTPTools = false
	hNoHTTP := New(noHTTPDef, host, Deps{Log: func() (*chatlog.Log, error) { return log, nil }}, func(*Chat) Mapper { return &stubMapper{} })
	cNoHTTP, err := hNoHTTP.chat("s-nohttp")
	if err != nil {
		t.Fatal(err)
	}
	noHTTPTools := cNoHTTP.Tools()
	if noHTTPTools.HasAttn() || len(noHTTPTools.Plugins) != 1 || noHTTPTools.Plugins[0].Name != "zebra" {
		t.Fatalf("no-HTTP tools = %+v, want only stdio plugin zebra", noHTTPTools)
	}

	host.chatTools = nil
	host.pluginMCP = nil
	if emptyHash := c.toolsHash(); emptyHash != "" {
		t.Fatalf("toolsHash with no exe/env/tools = %q, want empty", emptyHash)
	}
}

func TestAChangeToTheMapAChatCarriesAtLaunchDriftsItsTools(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	const endpoint = "http://127.0.0.1:9999/mcp"
	for _, tc := range []struct {
		name, offered, url string
	}{
		{"a map to carry", "- Read a seed: seed_show", endpoint + "?map=launch"},
		{"no map to carry", "", endpoint},
	} {
		t.Run(tc.name, func(t *testing.T) {
			host := &reconcileTestHost{
				stubHost:  &stubHost{clock: stepclock.New(), life: stubLife{ctx: t.Context()}, events: &stubEvents{}},
				chatTools: &harness.AgentTools{Name: "attn", URL: endpoint, Credential: "cred-1", Instructions: tc.offered},
			}
			def := chatdef.Definition{Protocol: chatdef.ACP, Harness: harness.Harness{ID: "test-acp", DisplayName: "Test ACP"}, HTTPTools: true, MapAtLaunch: true}
			c, err := New(def, host, Deps{Log: func() (*chatlog.Log, error) { return log, nil }}, func(*Chat) Mapper { return &stubMapper{} }).chat("s-map")
			if err != nil {
				t.Fatal(err)
			}
			tools := c.Tools()
			if tools.Attn.URL != tc.url || tools.Attn.Instructions != "" || tools.LaunchMap != tc.offered {
				t.Fatalf("the chat's tools are at %s, serving %q with %q at launch", tools.Attn.URL, tools.Attn.Instructions, tools.LaunchMap)
			}
			before := c.toolsHash()
			if again := c.toolsHash(); again != before {
				t.Fatalf("an unchanged map drifted the tools from %q to %q", before, again)
			}
			host.chatTools.Instructions += "\n- Make a bot: bot_new"
			if c.toolsHash() == before {
				t.Fatal("a new row left the tools as they were")
			}
		})
	}
}

func TestTailSyncAndTurnPumpOrchestration(t *testing.T) {
	dir := t.TempDir()
	log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	clock := stepclock.New()
	base := &stubHost{clock: clock, life: stubLife{ctx: ctx}, events: &stubEvents{}}
	host := &reconcileTestHost{stubHost: base, settings: map[string]string{}}
	def := chatdef.Definition{Protocol: chatdef.ACP, Harness: harness.Harness{ID: "test-acp", DisplayName: "Test ACP"}}
	h := New(def, host, Deps{Log: func() (*chatlog.Log, error) { return log, nil }}, func(*Chat) Mapper { return &stubMapper{} })
	c, err := h.chat("s-tail")
	if err != nil {
		t.Fatal(err)
	}

	agentID := "a-1"
	if _, held, err := c.Log().Hold(ctx, def.ID()); err != nil || !held {
		t.Fatalf("Hold = (%v, %v), want held", held, err)
	}
	if _, err := c.Log().Commit(ctx, chatlog.Batch{
		Entries: []chatlog.Change{
			chatlog.Add{ID: "u/0", Data: chatlog.User{Input: "0", Author: Person(), Text: "prior", At: 1}},
			chatlog.Add{ID: CallID(agentID, "t1"), Data: chatlog.Call{Tool: chatlog.ToolExecute, Name: "exec", Status: chatlog.CallRunning, Task: "bg-1"}},
			chatlog.Add{ID: "cmds/init", Data: chatlog.Notice{Event: chatlog.NoticeCommands, Commands: &chatlog.SlashCommands{Harness: string(def.ID()), Items: []chatlog.SlashCommand{{Name: "help"}}}}},
		},
	}); err != nil {
		t.Fatal(err)
	}

	head, err := c.Log().Head(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var tail Tail
	var turn Turn
	if err := tail.Sync(ctx, c, agentID, head.Position, &turn, TailOptions{OpenOnOutput: true, LoadRunningCalls: true}); err != nil {
		t.Fatal(err)
	}
	if !turn.Open {
		t.Fatal("tail initial load did not mark turn open for unfinished User entry")
	}
	if !tail.HasActiveBackground(agentID) {
		t.Fatal("tail initial load did not recover running background call")
	}
	if unret := tail.Unreturned(agentID); !slices.Equal(unret, []string{CallID(agentID, "t1")}) {
		t.Fatalf("Unreturned = %v, want [%s]", unret, CallID(agentID, "t1"))
	}

	if _, err := c.Log().Commit(ctx, chatlog.Batch{
		Entries: []chatlog.Change{
			chatlog.Set{ID: CallID(agentID, "t1"), Data: chatlog.Call{Tool: chatlog.ToolExecute, Name: "exec", Status: chatlog.CallDone, Task: "bg-1"}},
			chatlog.Add{ID: "end/1", Data: chatlog.End{Outcome: chatlog.Answered, Harness: string(def.ID()), At: 2}},
		},
	}); err != nil {
		t.Fatal(err)
	}
	head, err = c.Log().Head(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err := tail.Sync(ctx, c, agentID, head.Position, &turn, TailOptions{OpenOnOutput: true, LoadRunningCalls: true}); err != nil {
		t.Fatal(err)
	}
	if turn.Open {
		t.Fatal("turn stayed open after observing Answered End")
	}
	if tail.HasActiveBackground(agentID) {
		t.Fatal("HasActiveBackground remained true after call finished")
	}
	if len(host.replied) != 1 || host.replied[0] != "s-tail" {
		t.Fatalf("Replied events = %v, want [s-tail]", host.replied)
	}

	agent := Agent{ID: agentID}
	c.mu.Lock()
	c.agent = &agent
	c.mu.Unlock()
	stored := []chatlog.Input{
		{ID: "q1", Author: Person(), Text: "queued", Turn: harness.Queue},
		{ID: "i1", Author: Person(), Text: "urgent", Turn: harness.Interrupt},
	}
	st := &Step{
		Head:    head,
		Desired: chatlog.Desired{Harness: def.ID(), InstructionsVersion: 1},
		Applied: chatlog.Applied{Agent: agentID, Harness: def.ID(), Instructed: true, InstructionsVersion: 1},
		Agent:   agent,
		chat:    c,
		clock:   clock,
	}
	var sentText string
	var sentPlan ReconcilePlan
	if err := turn.Pump(ctx, st, &stored, PumpOptions{
		Ready: true,
		Reconcile: func(Drift, bool, bool) (ReconcilePlan, error) {
			return ReconcilePlan{Action: InjectPrompt, Instructions: "be brief"}, nil
		},
		Send: func(in chatlog.Input, plan ReconcilePlan, _ string) error {
			sentText = in.Text
			sentPlan = plan
			return nil
		},
	}); err != nil {
		t.Fatal(err)
	}
	if sentText != "urgent" || sentPlan.Action != InjectPrompt || sentPlan.Instructions != "be brief" {
		t.Fatalf("Pump sent (%q, %+v), want interrupt input 'urgent' with InjectPrompt", sentText, sentPlan)
	}
	if len(stored) != 1 || stored[0].ID != "q1" {
		t.Fatalf("remaining stored = %+v, want [q1]", stored)
	}
	if !turn.Open || len(host.prompts) != 1 || host.prompts[0].Text != "urgent" {
		t.Fatalf("post-pump state: open=%v prompts=%+v", turn.Open, host.prompts)
	}
}

func TestTailLoadMultiPageDoesNotSkipConcurrentCommit(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chat.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	clock := stepclock.New()
	base := &stubHost{clock: clock, life: stubLife{ctx: ctx}, events: &stubEvents{}}
	host := &reconcileTestHost{stubHost: base, settings: map[string]string{}}
	def := chatdef.Definition{Protocol: chatdef.ACP, Harness: harness.Harness{ID: "test-acp", DisplayName: "Test ACP"}}
	h := New(def, host, Deps{Log: func() (*chatlog.Log, error) { return log, nil }}, func(*Chat) Mapper { return &stubMapper{} })
	c, err := h.chat("s-tail-multipage")
	if err != nil {
		t.Fatal(err)
	}
	if _, held, err := c.Log().Hold(ctx, def.ID()); err != nil || !held {
		t.Fatalf("Hold = (%v, %v), want held", held, err)
	}

	entries := make([]chatlog.Change, 0, PageSize+6)
	for i := 0; i < PageSize+2; i++ {
		entries = append(entries, chatlog.Add{
			ID:   "m-" + strconv.Itoa(i),
			Data: chatlog.Assistant{Text: "chunk"},
		})
	}
	entries = append(entries, chatlog.Add{
		ID:   "u-1",
		Data: chatlog.User{Input: "1", Author: Person(), Text: "start", At: 1},
	})
	headBefore, err := c.Log().Commit(ctx, chatlog.Batch{Entries: entries})
	if err != nil {
		t.Fatal(err)
	}

	var tail Tail
	var turn Turn
	committedConcurrent := false
	var headAfterConcurrent chatlog.Head
	opts := TailOptions{
		LoadContinue: func(chatlog.Entry) bool {
			if !committedConcurrent {
				committedConcurrent = true
				var commitErr error
				headAfterConcurrent, commitErr = c.Log().Commit(ctx, chatlog.Batch{
					Entries: []chatlog.Change{chatlog.Add{
						ID:   "notice-concurrent",
						Data: chatlog.Notice{Event: chatlog.NoticeInterrupted},
					}},
				})
				if commitErr != nil {
					t.Errorf("concurrent commit failed: %v", commitErr)
				}
			}
			return true
		},
	}
	if err := tail.Sync(ctx, c, "agent-1", headBefore.Position, &turn, opts); err != nil {
		t.Fatal(err)
	}
	if !committedConcurrent {
		t.Fatal("expected LoadContinue to trigger multi-page scan and concurrent commit")
	}
	if tail.seen != headBefore.Position {
		t.Fatalf("tail.seen = %d after multi-page load, want first-page position %d (concurrent head=%d)", tail.seen, headBefore.Position, headAfterConcurrent.Position)
	}
	if turn.Stopped {
		t.Fatal("turn.Stopped already true before second Sync")
	}
	if err := tail.Sync(ctx, c, "agent-1", headAfterConcurrent.Position, &turn, TailOptions{}); err != nil {
		t.Fatal(err)
	}
	if !turn.Stopped {
		t.Fatalf("second Sync skipped concurrent NoticeInterrupted committed between Page 1 and Page 2 (def=%s)", def.ID())
	}
}
