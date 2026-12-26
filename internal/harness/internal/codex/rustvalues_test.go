package codex

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/codexshared"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/rustvalues"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/protocol"
	"golang.org/x/mod/semver"
	"nhooyr.io/websocket"
)

type answered struct {
	In  any `json:"in"`
	Out any `json:"out"`
}

func TestTheRustDaemonsCodexAnswersAsGos(t *testing.T) {
	t.Setenv("ATTN_TOOL_HOME", "/home/me")
	rustvalues.Matches(t, "codex.json", map[string]any{
		"launches":     launches(),
		"headless":     headlessCommands(),
		"environment":  headlessEnvironment(),
		"overrides":    serverOverrides(),
		"plugins":      pluginServers(),
		"stdout":       readOutputs(),
		"models":       modelCatalogs(),
		"trust":        trustLists(t),
		"unattended":   unattendedFolders(t),
		"servers":      userServers(t),
		"transcripts":  watchedLines(),
		"screens":      trustScreens(),
		"versions":     orderedVersions(),
		"compactions":  compactionSteps(),
		"calls":        sharedCalls(t),
		"tasks":        headlessTasks(t),
		"instructions": instructionAnswers(t),
	})
}

// orderedVersions says for each version whether Codex releases under it, and how it compares with each of the others.
func orderedVersions() []answered {
	versions := []string{
		"", "0.150.0", "0.150.1", "0.99.0", "1", "1.2", "1.2.0", "1.2.3", "1.10.0", "01.2.3", "1.02.3", "1.2.03", "1.2.3.4", "1.", "1.2.", "v1.2.3", " 1.2.3", "a.b.c",
		"1.2.3-alpha", "1.2.3-alpha.1", "1.2.3-alpha.2", "1.2.3-alpha.10", "1.2.3-alpha.beta", "1.2.3-1", "1.2.3-01", "1.2.3-0a", "1.2.3-", "1.2.3-a..b", "1.2.3-é", "1.2-alpha",
		"1.2.3+build", "1.2.3+01", "1.2.3+", "1.2.3-rc.1+build.5", "1.2.3+a+b", "1.2.3+a-b", "99999999999999999999.0.0", "100000000000000000000.0.0",
	}
	answers := make([]answered, len(versions))
	for i, version := range versions {
		order := ""
		for _, other := range versions {
			order += string("<=>"[semver.Compare("v"+version, "v"+other)+1])
		}
		answers[i] = answered{In: version, Out: map[string]any{"released": codexReleaseVersion(version), "order": order}}
	}
	return answers
}

func launches() []answered {
	var all []answered
	for _, in := range []map[string]any{
		{"executable": "codex", "dir": "/work", "remote": "unix:///tmp/s.sock"},
		{"executable": "/opt/codex", "dir": "/a b", "remote": "unix://x", "conversation": "019-c", "picker": true, "prompt": " say \"hi\"\n", "model": " gpt-6 ", "effort": " high ", "cap": 200000, "terminal": "t-1", "socket": "/s.sock", "wrapper": " /bin/attn "},
		{"executable": "codex", "picker": true, "prompt": " \n", "model": " ", "effort": " ", "cap": -1, "wrapper": " "},
	} {
		text := func(key string) string { value, _ := in[key].(string); return value }
		window, _ := in["cap"].(int)
		req := harness.LaunchRequest{
			Terminal: harness.TerminalID(text("terminal")), Dir: text("dir"), Conversation: text("conversation"), Picker: in["picker"] == true, InitialPrompt: text("prompt"),
			Options: harness.LaunchOptions{Model: text("model"), Effort: text("effort"), ContextCap: window},
		}
		all = append(all, answered{in, map[string]any{
			"args": buildArgs(text("executable"), req, text("remote")),
			"env":  buildEnv(req, text("socket"), text("wrapper")),
		}})
	}
	return all
}

func headlessCommands() []answered {
	var all []answered
	for _, in := range []map[string]any{
		{"model": " gpt-6 "},
		{"model": "gpt-6", "effort": " low ", "roots": []string{" /a ", " ", "/b c"}, "window": 128000, "instructions": `/tmp/a<b>&"c\d é`},
	} {
		text := func(key string) string { value, _ := in[key].(string); return value }
		window, _ := in["window"].(int)
		roots, _ := in["roots"].([]string)
		request := headless.TaskRequest{Model: text("model"), ReasoningEffort: text("effort"), ExtraWritableRoots: roots}
		was := headless.ContextWindowCap()
		headless.SetContextWindowCap(window)
		all = append(all, answered{in, map[string]any{
			"tools":  codexHeadlessArgs(request, window, text("instructions")),
			"free":   HeadlessArgs(request, window, text("instructions")),
			"config": CodexToolFreeConfig([]string{"a", "b.c"}),
		}})
		headless.SetContextWindowCap(was)
	}
	return all
}

