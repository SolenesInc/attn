package daemon_test

import (
	"encoding/json"
	"maps"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
)

func TestAChatsHarnessStartsWithAttnsApprovedToolsAllowedAndNoOther(t *testing.T) {
	t.Run("claude", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app := w.App()
		installMCPKit(t, w, app)
		session := claudeChatFake().idle(t, w, app)
		sendToChat(t, app, session, "words-1", "hello")
		task := w.HeadlessTask()
		task.Answer("hi")
		var allowed []string
		for _, arg := range task.Argv {
			if strings.HasPrefix(arg, "--allowedTools") {
				allowed = append(allowed, arg)
			}
		}
		if want := []string{"--allowedTools=mcp__attn__attn_record,mcp__attn__skill,mcp__attn__ask,mcp__attn__tell,mcp__attn__say,mcp__attn__react,mcp__attn__ask_answer,mcp__attn__ask_pass,mcp__attn__bot_msg"}; !slices.Equal(allowed, want) {
			t.Fatalf("claude started with %q, want %q", allowed, want)
		}
	})

	t.Run("codex", func(t *testing.T) {
		w := newWorld(t, fakeagent.Codex)
		app := w.App()
		installMCPKit(t, w, app)
		acpChat(t, w, app, fakeagent.Codex, "")
		config, _ := envEntry(w.AwaitACPRead("initialize").Env, "CODEX_CONFIG")
		if !strings.Contains(config, `"async_compaction":{"enabled":true`) {
			t.Errorf("Codex started with CODEX_CONFIG=%s, want background compaction kept beside attn's server", config)
		}
		approved := map[string][]string{}
		for _, server := range w.AwaitACPRead(acpNew).Servers {
			approved[server.Name] = server.Approved
			if server.Name == "attn" && (bearerOf(server) == "" || strings.Contains(config, bearerOf(server))) {
				t.Errorf("Codex runs attn's server with a credential of %d characters and CODEX_CONFIG=%s, want one, named there by its variable alone", len(bearerOf(server)), config)
			}
		}
		want := map[string][]string{"attn": {"ask", "ask_answer", "ask_pass", "attn_record", "bot_msg", "react", "say", "skill", "tell"}, "acme-api": nil, "acme-local": nil}
		if !maps.EqualFunc(approved, want, slices.Equal[[]string]) {
			t.Fatalf("Codex's session approves %v, want %v", approved, want)
		}
	})

	t.Run("opencode", func(t *testing.T) {
		w := newWorld(t, fakeagent.OpenCode)
		app := w.App()
		installMCPKit(t, w, app)
		acpChat(t, w, app, fakeagent.OpenCode, "")
		raw, _ := envEntry(w.AwaitACPRead("initialize").Env, "OPENCODE_CONFIG_CONTENT")
		direct := map[string]bool{}
		for _, server := range w.AwaitACPRead(acpNew).Servers {
			direct[server.Name] = server.Direct
			if server.Name == "attn" && (bearerOf(server) == "" || strings.Contains(raw, bearerOf(server))) {
				t.Errorf("OpenCode runs attn's server with a credential of %d characters and OPENCODE_CONFIG_CONTENT=%s, want one, named there by its variable alone", len(bearerOf(server)), raw)
			}
		}
		if want := map[string]bool{"attn": true, "acme-api": false, "acme-local": false}; !maps.Equal(direct, want) {
			t.Errorf("OpenCode's session has the tools of its servers beside its own as %v, want %v", direct, want)
		}
		var config struct {
			Agent map[string]struct {
				Permission map[string]any `json:"permission"`
			} `json:"agent"`
		}
		if err := json.Unmarshal([]byte(raw), &config); err != nil {
			t.Fatalf("OPENCODE_CONFIG_CONTENT=%s: %v", raw, err)
		}
		for _, agent := range []string{"accept-edits", "accept-edits-helper"} {
			rules := config.Agent[agent].Permission
			ofServers := map[string]any{"*": rules["*"]}
			for pattern, rule := range rules {
				if strings.ContainsAny(pattern, "_") {
					ofServers[pattern] = rule
				}
			}
			want := map[string]any{"*": "ask", "attn_attn_record": "allow", "attn_skill": "allow", "attn_ask": "allow", "attn_tell": "allow", "attn_say": "allow", "attn_react": "allow", "attn_ask_answer": "allow", "attn_ask_pass": "allow", "attn_bot_msg": "allow"}
			if !maps.Equal(ofServers, want) || rules["execute"] != nil {
				t.Errorf("OpenCode's %s has the rules %v, want %v for MCP tools and none for execute", agent, rules, want)
			}
			if star, first := strings.Index(raw, `"*":"ask"`), strings.Index(raw, `"attn_attn_record"`); star > first {
				t.Errorf("OPENCODE_CONFIG_CONTENT=%s has the ask rule after attn's, and OpenCode takes the last rule that matches", raw)
			}
		}
	})
}
