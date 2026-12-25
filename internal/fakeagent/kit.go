package fakeagent

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

// Slowest healthy stack wait: 17.0s for outposts_updated, outpost and ensure stack tests under -race at load 84 on a 10-core Mac.
// Receipt: seed s-ag2rpw (2026-10-31).
const HangGuard = 60 * time.Second

const ControlSocket = "fakeagent.sock"

var plugManifest = fmt.Sprintf(`name = %q
version = %q
attn_api_version = %d

[plugin]
kind = "executable"
path = %q
`, plugPluginName, plugVersion, plugAPIVersion, plugPluginName)

type Kit struct {
	t                testing.TB
	cfg              config
	binary           string
	claude           string
	control          net.Listener
	mu               sync.Mutex
	launches         map[string]chan *Run
	nextBoot         func()
	nextServerBoot   func()
	nextVersionProbe func()
	fakes            []*fake
	acpReads         map[string][]ACPRead
	acpArrived       chan struct{}
	acpCounts        map[string]int
	modelDiscoveries int
	servers          []*fake
	failures         []string
	headless         chan *HeadlessTask
	spares           chan *Spare
	nextBootResult   *bootingResult
	nextLaunch       chan *Run
	answerer         func(*HeadlessTask)
	onTranscript     func()
	now              func() time.Time
	onModLaunch      func() (awaitPoll func())
	launching        map[*fake]chan struct{}
	finished         bool
}

type fake struct {
	launch
	peer        *rpcPeer
	terminal    string
	mu          sync.Mutex
	exitCode    *int
	compactions map[string]int
}

// Install links the fake agent into dir/bin under every harness's name. A realClaude other than ""
// runs as Claude instead, and no fake claude goes on PATH, where a version manager's wrapper for
// realClaude would find the fake first.
func Install(t testing.TB, dir, binary string, harnesses []Harness, wrapper, realClaude string) *Kit {
	t.Helper()
	toolHome := filepath.Join(dir, "toolhome")
	cfg := config{
		Control:   filepath.Join(dir, ControlSocket),
		Bin:       filepath.Join(dir, "bin"),
		ToolHome:  toolHome,
		CodexHome: filepath.Join(toolHome, ".codex"),
		Harnesses: harnesses,
	}
	encoded, err := json.Marshal(cfg)
	if err != nil {
		t.Fatal(err)
	}
	resolved, err := filepath.EvalSymlinks(dir)
	if err != nil {
		t.Fatal(err)
	}
	if err := setClaudeTrust(toolHome, resolved); err != nil {
		t.Fatal(err)
	}
	links := map[string]string{attnName: binary}
	if wrapper != "" {
		links[attnName] = wrapper
	}
	for _, h := range []Harness{Claude, Codex, Plug} {
		links[string(h)] = binary
	}
	links[ScriptedACPAgentName] = binary
	links[CodexACPAgentName] = binary
	links[OpenCodeACPAgentName] = binary
	links[PiACPAgentName] = binary
	links[string(Attnx)] = binary
	links[string(Pi)] = binary
	for name := range recordedACPAgents {
		links[name] = binary
	}
	if realClaude != "" {
		delete(links, string(Claude))
	}
	mustInstall(t, cfg.Bin, links, map[string]string{configName: string(encoded), PiACPAgentName + "-signed-out": ""})
	if slices.Contains(harnesses, Plug) {
		mustInstall(t, filepath.Join(dir, "plugins", plugPluginName),
			map[string]string{plugPluginName: binary},
			map[string]string{configName: string(encoded), "attn-plugin.toml": plugManifest})
	}
	listener, err := net.Listen("unix", cfg.Control)
	if err != nil {
		t.Fatal(err)
	}
	k := &Kit{
		t: t, cfg: cfg, binary: binary, control: listener, claude: filepath.Join(cfg.Bin, string(Claude)),
		launches:  map[string]chan *Run{},
		launching: map[*fake]chan struct{}{},
		headless:  make(chan *HeadlessTask, headlessTaskBacklog),
		spares:    make(chan *Spare, headlessTaskBacklog),
	}
	if realClaude != "" {
		k.claude = realClaude
	}
	go k.accept()
	t.Cleanup(k.verify)
	return k
}