func headlessEnvironment() any {
	return map[string]any{
		"names": codexHeadlessEnv.Names, "prefixes": codexHeadlessEnv.Prefixes,
		"home": codexHeadlessEnv.Extra([]string{"PATH=/bin", "CODEX_HOME= "}),
		"own":  len(codexHeadlessEnv.Extra([]string{"CODEX_HOME=/c"})),
		"paths": []string{
			codexConfigPath(nil), codexConfigPath([]string{"CODEX_HOME= /c/../d "}), codexHome([]string{"CODEX_HOME= /c/../d "}),
		},
	}
}

func serverOverrides() []answered {
	var all []answered
	for _, in := range [][3]string{
		{"/usr/bin/attn", "/home/me/.attn/attn.sock", "work"},
		{" ", " ", ""},
		{` /it's <a> "b"\c/é/attn `, " /s p/&.sock\t", "o'n\xe2\x80\x8bé\x01"},
	} {
		all = append(all, answered{in, GenerateCodexServerConfigOverrides(in[0], in[1], in[2])})
	}
	return all
}

func pluginServers() []answered {
	lookup := func(name string) string { return "<" + name + ">" }
	var all []answered
	for _, in := range []harness.MCPServer{
		{Name: "ATTN", URL: "http://x"}, {Name: "", URL: "http://x"}, {Name: "none"},
		{Name: "web", URL: "http://x/?a=<b>&c", Command: "ignored", Headers: map[string]string{
			"Authorization": "Bearer ${TOKEN}", "authorization": "bearer ${TOKEN}x", "X-Key": "${KEY}", "X Mixed": "a${KEY}b", "X.Plain": "é", "é": "${1X}",
		}},
		{Name: "local", Command: "/bin/serve", Args: []string{"--a", "<b>"}, Env: map[string]string{
			"KEY": "${KEY}", "OTHER": "${KEY}", "MIXED": "x${KEY}", "PLAIN": "y", "ZED": "${ZED}",
		}},
	} {
		overrides := []string{}
		for _, setting := range CodexPluginMCPServers([]harness.MCPServer{in}, lookup) {
			overrides = append(overrides, setting.Override())
		}
		all = append(all, answered{in, overrides})
	}
	return all
}

func readOutputs() []answered {
	var all []answered
	for _, in := range []string{
		"",
		strings.Join([]string{
			`{"type":"thread.started","thread_id":"t"}`,
			`{"type":"item.completed","item":{"id":"i0","type":"agent_message","text":"first"}}`,
			`{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":" FINAL \n"}}`,
			`{"type":"item.completed","item":{"id":"i2","type":"agent_message","text":" "}}`,
			`{"type":"item.completed","item":{"id":"i3","type":"command_execution","text":"not this"}}`,
			`  {"type":"turn.completed","usage":{"input_tokens":12,"cached_input_tokens":3,"cache_write_input_tokens":4,"output_tokens":5}} ` + "\r",
			`{"type":"turn.completed","usage":{"input_tokens":1.5}}`,
		}, "\n"),
		strings.Join([]string{
			"warning: not json", "null", "[]", "3",
			`{"type":"error","message":"Reconnecting"}`,
			`{"type":"error","message":7}`,
			`{"type":"turn.failed","error":{"message":"model is <gone>"}}`,
			`{"type":"turn.failed","error":null}`,
			`{"type":"turn.completed","usage":null}`,
			`{"type":"item.completed","item":[]}`,
			strings.Repeat("[", 20000),
			`{"type":"item.completed","item":{"type":"agent_message","text":"deep","more":` + strings.Repeat("[", 5000) + strings.Repeat("]", 5000) + `}}`,
		}, "\n"),
	} {
		usage := parseCodexTurnUsage([]byte(in))
		all = append(all, answered{in, map[string]any{
			"text": parseCodexFinalText([]byte(in)), "failure": codexReportedFailure([]byte(in)),
			"usage": []int{usage.InputTokens, usage.CachedInputTokens, usage.CacheWriteInputTokens, usage.OutputTokens},
		}})
	}
	return all
}

const twoModels = `{"id":1,"result":{}}
{"id":2,"result":{"data":[
{"id":"sol","supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}],"defaultReasoningEffort":"low","isDefault":true},
{"id":"luna","supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"medium"}],"defaultReasoningEffort":"medium"}
],"nextCursor":null}}
`

// unworded stands for an error that Go's JSON reader words.
const unworded = "no such JSON"

