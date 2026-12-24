package claude

import (
	"bytes"
	"cmp"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"math/rand/v2"
	"net"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/rustvalues"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	rustConversation = "0b8a9499-aaf0-4c17-976a-0dda54fa0b07"
	rustUnknown      = "11111111-2222-4333-8444-555555555555"
)

func TestTheRustDaemonsClaudeAnswersAsGos(t *testing.T) {
	t.Setenv(headless.EnvVar, "on")
	launches, texts := rustLaunches(t)
	rustvalues.Matches(t, "claude.json", map[string]any{
		"launches":    launches,
		"texts":       texts,
		"trusts":      rustTrusts(t),
		"discoveries": rustDiscoveries(t),
		"one_shots":   rustOneShots(t),
		"spares":      rustSpares(t),
		"identities":  rustIdentities(),
		"screens":     rustScreens(),
		"files":       rustFiles(t),
		"lines":       rustLines(),
	})
}

// rustHost is the daemon that the tests of the Rust adapter stand in for in the same way (tests/world/mod.rs).
type rustHost struct {
	harness.Host
	root       string
	clock      *stepclock.Clock
	life       *rustLife
	tools      *harness.AgentTools
	servers    []harness.MCPServer
	configured string
	executable string
	loginEnv   []string
	mu         sync.Mutex
	said       []string
	reported   map[string]func()
}