// SignOutOfACP signs the scripted ACP agent out, as a person signed out of Claude Code: its sessions then say it is
// unauthenticated until a run of its ACPLogin signs it in.
func (k *Kit) SignOutOfACP(agent string) {
	k.t.Helper()
	if err := os.WriteFile(filepath.Join(k.cfg.Bin, agent+"-signed-out"), nil, 0o600); err != nil {
		k.t.Fatal(err)
	}
}

// SignInToACP signs a scripted ACP agent in, as a run of its own sign-in does.
func (k *Kit) SignInToACP(agent string) {
	k.t.Helper()
	if err := os.Remove(filepath.Join(k.cfg.Bin, agent+"-signed-out")); err != nil && !os.IsNotExist(err) {
		k.t.Fatal(err)
	}
}

// SignOutOfClaude signs the stand-in claude out, as `claude auth logout` does: initialize then answers with no
// account until a run of `claude auth login` signs it in.
func (k *Kit) SignOutOfClaude() {
	k.t.Helper()
	if err := os.WriteFile(filepath.Join(k.cfg.Bin, claudeSignedOut), nil, 0o600); err != nil {
		k.t.Fatal(err)
	}
}

// EndAttnxSignIn has OpenAI end the fake attnx's ChatGPT sign-in, as when the person disconnects attnx in ChatGPT's
// settings.
func (k *Kit) EndAttnxSignIn() {
	k.t.Helper()
	if err := keepAttnxSignIn(k.cfg.Bin, attnxSignIn{Email: AttnxAccount, Ended: true}); err != nil {
		k.t.Fatal(err)
	}
}

// HoldACPCompact holds the next /compact prompt on any fake ACP agent, and the next compaction on a fake attnx, until
// the returned opener is called, so a test can observe the running compaction before it completes.
func (k *Kit) HoldACPCompact() func() {
	k.t.Helper()
	return k.holdACPGate(acpCompactGate)
}

// HoldACPSessionNew holds the next session/new reply on any fake ACP agent until the returned opener is called, after
// recording the session/new request in AwaitACPRead.
func (k *Kit) HoldACPSessionNew() func() {
	k.t.Helper()
	return k.holdACPGate(acpSessionNewGate)
}

// OfferNoACPResume has every fake ACP agent that starts from then on say that it can neither resume nor load a session,
// two capabilities that ACP leaves to the agent.
func (k *Kit) OfferNoACPResume() {
	k.t.Helper()
	if err := os.WriteFile(filepath.Join(k.cfg.Bin, acpNoResume), nil, 0o600); err != nil {
		k.t.Fatal(err)
	}
}

func (k *Kit) holdACPGate(name string) func() {
	k.t.Helper()
	path := filepath.Join(k.cfg.Bin, name)
	_ = os.Remove(path)
	if err := syscall.Mkfifo(path, 0o600); err != nil {
		k.t.Fatal(err)
	}
	k.t.Cleanup(func() { _ = os.Remove(path) })
	var once sync.Once
	return func() {
		once.Do(func() {
			f, err := os.OpenFile(path, os.O_WRONLY, 0)
			if err != nil {
				k.t.Fatal(err)
			}
			f.Close()
			_ = os.Remove(path)
		})
	}
}

// AwaitACPRead is the next prompt or cancel, by its method, that a scripted ACP agent of the world read.
func (k *Kit) AwaitACPRead(method string) ACPRead {
	k.t.Helper()
	hung := time.After(HangGuard)
	for {
		k.mu.Lock()
		k.initACPReads()
		if reads := k.acpReads[method]; len(reads) > 0 {
			k.acpReads[method] = reads[1:]
			k.mu.Unlock()
			return reads[0]
		}
		arrived := k.acpArrived
		k.mu.Unlock()
		select {
		case <-arrived:
		case <-hung:
			k.t.Fatalf("no scripted ACP agent read %s within %s", method, HangGuard)
			return ACPRead{}
		}
	}
}

// AwaitClaudeWaiting is the next user message that a stand-in claude read while its turn ran, and so keeps for later.
func (k *Kit) AwaitClaudeWaiting() string {
	k.t.Helper()
	return k.AwaitACPRead(claudeWaiting).Text
}

// DropACPReads forgets the reads of method the scripted ACP agents read so far, such as a catalog probe's model
// switches, so AwaitACPRead waits for the next.
func (k *Kit) DropACPReads(method string) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.initACPReads()
	k.acpReads[method] = nil
}