func modelCatalogs() []answered {
	var all []answered
	for _, in := range []string{
		`{"method":"notice"}
{"id":1,"result":{}}
{"id":2,"result":{"data":[{"id":"alias","model":"configured-model","displayName":"Configured model","description":"d","supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"max"}]}],"nextCursor":"page<2>"}}
{"id":3,"result":{"data":[{"id":"unknown-effort"},{"id":"no-effort","supportedReasoningEfforts":[]},{"id":"blank-effort","supportedReasoningEfforts":[{"reasoningEffort":""},null]}],"nextCursor":""}}
`,
		`{"id":1,"error":{"message":"denied"}}`,
		`{"id":1,"result":{}} {"id":2,"result":{}}`,
		`{"id":1,"result":{}} {"id":2,"result":null}`,
		`{"id":1,"result":{}} {"id":2}`,
		`{"id":1,"result":{}} {"id":2,"result":{"data":[{}]}}`,
		`{"id":1,"result":{}} {"id":2,"result":{"data":[null]}}`,
		`{"id":1,"result":{}}{"id":2,"result":{"data":[],"nextCursor":"a"}}{"id":3,"result":{"data":[],"nextCursor":"a"}}`,
		"", " \n", `{"id":1,"res`,
		"codex: a warning\n" + twoModels,
		`{"id":"one"}` + twoModels,
		"null [] " + twoModels,
		"null " + twoModels,
		`{"id":1,"error":null,"result":{}} {"id":2,"result":{"data":[{"id":"` + "\xff" + `"}]}}`,
		twoModels + `{"id":3,"error":{"message":"unknown method"}}`,
		twoModels + `{"id":3,"result":{"config":{"model":null,"model_reasoning_effort":null}}}`,
		twoModels + `{"id":3,"result":{"config":{"model":"luna","model_reasoning_effort":null}}}`,
		twoModels + `{"id":3,"result":{"config":{"model":"private-model","model_reasoning_effort":null}}}`,
		twoModels + `{"id":3,"result":{"config":{"model":null,"model_reasoning_effort":"high"}}}`,
		twoModels + `{"id":3,"result":{"config":{"model":"luna","model_reasoning_effort":7}}}`,
	} {
		var asked bytes.Buffer
		models, err := readCodexModels(strings.NewReader(in), &asked)
		out := map[string]any{"asked": asked.String(), "models": models}
		if err != nil {
			out["error"] = wordedByAttn(err)
		}
		all = append(all, answered{fmt.Sprintf("%x", in), out})
	}
	return all
}

func wordedByAttn(err error) string {
	var syntax *json.SyntaxError
	var mismatch *json.UnmarshalTypeError
	if (errors.As(err, &syntax) && err.Error() != "unexpected end of JSON input") || errors.As(err, &mismatch) {
		return unworded
	}
	return err.Error()
}