func newRustHost(t *testing.T) *rustHost {
	t.Helper()
	root := t.TempDir()
	for _, dir := range []string{"home", "data", "tmp"} {
		if err := os.Mkdir(filepath.Join(root, dir), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	attn := filepath.Join(root, "attn")
	if err := os.WriteFile(attn, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("ATTN_TOOL_HOME", filepath.Join(root, "home"))
	t.Setenv("TMPDIR", filepath.Join(root, "tmp"))
	t.Setenv("ATTN_WRAPPER_PATH", attn)
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	return &rustHost{root: root, clock: stepclock.New(), life: &rustLife{}, reported: map[string]func(){}}
}

func (h *rustHost) say(format string, args ...any) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.said = append(h.said, h.shown(fmt.Sprintf(format, args...)))
}

func (h *rustHost) taken() []string {
	h.mu.Lock()
	defer h.mu.Unlock()
	said := slices.Sorted(slices.Values(h.said))
	h.said = nil
	return append([]string{}, said...)
}

var rustScratch = regexp.MustCompile(`[^"\s]*/attn-(one-shot|model-discovery)-[^"/\s]*`)

func (h *rustHost) shown(text string) string {
	text = strings.ReplaceAll(text, claudemod.SocketPath(h.DataDir()), "SOCKET")
	return strings.ReplaceAll(rustScratch.ReplaceAllString(text, "SCRATCH"), h.root, "ROOT")
}

func (h *rustHost) Life() harness.Life                    { return h.life }
func (h *rustHost) Clock() harness.Clock                  { return h.clock }
func (h *rustHost) Logf(format string, args ...any)       { h.say("log|"+format, args...) }
func (h *rustHost) DataDir() string                       { return filepath.Join(h.root, "data") }
func (h *rustHost) DaemonSocket() string                  { return "/run/attn.sock" }
func (h *rustHost) LoginEnv() []string                    { return h.loginEnv }
func (h *rustHost) PluginMCPServers() []harness.MCPServer { return h.servers }
func (h *rustHost) Setting(*setting.Setting) string       { return h.configured }
func (h *rustHost) Sessions() harness.HostSessions        { return rustSessions{h: h} }
func (h *rustHost) Events() harness.Events                { return rustEvents{h: h} }
func (h *rustHost) Terminals() harness.HostTerminals      { return rustTerminals{} }
func (h *rustHost) ListenAgentSocket(path string) (net.Listener, error) {
	return net.Listen("unix", path)
}

func (h *rustHost) TerminalTools(harness.TerminalID) (harness.AgentTools, bool) {
	if h.tools == nil {
		return harness.AgentTools{}, false
	}
	return *h.tools, true
}

func (h *rustHost) Executable(harness.ID, harness.Kind, harness.Executable, string) (string, error) {
	return h.executable, nil
}

func (h *rustHost) ExecutableHealth(_ harness.ID, _ harness.Kind, _ harness.Executable, offered bool) harness.Health {
	return harness.Health{Installation: harness.Installed, Offered: offered, Executable: h.executable}
}

type rustLife struct{ running sync.WaitGroup }

func (l *rustLife) Go(name string, fn func()) bool {
	if name == "claudeModServer" {
		go fn()
		return true
	}
	l.running.Go(fn)
	return true
}
func (l *rustLife) Do(_ string, fn func()) bool { fn(); return true }
func (l *rustLife) Hold(string) (func(), bool)  { return func() {}, true }
func (l *rustLife) Context() context.Context    { return context.Background() }

type rustSessions struct {
	harness.HostSessions
	h *rustHost
}

func (rustSessions) Showing(t harness.TerminalID) (harness.SessionID, bool) {
	return harness.SessionID("session-of-" + string(t)), t != "hidden"
}
func (rustSessions) ChannelUp(id harness.SessionID) bool { return id == "session-of-t1" }
func (rustSessions) List() []*protocol.Session {
	sessions := []*protocol.Session{}
	for _, id := range []string{"t4", "gone", "unwatched", "codex", "far"} {
		agent := "claude"
		if id == "codex" {
			agent = id
		}
		sessions = append(sessions, &protocol.Session{ID: protocol.SessionID("session-of-" + id), Agent: protocol.SessionAgent(agent), Kind: harness.Terminal})
	}
	return sessions
}
func (rustSessions) Remote(id harness.SessionID) bool { return id == "session-of-far" }
func (rustSessions) Evidence(id harness.SessionID) (harness.SessionEvidence, bool) {
	return harness.SessionEvidence{}, id != "session-of-unwatched"
}
func (rustSessions) PrimaryTerminal(id harness.SessionID) harness.TerminalID {
	return harness.TerminalID(strings.TrimPrefix(string(id), "session-of-"))
}
func (s rustSessions) StopHookReported(t harness.TerminalID, path string, running []protocol.BackgroundTask, scheduled int) {
	s.h.say("stop|%s|%s|%s|%d", t, path, rustJSON(append([]protocol.BackgroundTask{}, running...)), scheduled)
}

type rustEvents struct {
	harness.Events
	h *rustHost
}

func (e rustEvents) Reach(s harness.SessionID, r harness.Reach) {
	e.h.say("reach|%s|%t|%s", s, r.Up, r.Reason)
}
func (e rustEvents) Reloaded(s harness.SessionID) { e.h.say("reloaded|%s", s) }
func (e rustEvents) Compaction(s harness.SessionID, c harness.Compaction) {
	e.h.say("compaction|%s|%s|%d|%s", s, c.Input, c.Result, c.Reason)
}
func (e rustEvents) Returned(s harness.SessionID, id, text string, turn harness.TurnUse) {
	e.h.say("returned|%s|%s|%s|%d", s, id, text, turn)
}
func (e rustEvents) Settled(id string, ring protocol.InboxRingRecord, placed bool, takenAs *protocol.PeerTurn, done func()) {
	e.h.mu.Lock()
	e.h.reported[id] = done
	e.h.mu.Unlock()
	e.h.say("settled|%s|%s|%t|%s", id, rustJSON(ring), placed, protocol.Deref(takenAs))
}

type rustTerminals struct{ harness.HostTerminals }

func (rustTerminals) Live(context.Context) map[harness.TerminalID]struct{} {
	return map[harness.TerminalID]struct{}{"t3": {}, "t4": {}, "unwatched": {}, "codex": {}, "far": {}}
}

func rustJSON(value any) string {
	printed, err := json.Marshal(value)
	if err != nil {
		panic(err)
	}
	return string(printed)
}

func rustError(err error) string {
	if err == nil {
		return ""
	}
	return err.Error()
}

func rustWrite(t *testing.T, path, text string, mode os.FileMode) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(text), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(path, mode); err != nil {
		t.Fatal(err)
	}
}

type rustLaunch struct {
	Bits       int      `json:"bits"`
	Config     string   `json:"config,omitempty"`
	Argv       []string `json:"argv"`
	Env        []string `json:"env"`
	Executable string   `json:"executable"`
	Title      string   `json:"title"`
	Login      bool     `json:"login"`
	Err        string   `json:"err"`
	Fix        string   `json:"fix"`
	Said       []string `json:"said"`
}

// rustLaunches launches with each option alone and with mixes of them. The bits are those of launch_request in
// tests/claude.rs. An argument of over 500 bytes is "TEXT" and its place in the second result.
func rustLaunches(t *testing.T) ([]rustLaunch, []string) {
	var texts []string
	short := func(arg string) string {
		if len(arg) < 500 {
			return arg
		}
		at := slices.Index(texts, arg)
		if at < 0 {
			at, texts = len(texts), append(texts, arg)
		}
		return fmt.Sprint("TEXT ", at)
	}
	h := newRustHost(t)
	adapter := New(h)
	t.Cleanup(adapter.Stop)
	home := filepath.Join(h.root, "home")
	rustWrite(t, filepath.Join(home, ".claude/projects/-elsewhere", rustConversation+".jsonl"), "{}\n", 0o600)
	masks := []int{0, 1<<16 - 1}
	for i := range 16 {
		masks = append(masks, 1<<i, 1<<i|1<<2, 1<<i|1<<11)
	}
	random := rand.New(rand.NewPCG(1, 2))
	for range 40 {
		masks = append(masks, random.IntN(1<<16)&^(1<<14))
	}
	launch := func(bits int, config string) rustLaunch {
		req := harness.LaunchRequest{Reason: harness.Start, Session: "s-1", Terminal: "t-1", Profile: "p-1", Dir: "/work.d/shop", Lifecycle: "run-1"}
		on := func(bit int) bool { return bits&(1<<bit) != 0 }
		h.tools, h.servers, h.configured = nil, nil, ""
		if on(0) {
			req.Conversation = rustConversation
		}
		if on(1) {
			req.Picker = true
		}
		if on(2) {
			h.tools = &harness.AgentTools{URL: "http://127.0.0.1:1/mcp?a=<b>&c", Credential: "secret", Name: "attn", Description: "Tools"}
			if on(3) {
				h.tools.Instructions = "The map of attn"
			}
		}
		if on(4) {
			h.servers = []harness.MCPServer{
				{Name: "ATTN", URL: "http://taken"}, {Name: "", URL: "http://nameless"}, {Name: "nothing"},
				{Name: "web", URL: "http://web/<x>", Headers: map[string]string{"B": "2", "A": "1"}, Command: "unused"},
				{Name: "local", Command: "serve", Args: []string{"--a", "é"}, Env: map[string]string{"K": "v"}}, {Name: "bare", Command: "run"},
			}
		}
		if on(5) {
			req.AwarenessDirs = []string{" /a ", "", "/b c"}
		}
		if on(6) {
			req.Options.Model, req.Options.Effort = " opus ", "high"
		}
		req.Options.Yolo, req.Options.AutoApprove = on(7), on(8)
		if on(9) {
			req.Options.ContextCap = 200_000
		}
		if on(10) {
			req.Guidance = prompts.Launch{SelfReportPullRequests: true, Garden: true, GardenBeds: "attn, <land>", Asks: true, Vent: true, Crew: "captain"}
		}
		if on(11) {
			req.Unattended = launchcontract.UnattendedLaunchSpec{Agent: "claude", Model: "sonnet", Effort: "low", Advisor: "opus", Executable: "/opt/claude"}
		}
		if on(12) {
			req.InitialPrompt = "-- fix\nthe \"shop\" "
		}
		if on(13) {
			h.configured = " claude-next "
		}
		if on(14) {
			req.Conversation = rustUnknown
		}
		req.TrustedFolder = on(15)
		if config != "" {
			rustWrite(t, filepath.Join(home, ".claude.json"), config, 0o600)
			defer func() { _ = os.Remove(filepath.Join(home, ".claude.json")) }()
		}
		command, err := adapter.Launch(t.Context(), req)
		shown := rustLaunch{Bits: bits, Config: config, Argv: []string{}, Env: []string{}, Executable: command.Executable, Title: string(command.TitleSignals), Login: command.LoginShell, Err: h.shown(rustError(err)), Said: h.taken()}
		if fixable, ok := errors.AsType[*harness.FixableError](err); ok {
			shown.Fix = fixable.Fix.Harness + "|" + fixable.Fix.Dir
		}
		for _, arg := range command.Argv {
			shown.Argv = append(shown.Argv, short(h.shown(arg)))
		}
		for _, entry := range command.Env {
			shown.Env = append(shown.Env, h.shown(entry))
		}
		return shown
	}
	var launches []rustLaunch
	for _, bits := range masks {
		launches = append(launches, launch(bits, ""))
	}
	for _, config := range []string{`{"projects":{"/work.d":{"hasTrustDialogAccepted":true}}}`, `{"projects":{"/work.d/shop":{"hasTrustDialogAccepted":false}}}`, "{}", "{"} {
		for _, bits := range []int{1 << 11, 1 << 15, 1<<11 | 1<<15} {
			launches = append(launches, launch(bits, config))
		}
	}
	return launches, texts
}

type rustTrust struct {
	Config string `json:"config"`
	Folder string `json:"folder"`
	Mode   uint32 `json:"mode"`
	Linked bool   `json:"linked"`
	Result string `json:"result"`
	Err    string `json:"err"`
}

func rustTrusts(t *testing.T) []rustTrust {
	h := newRustHost(t)
	adapter := New(h).(harness.Trust)
	base := `{
  "numStartups": 12345678901234567890,
  "tips": {"b": 1.50, "a": [ ], "c": { }, "<z>": "a\\` + `u2028\\n&\\\""},
  "projects": {"/z": {"allowedTools": ["x"], "hasTrustDialogAccepted": false}, "/a": {"hasTrustDialogAccepted": true, "é": 1e3}},
  "last": null
}`
	var cases []rustTrust
	add := func(config, folder string, mode uint32, linked bool) {
		at := filepath.Join(h.root, fmt.Sprint("trust-", len(cases)))
		h.loginEnv = []string{"CLAUDE_CONFIG_DIR=" + at}
		path := filepath.Join(at, ".claude.json")
		target := path
		if linked {
			target = filepath.Join(at, "kept", "config.json")
		}
		rustWrite(t, target, config, os.FileMode(mode))
		if linked {
			if err := os.Symlink("kept/config.json", path); err != nil {
				t.Fatal(err)
			}
		}
		shown := rustTrust{Config: config, Folder: folder, Mode: mode, Linked: linked}
		func() {
			defer func() {
				if recover() != nil {
					shown.Err = "panic"
				}
			}()
			if err := adapter.TrustFolder(folder); err != nil {
				shown.Err = "refused"
			}
		}()
		result, err := os.ReadFile(target)
		if err != nil {
			t.Fatal(err)
		}
		shown.Result = string(result)
		info, err := os.Stat(target)
		if err != nil || info.Mode().Perm() != os.FileMode(mode) {
			t.Fatalf("the mode of %s became %v: %v", target, info.Mode(), err)
		}
		cases = append(cases, shown)
	}
	for _, folder := range []string{"/z", "/a", "/new <&>", "/é\"q"} {
		add(base, folder, 0o640, false)
		add(base, folder, 0o600, true)
	}
	for _, config := range []string{"{}", "", "null", "[]", "{", `{"projects":null}`, `{"projects":{"/z":null}}`, `{"projects":{"/z":[]}}`, `{"projects":[]}`, `{"projects":{}} x`, `{"projects":{"/z":{"hasTrustDialogAccepted": true }}}`, `{"Projects":{"/z":{}}}`, `{"projects":{"/z":{"hasTrustDialogAccepted":"true"}},"projects":{"/y":{}}}`} {
		add(config, "/z", 0o644, false)
	}
	random := rand.New(rand.NewPCG(3, 4))
	for range 120 {
		add(damaged(random, base, `{}[]",:\0n1 -.et`), "/z", 0o600, false)
	}
	return cases
}

// damaged is text with one to three of its characters lost, doubled or replaced by one of others.
func damaged(random *rand.Rand, text, others string) string {
	runes := []rune(text)
	for range 1 + random.IntN(3) {
		at := random.IntN(len(runes))
		switch random.IntN(3) {
		case 0:
			runes = slices.Delete(runes, at, at+1)
		case 1:
			runes = slices.Insert(runes, at, runes[at])
		case 2:
			with := []rune(others)
			runes[at] = with[random.IntN(len(with))]
		}
	}
	return string(runes)
}

type rustPlay struct {
	Name   string   `json:"name"`
	Play   []string `json:"play"`
	Argv   []string `json:"argv"`
	Env    []string `json:"env"`
	Read   []string `json:"read"`
	Result any      `json:"result"`
	Err    string   `json:"err"`
}

func rustRecording(t *testing.T, name string) []sdkparity.WireEvent {
	t.Helper()
	rec, err := sdkparity.ReadRecording(corpus.FS, "recordings/headless/"+name)
	if err != nil {
		t.Fatal(err)
	}
	return rec.Wire
}

// rustSteps is the recorded traffic as rust/attn-adapters/testdata/claude.sh plays it. The marks of the CLI's start and
// the long lists of the initialize answer that no adapter reads are left out.
func rustSteps(t *testing.T, wire []sdkparity.WireEvent, change func(answer map[string]any)) []string {
	t.Helper()
	ids := map[string]string{}
	var steps []string
	for _, event := range wire {
		line := string(event.Line)
		switch event.Dir {
		case sdkparity.DirIn:
			var asked struct {
				ID string `json:"request_id"`
			}
			if err := json.Unmarshal(event.Line, &asked); err != nil {
				t.Fatal(err)
			}
			name := fmt.Sprint("r", len(ids))
			ids[cmp.Or(asked.ID, name)] = name
			steps = append(steps, "<"+name)
		case sdkparity.DirStdinEnd:
			steps = append(steps, ".")
		case sdkparity.DirOut:
			if strings.Contains(line, "keep_alive") || strings.Contains(line, "ui_invalidate") {
				continue
			}
			line = rustTrimmed(t, event.Line, change)
			name := "none"
			for id, asked := range ids {
				if strings.Contains(line, `"`+id+`"`) {
					name, line = asked, strings.ReplaceAll(line, `"`+id+`"`, `"@id@"`)
				}
			}
			steps = append(steps, ">"+name+" "+line)
		}
	}
	return steps
}

func rustTrimmed(t *testing.T, line json.RawMessage, change func(map[string]any)) string {
	t.Helper()
	var frame map[string]any
	decoder := json.NewDecoder(bytes.NewReader(line))
	decoder.UseNumber()
	if err := decoder.Decode(&frame); err != nil {
		t.Fatal(err)
	}
	response, _ := frame["response"].(map[string]any)
	answer, _ := response["response"].(map[string]any)
	if claimed, ok := answer["initialize"].(map[string]any); ok {
		answer = claimed
	}
	if answer["models"] != nil {
		maps.DeleteFunc(answer, func(key string, _ any) bool {
			return !slices.Contains([]string{"account", "claude_code_version", "models", "output_style"}, key)
		})
		answer["agents"], answer["commands"] = []any{}, []any{}
		if change != nil {
			change(answer)
		}
	}
	return rustJSON(frame)
}

func rustStandIn(t *testing.T, h *rustHost, play []string) string {
	t.Helper()
	script, err := os.ReadFile("../../../../rust/attn-adapters/testdata/claude.sh")
	if err != nil {
		t.Fatal(err)
	}
	dir, err := os.MkdirTemp(h.root, "claude-")
	if err != nil {
		t.Fatal(err)
	}
	h.executable = filepath.Join(dir, "claude")
	rustWrite(t, h.executable, string(script), 0o755)
	rustWrite(t, filepath.Join(dir, "play"), strings.Join(play, "\n")+"\n", 0o600)
	return dir
}

var rustNames = []string{
	"CLAUDECODE", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_ARTIFACT", "CLAUDE_AGENT_SDK_VERSION",
	"CLAUDE_CODE_DISABLE_AUTO_MEMORY", "ANTHROPIC_OF_THE_TEST", "SECRET_OF_THE_TEST",
}

var rustLogin = []string{"CLAUDECODE=1", "CLAUDE_CODE_SESSION_ID=parent", "CLAUDE_CODE_ENTRYPOINT=cli", "ANTHROPIC_OF_THE_TEST=a b", "SECRET_OF_THE_TEST=1"}

// logged takes over what the stand-in logged: its arguments, the named part of its environment, and what it read with
// the ids of its requests left out.
func (play *rustPlay) logged(t *testing.T, h *rustHost, dir string) {
	t.Helper()
	read := func(name string) string {
		text, err := os.ReadFile(filepath.Join(dir, name))
		if err != nil && !errors.Is(err, os.ErrNotExist) {
			t.Fatal(err)
		}
		return strings.ReplaceAll(h.shown(string(text)), filepath.Base(dir), "claude-N")
	}
	play.Argv, play.Env, play.Read = []string{}, []string{}, []string{}
	if argv := strings.TrimSuffix(read("argv"), "\x00"); argv != "" {
		play.Argv = strings.Split(argv, "\x00")
	}
	for line := range strings.Lines(read("env")) {
		if name, _, _ := strings.Cut(line, "="); slices.Contains(rustNames, name) {
			play.Env = append(play.Env, strings.TrimSpace(line))
		}
	}
	slices.Sort(play.Env)
	for line := range strings.Lines(read("said")) {
		var frame map[string]any
		if err := json.Unmarshal([]byte(line), &frame); err != nil {
			t.Fatal(err)
		}
		delete(frame, "request_id")
		play.Read = append(play.Read, rustJSON(frame))
	}
}

func rustDiscoveries(t *testing.T) []rustPlay {
	h := newRustHost(t)
	h.loginEnv = rustLogin
	wire := discoveryAnsweringGetSettings(t).Wire
	set := func(key string, value any) func(map[string]any) {
		return func(answer map[string]any) { answer[key] = value }
	}
	model := func(changes map[string]any) func(map[string]any) {
		return func(answer map[string]any) { maps.Copy(answer["models"].([]any)[0].(map[string]any), changes) }
	}
	changes := map[string]func(map[string]any){
		"as recorded":       nil,
		"no models":         set("models", []any{}),
		"null model":        set("models", []any{nil, map[string]any{"value": "x"}}),
		"efforts unknown":   model(map[string]any{"supportsEffort": nil, "supportedEffortLevels": nil}),
		"efforts false":     model(map[string]any{"supportsEffort": false, "supportedEffortLevels": []any{}}),
		"efforts of others": model(map[string]any{"supportedEffortLevels": []any{"max"}}),
		"resolves nowhere":  model(map[string]any{"resolvedModel": "elsewhere"}),
		"resolves to none":  model(map[string]any{"resolvedModel": ""}),
		"no names":          model(map[string]any{"displayName": nil, "description": nil}),
		"a number for text": model(map[string]any{"displayName": 5}),
		"signed in":         set("account", map[string]any{"email": "a@b.c", "organization": "Org", "apiProvider": "firstParty"}),
		"organization":      set("account", map[string]any{"organization": "Org"}),
		"token":             set("account", map[string]any{"tokenSource": "CLAUDE_CODE_OAUTH_TOKEN"}),
		"signed out":        set("account", map[string]any{"tokenSource": "none", "apiKeySource": "none", "apiProvider": "firstParty"}),
		"elsewhere":         set("account", map[string]any{"apiProvider": "bedrock"}),
		"no account":        set("account", nil),
		"a list as account": set("account", []any{}),
	}
	for _, version := range []any{"", "2.1", "2", "0.9.9", "9.9.9-beta.1", "9.9.9+build", "v9.9.9", "09.1.1", "9", "next", nil, 7} {
		changes[fmt.Sprintf("version %v", version)] = set("claude_code_version", version)
	}
	var plays []rustPlay
	for _, name := range slices.Sorted(maps.Keys(changes)) {
		plays = append(plays, rustPlay{Name: name, Play: rustSteps(t, wire, changes[name])})
	}
	settings := func(applied string) []string {
		steps := rustSteps(t, wire, nil)
		for i, step := range steps {
			if strings.Contains(step, `"applied"`) {
				steps[i] = strings.Fields(step)[0] + ` {"type":"control_response","response":{"subtype":"success","request_id":"@id@","response":` + applied + `}}`
			}
		}
		return steps
	}
	plays = append(plays,
		rustPlay{Name: "settings of others", Play: settings(`{"applied":{"model":"claude-haiku-5-5","effort":"extreme"}}`)},
		rustPlay{Name: "settings unread", Play: settings(`{"applied":[]}`)},
		rustPlay{Name: "ends at once", Play: []string{"!claude: broken install", "x3"}},
	)
	for i := range plays {
		play := &plays[i]
		dir := rustStandIn(t, h, play.Play)
		shown := func(text string) string { return strings.ReplaceAll(h.shown(text), filepath.Base(dir), "claude-N") }
		models, err := New(h).Models(t.Context(), "", false)
		play.Err = shown(rustError(err))
		play.logged(t, h, dir)
		cli := NewCLI(h)
		found, _ := cli.Discover(t.Context(), h.executable)
		again, known := cli.Found(h.executable)
		rustWrite(t, h.executable, "#!/bin/sh\n# updated\n", 0o755)
		_, stale := cli.Found(h.executable)
		account := found.Account
		play.Result = map[string]any{
			"models":  append([]protocol.HarnessModel{}, models.List...),
			"health":  shown(found.Health()),
			"version": found.Version,
			"known":   known && again.Version == found.Version,
			"stale":   stale,
			"account": fmt.Sprintf("%s|%s|%s|%s|%s|%t|%t|%s", account.Email, account.Organization, account.TokenSource, account.APIKeySource, account.APIProvider, account.SignedIn(), account.SignsOut(), account.Label()),
		}
	}
	return plays
}

type rustQuestion struct {
	Model  string `json:"model"`
	Effort string `json:"effort"`
	System string `json:"system"`
	Input  string `json:"input"`
	Schema string `json:"schema"`
	Cost   string `json:"cost"`
	Dir    string `json:"dir"`
	Turns  int    `json:"turns"`
}

func (q rustQuestion) request() harness.OneShotRequest {
	return harness.OneShotRequest{Model: q.Model, Effort: q.Effort, System: q.System, Input: q.Input, Schema: json.RawMessage(q.Schema), Dir: q.Dir, Bound: harness.Bound{MaxTurns: q.Turns, MaxCostUSD: q.Cost}}
}

func rustOneShot(result harness.OneShotResult, question rustQuestion) map[string]any {
	usage := result.Usage
	return map[string]any{
		"question": question, "model": result.Model, "text": result.Text, "structured": string(result.Structured), "diagnostics": result.Diagnostics, "failure": result.FailureOutput,
		"usage": fmt.Sprintf("%d|%d|%d|%d|%v|%d|%d", usage.In, usage.Out, usage.CacheRead, usage.CacheWrite, usage.CostUSD, usage.ModelTime.Milliseconds(), usage.Turns),
	}
}

func rustOneShots(t *testing.T) []rustPlay {
	h := newRustHost(t)
	h.loginEnv = rustLogin
	text, schema := rustSteps(t, rustRecording(t, "one-shot-text"), nil), rustSteps(t, rustRecording(t, "one-shot-output-schema"), nil)
	ended := func(result string) []string {
		var steps []string
		for _, step := range text {
			if strings.Contains(step, `"type":"result"`) {
				if step = ">none " + result; result == "" {
					return append(steps, "x0")
				}
			}
			steps = append(steps, step)
		}
		return steps
	}
	plain := rustQuestion{Model: "haiku", System: "You name attn sessions in a few words.", Input: "name this session: fixing the checkout flow"}
	bounded := func(cost string) rustQuestion {
		q := plain
		q.Cost = cost
		return q
	}
	cases := []struct {
		name     string
		question rustQuestion
		play     []string
	}{
		{"text", plain, text},
		{"schema", rustQuestion{Model: "haiku", System: plain.System, Input: "as JSON", Schema: `{"type":"object","properties":{"title":{"type":"string"}},"required":["title"]}`}, schema},
		{"every option", rustQuestion{Model: " opus ", Effort: " high ", Input: "x", Cost: " 0.25 ", Turns: 3, Dir: "/"}, text},
		{"budget no number", bounded("a lot"), text},
		{"budget too large", bounded("1e999"), text},
		{"budget small", bounded("1e-3"), text},
		{"odd usage", plain, ended(`{"type":"result","subtype":"success","is_error":false,"result":"  hi ","total_cost_usd":"x","num_turns":2.5,"duration_api_ms":5,"usage":{"input_tokens":"1","output_tokens":4,"cache_read_input_tokens":2,"cache_creation_input_tokens":3},"structured_output":{"b":1,"a":[ 1.0]},"session_id":"s","uuid":"u"}`)},
		{"no usage", plain, ended(`{"type":"result","subtype":"success","is_error":false,"result":"","usage":{},"session_id":"s","uuid":"u"}`)},
		{"an error result", plain, ended(`{"type":"result","subtype":"error_max_turns","is_error":true,"errors":["Reached max turns","twice"],"session_id":"s","uuid":"u"}`)},
		{"an error with text", plain, ended(`{"type":"result","subtype":"success","is_error":true,"result":"Credit balance is too low","session_id":"s","uuid":"u"}`)},
		{"no result", plain, ended("")},
		{"ends at once", plain, []string{"!Error: not logged in · Please run /login", "x1"}},
	}
	var plays []rustPlay
	for _, c := range cases {
		play := rustPlay{Name: c.name, Play: c.play}
		dir := rustStandIn(t, h, c.play)
		result, err := New(h).(harness.OneShot).Run(t.Context(), c.question.request())
		play.Err = h.shown(rustError(err))
		play.logged(t, h, dir)
		play.Result = rustOneShot(result, c.question)
		plays = append(plays, play)
	}
	return plays
}

func rustSpares(t *testing.T) []rustPlay {
	h := newRustHost(t)
	h.loginEnv = rustLogin
	claimed := rustSteps(t, rustRecording(t, "spare-prewarm-claim"), nil)
	waits := []string{claimed[0], claimed[1], "."}
	plain := rustQuestion{Input: "hello"}
	cases := []struct {
		name     string
		question rustQuestion
		play     []string
	}{
		{"claimed", rustQuestion{Input: "hello", Model: " haiku ", System: " Be brief. "}, claimed},
		{"an effort", rustQuestion{Input: "hello", Effort: "low"}, waits},
		{"a schema", rustQuestion{Input: "hello", Schema: "{}"}, waits},
		{"a folder", rustQuestion{Input: "hello", Dir: "/work"}, waits},
		{"a bound", rustQuestion{Input: "hello", Turns: 1}, waits},
		{"ends at once", plain, []string{"!Error: not logged in", "x1"}},
	}
	var plays []rustPlay
	for _, c := range cases {
		play := rustPlay{Name: c.name, Play: c.play}
		dir := rustStandIn(t, h, c.play)
		spare, err := New(h).(harness.SpareStarter).StartSpare(t.Context())
		if err != nil {
			t.Fatal(err)
		}
		result, err := spare.Answer(t.Context(), c.question.request())
		play.Err = h.shown(rustError(err))
		_, again := spare.Answer(t.Context(), c.question.request())
		spare.Close()
		if c.name == "claimed" {
			play.logged(t, h, dir)
		}
		shown := rustOneShot(result, c.question)
		shown["again"], shown["unusable"] = rustError(again), errors.Is(err, harness.ErrSpareUnusable)
		left, err := os.ReadDir(filepath.Join(h.root, "tmp"))
		if err != nil || len(left) > 0 {
			t.Fatalf("the spare left %v: %v", left, err)
		}
		play.Result = shown
		plays = append(plays, play)
	}
	return plays
}

func rustIdentities() [][2][]string {
	var identities [][2][]string
	for _, env := range [][]string{{}, rustLogin, {"CLAUDE_CODE_ARTIFACT=1", "CLAUDE_PID", "CLAUDE_PIDS=2", "=x", "A=CLAUDECODE=1"}, {"CLAUDE_CODE_ARTIFACT"}, append(slices.Clone(claudeParentSessionVariables), "KEPT=1")} {
		identities = append(identities, [2][]string{env, Identity(env)})
	}
	return identities
}

type rustScreen struct {
	Screen   string `json:"screen"`
	Suggests bool   `json:"suggests"`
	Asks     bool   `json:"asks"`
}

func rustScreens() []rustScreen {
	texts := []string{
		"❯ \x1b[7mf\x1b[0m\x1b[2mix the tests\x1b[0m", "❯\xc2\xa0\x1b[0m\x1b[1;7mf\x1b[27m\x1b[38;5;2;2mix",
		"Do you trust this folder?\n ❯ 1. Yes, I trust this folder\n", "Yes,Itrustthis\n\xc2\xa0folder",
		"❯ \x1b[7m \x1b[0m", "❯ fix", "yes, i trust this folder", "",
	}
	random := rand.New(rand.NewPCG(5, 6))
	for _, text := range texts[:4:4] {
		for range 40 {
			texts = append(texts, damaged(random, text, "\x1b[27m; ❯0x\n"))
		}
	}
	var screens []rustScreen
	for _, text := range texts {
		cells := base64.StdEncoding.EncodeToString([]byte(text))
		screens = append(screens, rustScreen{Screen: text, Suggests: claudeHarness{}.ShowsComposerSuggestion(protocol.GetScreenSnapshotResultMessage{ScreenSnapshot: &cells}), Asks: showsFolderTrustQuestion(text)})
	}
	return screens
}

func rustFiles(t *testing.T) map[string]any {
	h := newRustHost(t)
	projects := filepath.Join(h.root, "home", ".claude/projects")
	rustWrite(t, filepath.Join(projects, "-a", rustConversation+".jsonl"), "short\n", 0o600)
	rustWrite(t, filepath.Join(projects, "-b", rustConversation+".jsonl"), "the longest\n", 0o600)
	rustWrite(t, filepath.Join(projects, "-b", rustConversation, "subagents", "x.jsonl"), "x", 0o600)
	rustWrite(t, filepath.Join(projects, "-c", rustConversation, "y"), "y", 0o600)
	rustWrite(t, filepath.Join(projects, "-c", rustUnknown, "alone"), "", 0o600)
	if err := os.Symlink("/etc/passwd", filepath.Join(projects, "-c", rustConversation+".jsonl")); err != nil {
		t.Fatal(err)
	}
	adapter := newClaudeHarness(h)
	found := map[string][]string{}
	for id, paths := range adapter.ConversationFiles([]string{rustConversation, rustUnknown, "../x", strings.ToUpper(rustConversation)}) {
		for _, path := range paths {
			found[id] = append(found[id], h.shown(path))
		}
	}
	kept := map[string]int{}
	for _, id := range []string{rustConversation, strings.ToUpper(rustConversation), "x"} {
		for _, name := range []string{".claude/projects/-a/" + id + ".jsonl", ".claude/projects/-a/" + id + "/s/x", ".claude/projects/-a/" + id, ".claude/file-history/" + id, ".claude/file-history/" + id + "/a@1", ".claude/projects/" + id + ".jsonl", "/.claude/projects/-a/" + id + ".jsonl", ".claude/projects/../" + id + ".jsonl", ".claude/projects/-a/b/" + id + ".jsonl", ".claude/history.jsonl", ""} {
			kept[id+"|"+name] = int(adapter.ClassifyFile(id, name))
		}
	}
	ids := map[string]string{}
	for _, path := range []string{"", " ", "/a/b.jsonl", " /a/b.jsonl ", "/a/b.json", "/a/.jsonl", "/a/ b .jsonl", "b.jsonl/", "/"} {
		ids[path] = adapter.IDFromPath(path)
	}
	located := map[string]string{}
	for _, id := range []string{rustConversation, " " + rustConversation + " ", rustUnknown, ""} {
		located[id] = h.shown(adapter.Locate(harness.ConversationRef{ID: id}))
	}
	restored := map[string]string{}
	for _, id := range []string{rustConversation, rustUnknown, "../x"} {
		for _, dir := range []string{"/work.d/shop", "/b", "", "/up/.."} {
			_, err := adapter.Launch(t.Context(), harness.LaunchRequest{Terminal: "t-1", Dir: dir, Conversation: id})
			text, _ := os.ReadFile(filepath.Join(claudeProjectDir(dir), id+".jsonl"))
			restored[id+"|"+dir] = h.shown(rustError(err)) + "|" + string(text)
		}
	}
	adapter.Stop()
	return map[string]any{"found": found, "kept": kept, "ids": ids, "located": located, "restored": restored}
}

func rustLines() map[string]any {
	watcher := &claudeTranscriptWatcherBehavior{}
	lines := map[string]string{}
	for _, line := range []string{
		`{"type":"custom-title","customTitle":"Checkout","sessionId":"x"}`, `{"type":"custom-title"}`, "", "{", "null",
		`{"type":"user","timestamp":"2026-12-20T22:41:41.746Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}`,
		`{"type":"user","timestamp":"2026-12-20T22:41:41.746Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}`,
		`{"type":"user","message":{"role":"user","content":"hello"}}`,
	} {
		seen := watcher.HandleLine([]byte(line))
		lines[line] = fmt.Sprintf("%s|%t|%s|%d|%s", seen.Title, seen.Aborted, seen.AbortDetail, max(0, seen.AbortAt.Unix()), seen.Log)
	}
	now := time.Date(2026, 12, 20, 12, 0, 0, 0, time.UTC)
	skips := map[string]string{}
	for _, state := range []protocol.SessionState{protocol.SessionStateScheduled, protocol.SessionStateWorking, protocol.SessionStatePendingApproval, protocol.SessionStateIdle} {
		for _, seen := range []string{"", "2026-12-20T11:58:00Z", "2026-12-20T11:58:01Z", "2026-12-20T13:58:01+02:00", "yesterday"} {
			skip, why := watcher.SkipClassification(state, seen, now)
			skips[string(state)+"|"+seen] = fmt.Sprintf("%t|%s", skip, why)
		}
	}
	return map[string]any{"lines": lines, "skips": skips}
}