// ACPReadCount is how many times the scripted ACP agents of the world read method so far.
func (k *Kit) ACPReadCount(method string) int {
	k.mu.Lock()
	defer k.mu.Unlock()
	return k.acpCounts[method]
}

// ModelDiscoveries is how many times a stand-in claude was asked for its models so far.
func (k *Kit) ModelDiscoveries() int {
	k.mu.Lock()
	defer k.mu.Unlock()
	return k.modelDiscoveries
}

// heardACP queues a read for AwaitACPRead without bound, so an agent that reads many lines no test awaits, as the
// probe's model switches, never waits on the test.
func (k *Kit) heardACP(read ACPRead) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.initACPReads()
	k.acpReads[read.Method] = append(k.acpReads[read.Method], read)
	k.acpCounts[read.Method]++
	close(k.acpArrived)
	k.acpArrived = make(chan struct{})
}

func (k *Kit) initACPReads() {
	if k.acpReads == nil {
		k.acpReads, k.acpCounts, k.acpArrived = map[string][]ACPRead{}, map[string]int{}, make(chan struct{})
	}
}

func (k *Kit) Env() []string {
	return []string{
		"ATTN_TOOL_HOME=" + k.cfg.ToolHome,
		"CODEX_HOME=" + k.cfg.CodexHome,
		"PATH=" + k.cfg.Bin + string(os.PathListSeparator) + os.Getenv("PATH"),
		"ATTN_CLAUDE_EXECUTABLE=" + k.claude,
		"ATTN_CODEX_EXECUTABLE=" + filepath.Join(k.cfg.Bin, string(Codex)),
		"ATTN_CLAUDE_CHAT_EXECUTABLE=" + k.claude,
		"ATTN_CODEX_CHAT_EXECUTABLE=" + filepath.Join(k.cfg.Bin, CodexACPAgentName),
		"ATTN_AGY_CHAT_EXECUTABLE=" + filepath.Join(k.cfg.Bin, "agy"),
		"ATTN_OPENCODE_CHAT_EXECUTABLE=" + filepath.Join(k.cfg.Bin, "opencode"),
		"ATTN_OPENCODE_EXECUTABLE=" + filepath.Join(k.cfg.Bin, OpenCodeACPAgentName),
		"ATTN_PI_CHAT_EXECUTABLE=" + filepath.Join(k.cfg.Bin, "pi-acp"),
		"ATTN_ATTNX_CHAT_EXECUTABLE=" + filepath.Join(k.cfg.Bin, string(Attnx)),
		"ATTN_WRAPPER_PATH=" + filepath.Join(k.cfg.Bin, attnName),
	}
}