func folders(t *testing.T) string {
	t.Helper()
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	for _, dir := range []string{"shop/.git/worktrees/nightly", "shop/pkg2", "shop--nightly", "notes"} {
		if err := os.MkdirAll(filepath.Join(root, dir), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	for path, content := range map[string]string{
		"shop/.git/worktrees/nightly/gitdir": root + "/shop--nightly/.git\n",
		"shop--nightly/.git":                 "gitdir: " + root + "/shop/.git/worktrees/nightly\n",
		"shop/.git/HEAD":                     "ref: refs/heads/main\n",
	} {
		if err := os.WriteFile(filepath.Join(root, path), []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.Symlink(filepath.Join(root, "shop"), filepath.Join(root, "link")); err != nil {
		t.Fatal(err)
	}
	return root
}

func trustLists(t *testing.T) []answered {
	var all []answered
	for _, in := range [][2]string{
		{"", "notes"}, {"none", "link"},
		{"model = \"x\"", "notes"}, {"model = \"x\"\n", "no\"te\\s\té\x7f"},
		{"[projects.\"ROOT/shop\"]\ntrust_level = \"trusted\"\n", "link"},
		{"[projects.\"ROOT/shop\"]\ntrust_level = \"untrusted\"\n", "shop"},
		{"[projects.\"ROOT/shop\"]\n", "shop"},
		{"[Projects.\"ROOT/notes\"]\nTRUST_LEVEL = \"trusted\"\n", "notes"},
		{"[projects]\n", "notes"},
		{"projects = 3\n", "notes"},
		{"[projects]\nx = 3\n", "notes"},
		{"[projects.x]\ntrust_level = 3\n", "notes"},
		{"projects = { \"ROOT/shop\" = { trust_level = \"trusted\" } }\n", "shop"},
		{"projects = { \"ROOT/shop\" = { trust_level = \"trusted\" } }\n", "notes"},
		{"# a comment\r\n[profiles.a]\r\nx = [1,\r\n 2]\r\n", "notes"},
	} {
		root := folders(t)
		path := filepath.Join(root, "home", "config.toml")
		if in[0] != "none" {
			if err := os.MkdirAll(filepath.Dir(path), 0o750); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(path, []byte(strings.ReplaceAll(in[0], "ROOT", root)), 0o640); err != nil {
				t.Fatal(err)
			}
		}
		h := codexHarness{host: scriptedHost{env: []string{"CODEX_HOME=" + filepath.Dir(path)}}, trust: &sync.Mutex{}}
		folder := filepath.Join(root, in[1])
		config, err := readCodexTrust(path)
		out := map[string]any{"error": shown(root, err)}
		if err == nil {
			trust := assessCodexFolderTrust(folder, config)
			out["saved"], out["known"] = trust.saved, []bool{trust.known(false), trust.known(true)}
		}
		out["trusting"] = shown(root, h.trustCodexFolder(folder))
		if written, err := os.ReadFile(path); err == nil {
			file, _ := os.Stat(path)
			dir, _ := os.Stat(filepath.Dir(path))
			out["file"] = strings.ReplaceAll(string(written), root, "ROOT")
			out["modes"] = fmt.Sprintf("%o %o", dir.Mode().Perm(), file.Mode().Perm())
		}
		all = append(all, answered{in, out})
	}
	return all
}

func shown(root string, err error) string {
	if err == nil {
		return ""
	}
	return strings.ReplaceAll(err.Error(), root, "ROOT")
}

func unattendedFolders(t *testing.T) []answered {
	root := folders(t)
	home := filepath.Join(root, "home")
	if err := os.MkdirAll(home, 0o755); err != nil {
		t.Fatal(err)
	}
	h := codexHarness{host: scriptedHost{env: []string{"CODEX_HOME=" + home}}, trust: &sync.Mutex{}}
	var all []answered
	for _, in := range []struct {
		Folder string            `json:"folder"`
		Trusts bool              `json:"trusts"`
		Saved  map[string]string `json:"saved"`
	}{
		{Folder: "notes", Trusts: true},
		{Folder: "notes"},
		{Folder: "shop/pkg2"},
		{Folder: "shop--nightly"},
		{Folder: "notes", Saved: map[string]string{"notes": "trusted"}},
		{Folder: "shop/pkg2", Saved: map[string]string{"shop": "trusted"}},
		{Folder: "shop--nightly", Saved: map[string]string{"shop": "trusted"}},
		{Folder: "link/pkg2", Saved: map[string]string{"shop": "trusted"}},
		{Folder: "shop/pkg2", Saved: map[string]string{"shop/pkg2": "trusted", "shop": "untrusted"}},
		{Folder: "shop", Trusts: true, Saved: map[string]string{"shop": "untrusted"}},
		{Folder: "shop/pkg2", Trusts: true, Saved: map[string]string{"shop": "untrusted"}},
	} {
		var raw strings.Builder
		for dir, level := range in.Saved {
			fmt.Fprintf(&raw, "[projects.%s]\ntrust_level = %q\n", tomlBasicString(filepath.Join(root, dir)), level)
		}
		if err := os.WriteFile(filepath.Join(home, "config.toml"), []byte(raw.String()), 0o600); err != nil {
			t.Fatal(err)
		}
		err := h.refuseUnknownCodexFolder(filepath.Join(root, in.Folder), in.Trusts)
		out := map[string]string{"error": shown(root, err)}
		var fixable *harness.FixableError
		if errors.As(err, &fixable) {
			out["fix"] = fixable.Fix.Harness + " " + strings.ReplaceAll(fixable.Fix.Dir, root, "ROOT")
		}
		all = append(all, answered{in, out})
	}
	return all
}

func userServers(t *testing.T) []answered {
	path := filepath.Join(t.TempDir(), "config.toml")
	var all []answered
	for _, in := range []string{
		"none", "", "model = \"x\"\n",
		"[mcp_servers.b]\ncommand = \"x\"\n[mcp_servers.a.env]\nX = \"y\"\n[MCP_servers2.c]\n",
		"mcp_servers.\"a.b\".url = \"x\"\nmcp_servers.z = 3\n",
		"mcp_servers = 3\n",
		"[MCP_Servers.upper]\n",
	} {
		_ = os.Remove(path)
		if in != "none" {
			if err := os.WriteFile(path, []byte(in), 0o600); err != nil {
				t.Fatal(err)
			}
		}
		names, err := codexUserMCPServers(path)
		all = append(all, answered{in, map[string]any{"names": append([]string{}, names...), "error": shown(path, err)}})
	}
	return all
}

func watchedLines() []answered {
	shared := &codexShared{}
	shared.interrupting("mine")
	watcher := codexHarness{shared: shared}.Watcher()
	var all []answered
	for _, in := range []string{
		`{"type":"event_msg","payload":{"type":"agent_message","message":"hi"}}`,
		`{"timestamp":"2026-12-24T10:00:00Z","type":"event_msg","payload":{"type":"turn_aborted","turn_id":"mine","reason":"interrupted"}}`,
		`{"timestamp":"2026-12-24T10:00:00Z","type":"event_msg","payload":{"type":"turn_aborted","turn_id":"mine","reason":"interrupted"}}`,
		`{"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"other","reason":"replaced"}}`,
		"broken",
	} {
		line := watcher.HandleLine([]byte(in))
		at := ""
		if !line.AbortAt.IsZero() {
			at = line.AbortAt.UTC().Format("2006-01-02T15:04:05Z")
		}
		all = append(all, answered{in, []any{line.Log, line.Title, line.Aborted, line.AbortDetail, at}})
	}
	skip, why := watcher.SkipClassification("", "", watcher.QuietSince(time.Time{}))
	return append(all, answered{"", []any{why, "", skip, "", ""}})
}

func trustScreens() []answered {
	var all []answered
	for _, in := range []string{"1. Trust and\n   continue", "Trust\xc2\xa0and continue now", "trust and continue", ""} {
		all = append(all, answered{in, codexHarness{}.ShowsFolderTrustQuestion(in)})
	}
	return all
}

func compactionSteps() []string {
	s := &codexServer{}
	var all []string
	step := func(does string) {
		words := strings.Fields(does)
		ended := ""
		switch words[0] {
		case "arm":
			s.armCompaction(words[1], protocol.SessionID("s-"+words[2]), words[2])
		case "disarm":
			s.disarmCompaction(words[1])
		default:
			if done := s.compactionStepLocked(words[1], words[0]); done != nil {
				ended = string(done.session) + " " + done.delivery
			}
		}
		all = append(all, does+" = "+ended)
	}
	for _, does := range []string{
		"idle a", "arm a 1", "idle a", "notLoaded a", "active b", "idle a", "active a", "active a", "idle a", "idle a",
		"arm a 2", "active a", "arm a 3", "idle a", "active a", "notLoaded a", "idle a", "arm a 4", "active a", "disarm a", "idle a", "disarm a",
	} {
		step(does)
	}
	return all
}

type sharedCall struct {
	Request map[string]string `json:"request"`
	Config  string            `json:"config"`
	Thread  string            `json:"thread"`
	Turn    string            `json:"turn"`
	Events  []string          `json:"events"`
	Close   bool              `json:"close"`
}

const threadStarted, turnStarted = `"result":{"thread":{"id":"t1"}}`, `"result":{"turn":{"id":"u1"}}`

func sharedCalls(t *testing.T) []answered {
	event := func(method, params string) string {
		return `{"method":"` + method + `","params":{"threadId":"t1",` + params + `}}`
	}
	said := event("item/completed", `"item":{"type":"agentMessage","text":" the answer\n"}`)
	completed := event("turn/completed", `"turn":{"status":"completed"}`)
	asks := map[string]string{"input": "x"}
	var all []answered
	for _, in := range []sharedCall{
		{
			Request: map[string]string{"model": "gpt-6", "system": " be brief ", "effort": " low ", "input": "<hi>", "dir": "/work"},
			Config:  "[mcp_servers.user]\ncommand = \"x\"\n", Thread: threadStarted, Turn: turnStarted,
			Events: []string{
				`{"method":"item/completed","params":{"threadId":"t2","item":{"type":"agentMessage","text":"another thread"}}}`,
				event("item/completed", `"item":{"type":"agentMessage","text":"first"}`), said,
				event("item/completed", `"item":{"type":"reasoning","text":"not this"}`),
				event("item/completed", `"item":{"type":"agentMessage","text":7}`),
				event("item/started", `"item":{"type":"agentMessage","text":"no"}`),
				event("thread/tokenUsage/updated", `"tokenUsage":{"last":{"inputTokens":4,"cachedInputTokens":3,"cacheWriteInputTokens":2,"outputTokens":1}}`),
				event("error", `"error":{"message":"retrying"},"willRetry":true`), completed,
			},
		},
		{Request: asks, Thread: threadStarted, Turn: turnStarted, Events: []string{completed}},
		{Request: asks, Thread: threadStarted, Turn: turnStarted, Events: []string{said, event("error", `"error":{"message":"Unauthorized"}`), event("turn/completed", `"turn":{"status":"failed","error":null}`)}},
		{Request: asks, Thread: threadStarted, Turn: turnStarted, Events: []string{event("error", `"error":{"message":"Unauthorized"}`), event("turn/completed", `"turn":{"status":"interrupted","error":{"message":"model not found"}}`)}},
		{Request: asks, Thread: threadStarted, Turn: turnStarted, Close: true},
		{Request: asks, Thread: `"error":{"code":1,"message":"no thread"}`},
		{Request: asks, Thread: threadStarted, Turn: `"error":{"code":1,"message":"mcp broke"}`},
	} {
		out := map[string]any{}
		dir, err := os.MkdirTemp("", "codexcall")
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = os.RemoveAll(dir) })
		config, socket := filepath.Join(dir, "config.toml"), filepath.Join(dir, "codex.sock")
		if err := os.WriteFile(config, []byte(in.Config), 0o600); err != nil {
			t.Fatal(err)
		}
		asked := answerSharedCall(t, socket, in)
		result, err := runOneShotOnSharedCodex(context.Background(), socket, config, harness.OneShotRequest{
			Model: in.Request["model"], System: in.Request["system"], Effort: in.Request["effort"], Input: in.Request["input"], Dir: in.Request["dir"],
		})
		if err != nil {
			out["error"] = err.Error()
		}
		out["text"] = result.Text
		out["usage"] = result.Usage
		calls := []any{}
		for call := range asked {
			if params, _ := call["params"].(map[string]any); in.Request["dir"] == "" && params["cwd"] != nil {
				params["cwd"] = strings.HasPrefix(filepath.Base(params["cwd"].(string)), "attn-one-shot-")
			}
			calls = append(calls, call)
		}
		out["asked"] = calls
		all = append(all, answered{in, out})
	}
	return all
}

func answerSharedCall(t *testing.T, socket string, script sharedCall) <-chan map[string]any {
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	asked := make(chan map[string]any, 16)
	server := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		defer close(asked)
		ws, err := websocket.Accept(w, r, nil)
		if err != nil {
			t.Error(err)
			return
		}
		defer ws.CloseNow()
		send := func(text string) { _ = ws.Write(context.Background(), websocket.MessageText, []byte(text)) }
		for {
			_, data, err := ws.Read(context.Background())
			if err != nil {
				return
			}
			var message codexshared.Message
			var call map[string]any
			if json.Unmarshal(data, &message) != nil || json.Unmarshal(data, &call) != nil {
				t.Errorf("attn sent %s", data)
				return
			}
			asked <- call
			reply := func(result string) { send(fmt.Sprintf(`{"id":%s,%s}`, message.ID, result)) }
			switch message.Method {
			case "initialize":
				reply(`"result":{}`)
			case "thread/start":
				reply(script.Thread)
			case "turn/start":
				reply(script.Turn)
				for _, event := range script.Events {
					send(event)
				}
				if script.Close {
					return
				}
			}
		}
	})}
	go func() { _ = server.Serve(listener) }()
	t.Cleanup(func() { _ = server.Close() })
	return asked
}