func mustInstall(t testing.TB, dir string, links, files map[string]string) {
	t.Helper()
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	for name, content := range files {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	for name, target := range links {
		if err := os.Symlink(target, filepath.Join(dir, name)); err != nil {
			t.Fatal(err)
		}
	}
}

func (k *Kit) Launched(sessionID string) *Run {
	k.t.Helper()
	select {
	case run := <-k.launchesFor(sessionID):
		if run.fake.Error != "" {
			k.t.Fatalf("fake %s for session %s failed to launch: %s", run.Harness, sessionID, run.fake.Error)
		}
		if run.awaitModPoll != nil {
			run.awaitModPoll()
		}
		return run
	case <-time.After(HangGuard):
		k.t.Fatalf("no fake agent launched for session %s within %s%s", sessionID, HangGuard, k.failureSummary())
		return nil
	}
}

func (k *Kit) LaunchFailed(sessionID string) (*Run, string) {
	k.t.Helper()
	select {
	case run := <-k.launchesFor(sessionID):
		if run.fake.Error == "" {
			k.t.Fatalf("fake %s for session %s launched, want its launch to fail", run.Harness, sessionID)
		}
		k.mu.Lock()
		k.failures = slices.DeleteFunc(k.failures, func(failure string) bool { return failure == launchFailure(run.fake) })
		k.mu.Unlock()
		return run, run.fake.Error
	case <-time.After(HangGuard):
		k.t.Fatalf("no fake agent launched for session %s within %s%s", sessionID, HangGuard, k.failureSummary())
		return nil, ""
	}
}

func (k *Kit) NextLaunch() func() *Run {
	k.t.Helper()
	k.mu.Lock()
	launch := make(chan *Run, 1)
	k.nextLaunch = launch
	k.mu.Unlock()
	return func() *Run {
		k.t.Helper()
		select {
		case run := <-launch:
			return run
		case <-time.After(HangGuard):
			k.t.Fatalf("no fake agent launched within %s%s", HangGuard, k.failureSummary())
			return nil
		}
	}
}

func (k *Kit) SetCodexFolderTrust(dir, level string) {
	k.t.Helper()
	if err := setCodexFolderTrust(k.cfg.CodexHome, dir, level); err != nil {
		k.t.Fatal(err)
	}
}

// AddCodexMCPServer adds an MCP server to the user's Codex config.
func (k *Kit) AddCodexMCPServer(name string) {
	k.t.Helper()
	config, err := readCodexConfig(k.cfg.CodexHome)
	if err == nil {
		servers, _ := config["mcp_servers"].(map[string]any)
		if servers == nil {
			servers = map[string]any{}
			config["mcp_servers"] = servers
		}
		servers[name] = map[string]any{"command": "true"}
		err = writeCodexConfig(k.cfg.CodexHome, config)
	}
	if err != nil {
		k.t.Fatal(err)
	}
}

func (k *Kit) CodexFolderTrust(dir string) string {
	k.t.Helper()
	config, err := readCodexConfig(k.cfg.CodexHome)
	if err != nil {
		k.t.Fatal(err)
	}
	return codexFolderTrust(config, dir)
}

func (k *Kit) SetClaudeFolderTrust(dir string) {
	k.t.Helper()
	if err := setClaudeTrust(k.cfg.ToolHome, dir); err != nil {
		k.t.Fatal(err)
	}
}

func (k *Kit) ClaudeFolderTrusted(dir string) bool {
	k.t.Helper()
	projects, err := readClaudeTrust(k.cfg.ToolHome)
	if err != nil {
		k.t.Fatal(err)
	}
	return projects[dir]["hasTrustDialogAccepted"] == true
}

func (k *Kit) CodexServers() []int {
	k.mu.Lock()
	defer k.mu.Unlock()
	pids := make([]int, 0, len(k.servers))
	for _, f := range k.servers {
		pids = append(pids, f.Pid)
	}
	return pids
}

func (k *Kit) CodexServer() *CodexServer {
	k.t.Helper()
	k.mu.Lock()
	defer k.mu.Unlock()
	if len(k.servers) == 0 {
		k.t.Fatal("no Codex app-server was launched")
	}
	return &CodexServer{t: k.t, fake: k.servers[len(k.servers)-1], codexHome: k.cfg.CodexHome}
}

func (k *Kit) CodexServerOf(profile string) *CodexServer {
	k.t.Helper()
	k.mu.Lock()
	defer k.mu.Unlock()
	for _, f := range slices.Backward(k.servers) {
		if codexServerProfile(f.Argv) == profile {
			return &CodexServer{t: k.t, fake: f, codexHome: k.cfg.CodexHome}
		}
	}
	k.t.Fatalf("no Codex app-server was launched for profile %s", profile)
	return nil
}

func (k *Kit) HoldNextBoot(hold func()) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.nextBoot = hold
}

func (k *Kit) HoldNextCodexServerBoot(hold func()) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.nextServerBoot = hold
}

func (k *Kit) awaitBoot(role string) {
	k.mu.Lock()
	next := &k.nextBoot
	switch role {
	case roleCodexServer:
		next = &k.nextServerBoot
	case roleCodexVersionProbe:
		next = &k.nextVersionProbe
	}
	hold := *next
	*next = nil
	k.mu.Unlock()
	if hold != nil {
		hold()
	}
}

func (k *Kit) launchesFor(sessionID string) chan *Run {
	k.mu.Lock()
	defer k.mu.Unlock()
	launches, ok := k.launches[sessionID]
	if !ok {
		launches = make(chan *Run, 4)
		k.launches[sessionID] = launches
	}
	return launches
}