const standIn = `#!/bin/sh
cat > "$CODEX_HOME/prompt"
printf '%s\n' "$PWD" "$@" > "$CODEX_HOME/args"
for arg; do case "$last" in --output-schema) cat "$arg" > "$CODEX_HOME/schema";; esac; last=$arg; done
cat "$CODEX_HOME/says"
exit "$(cat "$CODEX_HOME/exits")"
`

func headlessTasks(t *testing.T) []answered {
	var all []answered
	for _, in := range []struct {
		Schema string `json:"schema"`
		System string `json:"system"`
		Free   bool   `json:"free"`
		Says   string `json:"says"`
		Exits  int    `json:"exits"`
	}{
		{Schema: `{"type":"object"}`, System: " be brief ", Free: true, Says: `{"type":"item.completed","item":{"type":"agent_message","text":"done"}}
{"type":"turn.completed","usage":{"input_tokens":4,"cached_input_tokens":3,"cache_write_input_tokens":2,"output_tokens":1}}`},
		{Says: `{"type":"error","message":"not logged in"}`, Exits: 2},
	} {
		home, err := filepath.EvalSymlinks(t.TempDir())
		if err != nil {
			t.Fatal(err)
		}
		for name, content := range map[string]string{"codex": standIn, "says": in.Says, "exits": fmt.Sprint(in.Exits)} {
			if err := os.WriteFile(filepath.Join(home, name), []byte(content), 0o755); err != nil {
				t.Fatal(err)
			}
		}
		result, err := codexCLI{}.RunHeadlessTask(context.Background(), headless.TaskRequest{
			Executable: filepath.Join(home, "codex"), Model: "gpt-6", Prompt: "the prompt", WorkDir: home, DisableTools: in.Free,
			OutputSchema: json.RawMessage(in.Schema), SystemPrompt: in.System, UserEnv: []string{"PATH=" + os.Getenv("PATH"), "CODEX_HOME=" + home},
		})
		out := map[string]any{"error": shown(home, err), "text": result.Text, "usage": []int{result.InputTokens, result.CacheReadTokens, result.CacheWriteTokens, result.OutputTokens}}
		for _, name := range []string{"prompt", "args", "schema"} {
			raw, _ := os.ReadFile(filepath.Join(home, name))
			lines := strings.Split(strings.ReplaceAll(string(raw), home, "HOME"), "\n")
			for i, line := range lines {
				if strings.Contains(line, "codex-output-schema-") {
					lines[i] = "SCHEMA" + filepath.Ext(line)
				}
				if key, _, set := strings.Cut(line, "="); set && key == "model_instructions_file" {
					lines[i] = key
				}
			}
			out[name] = lines
		}
		all = append(all, answered{in, out})
	}
	return all
}