func (k *Kit) accept() {
	for {
		conn, err := k.control.Accept()
		if err != nil {
			return
		}
		f := &fake{}
		f.peer = newRPCPeer(conn, func(_ *rpcPeer, method string, params json.RawMessage) (any, error) {
			if method == methodWorldTime {
				return k.worldTime(), nil
			}
			if method == methodHeadless {
				return k.receiveHeadlessTask(f, params)
			}
			if method == methodSpare {
				return k.receiveSpare(f, params)
			}
			if method == methodBooting {
				return k.boot(f, params)
			}
			return struct{}{}, k.handle(f, method, params)
		})
		f.peer.start()
	}
}

func (k *Kit) handle(f *fake, method string, params json.RawMessage) error {
	switch method {
	case methodACPRead:
		var read ACPRead
		if err := json.Unmarshal(params, &read); err != nil {
			return err
		}
		k.heardACP(read)
	case methodModelDiscovery:
		k.mu.Lock()
		k.modelDiscoveries++
		k.mu.Unlock()
	case methodLaunched:
		if err := json.Unmarshal(params, &f.launch); err != nil {
			return err
		}
		k.mu.Lock()
		k.fakes = append(k.fakes, f)
		k.mu.Unlock()
		if f.Error != "" {
			k.fail(launchFailure(f))
		}
		k.stepped(f)
		if f.Role == roleCodexServer {
			k.mu.Lock()
			k.servers = append(k.servers, f)
			k.mu.Unlock()
		}
		if f.Role == roleAgent {
			run := &Run{
				PID:            f.Pid,
				Harness:        f.Harness,
				SessionID:      f.AttnSessionID,
				ConversationID: f.ConversationID,
				Resumed:        f.Resumed,
				ResumePicker:   f.ResumePicker,
				Argv:           f.Argv,
				Env:            f.Env,
				Cwd:            f.Cwd,
				Yolo:           f.Yolo,
				t:              k.t,
				fake:           f,
				kit:            k,
			}
			k.mu.Lock()
			onModLaunch := k.onModLaunch
			k.mu.Unlock()
			if f.PollsAsMod && onModLaunch != nil {
				run.awaitModPoll = onModLaunch()
			}
			k.launchesFor(f.AttnSessionID) <- run
			k.mu.Lock()
			launch := k.nextLaunch
			k.nextLaunch = nil
			k.mu.Unlock()
			if launch != nil {
				launch <- run
			}
		}
	case methodParked:
		k.stepped(f)
	case methodResumed:
		if !k.stepping(f) {
			<-f.peer.done
			return errPeerClosed
		}
	case methodUnexpected:
		var unexpected unexpectedLaunch
		if err := json.Unmarshal(params, &unexpected); err != nil {
			return err
		}
		k.fail(fmt.Sprintf("%s (argv %q)", unexpected.Reason, unexpected.Argv))
	case methodTranscript:
		k.mu.Lock()
		step := k.onTranscript
		k.mu.Unlock()
		if step != nil {
			step()
		}
	case methodExiting:
		var exit exitParams
		if err := json.Unmarshal(params, &exit); err != nil {
			return err
		}
		f.mu.Lock()
		f.exitCode = &exit.Code
		f.mu.Unlock()
	case methodCompacted:
		var compacted compactedParams
		if err := json.Unmarshal(params, &compacted); err != nil {
			return err
		}
		f.mu.Lock()
		if f.compactions == nil {
			f.compactions = map[string]int{}
		}
		f.compactions[compacted.Conversation]++
		f.mu.Unlock()
	default:
		return fmt.Errorf("unknown method %q", method)
	}
	return nil
}

// OnModLaunch runs step when the launch of a Claude that polls the daemon as attn's mod reaches the kit, before the fake
// starts that mod. Launched calls what step returned before it returns that Claude.
func (k *Kit) OnModLaunch(step func() (awaitPoll func())) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.onModLaunch = step
}

// StampWith has the fakes date events by now instead of real time.
func (k *Kit) StampWith(now func() time.Time) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.now = now
}

func (k *Kit) worldTime() time.Time {
	k.mu.Lock()
	now := k.now
	k.mu.Unlock()
	if now == nil {
		return time.Now()
	}
	return now()
}

// OnTranscriptWrite runs step after each transcript write a fake makes, before that write returns to the fake.
func (k *Kit) OnTranscriptWrite(step func()) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.onTranscript = step
}

func (f *fake) exited() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.exitCode == nil {
		return -1
	}
	return *f.exitCode
}

func launchFailure(f *fake) string {
	return fmt.Sprintf("fake %s for session %q failed to launch: %s (argv %q)", f.Harness, f.AttnSessionID, f.Error, f.Argv)
}

func (k *Kit) fail(failure string) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.failures = append(k.failures, failure)
}

func (k *Kit) failureSummary() string {
	k.mu.Lock()
	defer k.mu.Unlock()
	if len(k.failures) == 0 {
		return ""
	}
	return "; " + strings.Join(k.failures, "; ")
}

// FinishLaunches waits until each fake agent that has booted reports its launch to its daemon; call it before the daemon
// stops. It does not wait for an agent parked at its terminal for a person, and no agent boots or resumes after the call.
// A launch still under way after HangGuard fails the test.
func (k *Kit) FinishLaunches() {
	k.t.Helper()
	k.mu.Lock()
	k.finished = true
	k.mu.Unlock()
	var guard <-chan time.Time
	for {
		f, step := k.launchUnderWay()
		if f == nil {
			return
		}
		if guard == nil {
			guard = time.After(HangGuard)
		}
		select {
		case <-step:
		case <-f.peer.done:
			k.stepped(f)
		case <-guard:
			k.t.Errorf("fakeagent: the fake agent in terminal %s was still launching %s after the test ended%s", k.terminalLaunching(), HangGuard, k.failureSummary())
			return
		}
	}
}

func (k *Kit) stepping(f *fake) bool {
	k.mu.Lock()
	defer k.mu.Unlock()
	if k.finished {
		return false
	}
	k.launching[f] = make(chan struct{})
	return true
}

func (k *Kit) stepped(f *fake) {
	k.mu.Lock()
	defer k.mu.Unlock()
	if step, ok := k.launching[f]; ok {
		close(step)
		delete(k.launching, f)
	}
}

func (k *Kit) launchUnderWay() (*fake, chan struct{}) {
	k.mu.Lock()
	defer k.mu.Unlock()
	for f, step := range k.launching {
		return f, step
	}
	return nil, nil
}

func (k *Kit) terminalLaunching() string {
	k.mu.Lock()
	defer k.mu.Unlock()
	for f := range k.launching {
		return f.terminal
	}
	return ""
}

func (k *Kit) StopCodexServers() {
	k.mu.Lock()
	servers := slices.Clone(k.servers)
	k.mu.Unlock()
	if len(servers) == 0 {
		return
	}
	for _, f := range servers {
		if uc, ok := f.peer.conn.(*net.UnixConn); ok {
			f.peer.writeMu.Lock()
			_ = uc.CloseWrite()
			f.peer.writeMu.Unlock()
		}
	}
	ctx, cancel := context.WithTimeout(context.Background(), HangGuard)
	defer cancel()
	for _, f := range servers {
		select {
		case <-f.peer.done:
		case <-ctx.Done():
			return
		}
	}
}

func (k *Kit) verify() {
	ctx, cancel := context.WithTimeout(context.Background(), HangGuard)
	defer cancel()
	k.mu.Lock()
	fakes := slices.Clone(k.fakes)
	k.mu.Unlock()
	for _, f := range fakes {
		select {
		case <-f.peer.done:
		case <-ctx.Done():
			k.fail(fmt.Sprintf("fake %s %s (pid %d) was still running after the daemon stopped", f.Harness, f.Role, f.Pid))
			_ = syscall.Kill(f.Pid, syscall.SIGKILL)
		}
	}
	for _, f := range fakes {
		if f.Role == roleCodexServer {
			_ = os.RemoveAll(filepath.Dir(codexListenPath(f.Argv)))
		}
	}
	k.failUnansweredHeadlessTasks()
	_ = k.control.Close()
	for _, f := range fakes {
		f.peer.close()
	}
	k.mu.Lock()
	defer k.mu.Unlock()
	for _, failure := range k.failures {
		k.t.Errorf("fakeagent: %s", failure)
	}
}

func (k *Kit) AwaitExited() {
	k.t.Helper()
	k.mu.Lock()
	fakes := slices.Clone(k.fakes)
	k.mu.Unlock()
	deadline := time.After(HangGuard)
	for _, f := range fakes {
		select {
		case <-f.peer.done:
		case <-deadline:
			k.t.Fatalf("fake %s %s (pid %d) still runs %s after its host went down", f.Harness, f.Role, f.Pid, HangGuard)
		}
	}
}