type scriptedHost struct {
	harness.Host
	env      []string
	sessions harness.HostSessions
	oneShot  func(harness.OneShotRequest) (harness.OneShotResult, error)
	log      func(string)
}

func (h scriptedHost) LoginEnv() []string              { return h.env }
func (h scriptedHost) Sessions() harness.HostSessions  { return h.sessions }
func (h scriptedHost) Logf(format string, args ...any) { h.log(fmt.Sprintf(format, args...)) }

func (h scriptedHost) Headless(string, string, protocol.SessionID) (harness.OneShot, error) {
	return h, nil
}

func (h scriptedHost) Run(_ context.Context, req harness.OneShotRequest) (harness.OneShotResult, error) {
	return h.oneShot(req)
}

type oneSession struct {
	harness.HostSessions
	session    *protocol.Session
	path       string
	unresolved bool
	unnamed    bool
}

func (s oneSession) Resolve(id, _ string) (harness.SessionID, error) {
	if s.unresolved {
		return "", errors.New("no session " + id)
	}
	return harness.SessionID(id), nil
}

func (s oneSession) Get(harness.SessionID) *protocol.Session { return s.session }

func (s oneSession) StoredConversation(harness.SessionID) (string, string) {
	if s.unnamed {
		return " ", s.path
	}
	return "c-1", s.path
}

func instructionAnswers(t *testing.T) []answered {
	const (
		spoken      = `{"type":"event_msg","payload":{"type":"user_message","message":"Always run the tests."}}`
		valid       = `{"answer":"yes","evidence":[{"turn_id":"turn-1","quote":"run the tests"}]}`
		unevidenced = `{"answer":"yes","evidence":[{"turn_id":"turn-1","quote":"never said"}]}`
		malformed   = `{"answer":"","evidence":[]}`
		noBreak     = "\xc2\xa0"
		nextLine    = "\xc2\x85"
		talk        = `not a record
null
{"timestamp":"2026-01-02T03:04:05Z","type":"session_meta","payload":{"type":"user_message","message":"not said"}}
{"timestamp":" 2026-01-02T03:04:06Z ","type":"event_msg","payload":{"type":"user_message","message":"  Use “smart”\tquotes` + noBreak + `and İ. twice twice "}}
{"type":"event_msg","payload":{"type":"user_message","message":" "}}
{"type":"event_msg","payload":{"type":"agent_message","message":"I ran\nall <tests> & more."}}
{"type":"event_msg","payload":{"type":"agent_reasoning","message":"hidden"}}
  {"type":"event_msg","payload":{"type":"user_message","message":"Never push."}}  `
	)
	says := func(answer string, evidence ...string) string {
		quotes := []CandidateEvidence{}
		for i := 0; i < len(evidence); i += 2 {
			quotes = append(quotes, CandidateEvidence{TurnID: evidence[i], Quote: evidence[i+1]})
		}
		raw, err := json.Marshal(ModelAnswer{Answer: answer, Evidence: quotes})
		if err != nil {
			t.Fatal(err)
		}
		return string(raw)
	}
	type asked struct {
		Question   string   `json:"question"`
		Session    string   `json:"session"`
		Transcript string   `json:"transcript"`
		Answers    []string `json:"answers"`
	}
	cases := []asked{
		{Question: " "},
		{Question: "q", Session: "unresolved"},
		{Question: "q", Session: "gone"},
		{Question: "q", Session: "claude"},
		{Question: "q", Session: "chat"},
		{Question: "q", Session: "unnamed"},
		{Question: "q", Session: "codex", Transcript: "none"},
		{Question: "q", Session: "codex", Transcript: ""},
		{Question: "q", Session: "codex", Transcript: "broken"},
		{Question: "q", Session: "codex", Transcript: "null"},
		{Question: "q", Session: "codex", Transcript: "large"},
		{Question: "q", Session: "codex", Transcript: spoken, Answers: []string{valid}},
		{Question: "q", Session: "codex", Transcript: spoken, Answers: []string{"fails"}},
		{Question: "q", Session: "codex", Transcript: spoken, Answers: []string{"unparsable", valid}},
		{Question: "q", Session: "codex", Transcript: spoken, Answers: []string{unevidenced, valid}},
		{Question: "q", Session: "codex", Transcript: spoken, Answers: []string{malformed, unevidenced}},
		{Question: "q", Session: "codex", Transcript: spoken, Answers: []string{unevidenced, malformed}},
		{Question: "q", Session: "codex", Transcript: spoken, Answers: []string{unevidenced, "unparsable"}},
		{Question: "q", Session: "codex", Transcript: spoken, Answers: []string{unevidenced, "fails"}},
	}
	for _, answer := range []string{
		says("Use\tsmart\n\x07quotes"+nextLine+".", "turn-3", "never  PUSH", "turn-2", "I ran", "turn-1", `"smart" quotes and i̇.`, "turn-1", "quotes"+noBreak+"and"),
		says(" UNCLEAR ", "turn-2", "all <tests> &"),
		says("No", "turn-2", "I ran all"),
		says("ok", "turn-1", "twice", "turn-9", "x", "turn-3", " ", "turn-3", "Never push. "),
		" " + says("ok", "turn-3", "push") + " \n",
		says("ok", "turn-3", "push") + " and more",
		"null",
		"[]",
		`{"answer":null,"evidence":null}`,
		`{"answer":"ok","evidence":[{"turn_id":3}]}`,
	} {
		cases = append(cases, asked{Question: " what was asked? ", Session: "codex", Transcript: talk, Answers: []string{answer, answer}})
	}
	for _, question := range []string{
		"Did the agent say it?", "what does codex  claim", "What did the assistant statement", "Was Codex writing it", "is the" + noBreak + "agent saying it",
		"has assistant told", "did the user say it", "so did the agent say it", "HAVE THE AGENT WROTE", "what did agent reporté", "does the codex state:",
	} {
		cases = append(cases, asked{Question: question, Session: "codex", Transcript: talk, Answers: []string{says("ok", "turn-2", "I ran"), "fails"}})
	}
	var all []answered
	for _, in := range cases {
		home := t.TempDir()
		path := filepath.Join(home, "rollout.jsonl")
		words := in.Transcript
		if words == "large" {
			words = strings.Replace(spoken, "Always", strings.Repeat("a", defaultConversationMax), 1)
		}
		if words != "none" {
			if err := os.WriteFile(path, []byte(words), 0o600); err != nil {
				t.Fatal(err)
			}
		}
		sessions := oneSession{session: &protocol.Session{Agent: codexID, Kind: harness.Terminal}, path: path, unresolved: in.Session == "unresolved", unnamed: in.Session == "unnamed"}
		switch in.Session {
		case "gone":
			sessions.session = nil
		case "claude":
			sessions.session.Agent = "claude"
		case "chat":
			sessions.session.Kind = harness.Chat
		}
		requests, logged := []any{}, []string{}
		h := codexHarness{host: scriptedHost{
			env: []string{"CODEX_HOME=" + home}, sessions: sessions,
			log: func(line string) { logged = append(logged, line) },
			oneShot: func(req harness.OneShotRequest) (harness.OneShotResult, error) {
				answer := in.Answers[len(requests)]
				requests = append(requests, map[string]any{"model": req.Model, "effort": req.Effort, "input": req.Input, "schema": string(req.Schema)})
				if answer == "fails" {
					return harness.OneShotResult{}, errors.New("no model")
				}
				return harness.OneShotResult{Text: answer}, nil
			},
		}}
		result, err := h.runSessionInstructions(context.Background(), command.Caller{}, command.SessionInstructionsArgs{ID: "s-1", Question: in.Question})
		out := map[string]any{"asked": requests, "log": slices.Clone(logged)}
		if err != nil {
			out["error"] = err.Error()
			var refused *command.Refusal
			if errors.As(err, &refused) {
				out["code"] = refused.Code
			}
		} else {
			answer := *result.(*protocol.SessionInstructionsResult)
			answer.TranscriptPath = strings.ReplaceAll(answer.TranscriptPath, home, "HOME")
			out["answer"] = answer
		}
		all = append(all, answered{in, out})
	}
	return all
}
