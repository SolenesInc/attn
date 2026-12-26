package main_test

import (
	"fmt"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"regexp"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/procwait"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/switchpractice"
	"github.com/victorarias/attn/internal/testworld"
)

// practiceMakefile takes the app tree of the home.
const practiceMakefile = `install-staged:
	rm -rf "%[1]s"
	mkdir -p "%[1]s/bin"
	cp attn attnd "%[1]s/bin/"
	"%[1]s/bin/attnd" daemon ensure
`

const practiceShell = fakeagent.Harness(protocol.SessionAgentShell)

// updatesItself is false on a Mac, where an update installs into the user's own Applications folder. There a change swaps
// the programs and starts attn as the app does, which replaces the daemon.
const updatesItself = runtime.GOOS == "linux"

type practiceHome struct {
	*testworld.Stack
	tree      string
	applied   *testworld.Pause
	replaced  bool
	build     string
	app       *testworld.Peer
	home      string
	work      string
	shells    map[string]string
	agent     *fakeagent.Run
	agentID   string
	member    string
	hangs     *fakeagent.Run
	chat      string
	said      []string
	closed    string
	ask       string
	seeds     map[string]string
	check     int
	typed     *livedoc.Document
	asks      int
	ssh       *testworld.SSH
	outposts  []*practiceOutpost
	worktrees *practiceWorktrees
	// copied numbers the settings that show an outpost's copy to be up to date.
	copied int
}

func newPracticeHome(t *testing.T, first string) *practiceHome {
	t.Helper()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex, practiceShell))
	h := &practiceHome{Stack: s, build: first, tree: filepath.Join(s.Dir, "share", "attn"), shells: map[string]string{}, seeds: map[string]string{}}
	copyPair(t, first, filepath.Join(h.tree, "bin"))
	s.RunFrom(filepath.Join(h.tree, "bin", "attn"))
	s.Vars = append(s.Vars, "HOME="+t.TempDir(), "XDG_DATA_HOME="+filepath.Join(s.Dir, "share"), "SHELL=/bin/bash")
	h.prepareOutposts(t, first)
	s.AskAtEveryPoint()
	if updatesItself {
		h.applied = s.PauseEvery(pausepoint.UpdateApplyFinished)
	}
	s.Start()
	h.app = s.App()
	s.FreeWSPort()
	h.addOutposts(t)
	return h
}

func copyPair(t *testing.T, attn, dir string) {
	t.Helper()
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"attn", "attnd"} {
		testworld.ReplaceFile(t, filepath.Join(filepath.Dir(attn), name), filepath.Join(dir, name))
	}
}

func (h *practiceHome) fill(t *testing.T) {
	t.Helper()
	enableAsks(t, h.app)
	requireStdout(t, h.Attn("settings", "set", "garden_v2_enabled", "true"), "true")
	requireStdout(t, h.Attn("seed", "bed", "add", practiceBed), practiceBed)
	h.home = h.app.SelectedProfile()
	h.agentID = h.Spawn(h.app, fakeagent.Claude, h.Path("shop"))
	h.agent = h.Launched(h.agentID)
	h.agent.Input("Look at the cache.")
	h.agent.Prompted()
	h.agent.Reply("The cache is cold.")
	h.hangs = h.Launched(h.Spawn(h.app, fakeagent.Claude, h.Path("hangs")))
	h.answer(t, h.hangs)
	requireStdout(t, h.Attn("settings", "set", "chat_agents_enabled", "true"), "true")
	awaitAgentAvailable(h.app, fakeagent.Codex)
	h.chat = h.Spawn(h.app, fakeagent.Codex, h.Path("chat"), inChat)
	h.talk(t)
	h.closed = h.Spawn(h.app, practiceShell, h.Path("closed"))
	h.app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(h.closed)})
	testworld.Await(h.app, protocol.EventSessionCloseResult, func(r protocol.SessionCloseResultMessage) bool { return string(r.SessionID) == h.closed && r.Accepted })

	h.plant(t, "Pick the cache store")
	seedAs(t, h.Stack, h.agentID, "tend", h.seeds["Pick the cache store"])
	seedAs(t, h.Stack, h.agentID, "note", h.seeds["Pick the cache store"], "-m", "Redis looks right.")
	h.plant(t, "Warm the cache")
	asked := h.Run(testworld.Invocation{Args: []string{"ask"}, Session: h.agentID, Stdin: ":::question\nWhich store keeps the cache?\n- [ ] Postgres\n- [ ] Redis\n:::\n"})
	found := regexp.MustCompile(`^Asked (a-[0-9a-z]{6})`).FindStringSubmatch(asked.Stdout)
	if asked.Code != 0 || found == nil {
		t.Fatalf("attn ask: %+v", asked)
	}
	h.ask = found[1]

	giveMemberClaude(t, h.Stack, "chief")
	h.member, _ = startMemberRun(t, h.Stack, "chief")
	h.check = applyDirectoryAutomation(t, h.Stack, "Check", h.Path("shop"))
	applyScheduledAutomation(t, h.Stack, "Nightly", "30 3 * * *", h.Path("shop"))

	notes := filepath.Join(h.Dir, "notebook")
	if err := os.MkdirAll(notes, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(notes, "plan.md"), []byte("one two\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	h.typed = liveDocOf(t, openLiveDoc(t, h.app, "plan.md").Document)

	created := testworld.Request(h.app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "work", Name: "Work"},
		protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "work" })
	if !created.Success {
		t.Fatalf("create Work: %+v", created)
	}
	h.work = created.Profile.ID
	for name, app := range map[string]*testworld.Peer{"home": h.app, "work": h.AppOn(h.work)} {
		id := h.Spawn(app, practiceShell, h.Path(name))
		app.TypeLine(id, "kept="+name+"; echo ready-$kept")
		app.AwaitScreen(id, "ready-"+name)
		h.shells[name] = id
	}
	for _, o := range h.outposts {
		o.fill(t, h)
	}
	h.worktrees = newPracticeWorktrees(t, h, h.Stack, "", func(args ...string) testworld.Result {
		return h.Run(testworld.Invocation{Args: args, Session: h.agentID})
	})
}

// talk says something new in the chat, which answers and still holds all that was said before.
func (h *practiceHome) talk(t *testing.T) {
	t.Helper()
	words := fmt.Sprintf("say-%d", len(h.said)+1)
	h.said = append(h.said, words)
	from := len(h.app.Log())
	sendToChat(t, h.app, h.chat, words, words)
	if got := h.AwaitACPRead(acpPrompt).Text; got != words {
		t.Fatalf("the chat's agent took %q, want %q", got, words)
	}
	testworld.AwaitSessionSince(h.app, from, h.chat, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	rows, failure := testworld.ChatRows(h.app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(h.chat)})
	for _, said := range h.said {
		if failure != "" || !strings.Contains(string(rows), said+"\"") {
			t.Fatalf("the chat reads %s (%s), want %q in it", rows, failure, said)
		}
	}
}

func (h *practiceHome) asAgent(t *testing.T, answer any, args ...string) {
	t.Helper()
	ran := h.Run(testworld.Invocation{Args: args, Session: h.agentID})
	if ran.Code != 0 {
		t.Fatalf("attn %q exited %d: %s", args, ran.Code, ran.Stderr)
	}
	ran.JSON(t, answer)
}

func (h *practiceHome) plant(t *testing.T, title string) {
	t.Helper()
	var seed protocol.Seed
	h.asAgent(t, &seed, "seed", "plant", title, "-m", "Body of "+title+".", "--json")
	h.seeds[title] = seed.ID
}

func (h *practiceHome) typeUnsaved(t *testing.T, text string) {
	t.Helper()
	opened := openLiveDoc(t, h.app, "plan.md")
	h.typed = liveDocOf(t, opened.Document)
	h.app.Send(protocol.LiveDocOpMessage{Cmd: protocol.CmdLiveDocOp, Doc: protocol.Deref(opened.Doc), Client: protocol.Deref(opened.Client), Op: protocol.LiveDocOp{ID: text, Base: protocol.Deref(opened.Rev), Splices: []protocol.LiveDocSplice{{At: 0, Ins: protocol.Ptr(text + " ")}}}})
	confirmed := testworld.Await(h.app, protocol.EventLiveDocOps, func(m protocol.LiveDocOpsMessage) bool {
		return len(m.Entries) == 1 && m.Entries[0].Op != nil && m.Entries[0].Op.ID == text
	}).Entries[0]
	var op livedoc.Op
	recode(t, confirmed.Op, &op)
	if err := h.typed.Apply(op, livedoc.ByUser()); err != nil {
		t.Fatal(err)
	}
}

// change gives the running home the build at attn as make install does: the staged attnd asks the daemon for the update.
// A daemon that reaches the pause point kill is killed there. attn is then started again as the app starts it, and a home
// that went back to the build it had gets the update once more. It returns what each start changed in the databases.
func (h *practiceHome) change(t *testing.T, attn, version, kill string) []map[string][]string {
	t.Helper()
	if !updatesItself {
		return []map[string][]string{h.swap(t, attn, version, kill)}
	}
	before, stored := h.version(t), h.databases(t)
	var steps []map[string][]string
	if kill != "" {
		killed := h.PauseEvery(kill)
		update := h.stage(t, attn)
		pid := killed.Await()
		h.PassesOf(kill)
		h.kill(t, pid)
		killed.Release()
		if kill != pausepoint.UpdateOutpostsStaged {
			h.applied.Take()()
		}
		h.childGone()
		h.ensure(t)
		got := update.Wait()
		now := h.version(t)
		if now == before {
			h.sendsToOutposts(t, h.build)
		}
		t.Logf("killed at %s on the way from %s to %s: the home runs %s, and the update exited %d", kill, before, version, now, got.Code)
		h.app = h.App()
		steps = append(steps, stored.Changes(h.databases(t)))
		if now == version {
			return steps
		}
		if now != before {
			t.Fatalf("killed at %s, the home runs %s, want %s or %s", kill, now, before, version)
		}
		h.requireAsItWas(t)
		h.sendsToOutposts(t, attn)
		stored = h.databases(t)
	}
	update := h.stage(t, attn)
	resume := h.applied.Take()
	h.childGone()
	h.app = h.App()
	resume()
	if got := update.Wait(); got.Code != 0 {
		t.Fatalf("the staged update exited %d\n%s\n%s\n%s", got.Code, got.Stdout, got.Stderr, h.updateLogs(t))
	}
	if now := h.version(t); now != version {
		t.Fatalf("after the update the home runs %s, want %s", now, version)
	}
	return append(steps, stored.Changes(h.databases(t)))
}

func (h *practiceHome) swap(t *testing.T, attn, version, kill string) map[string][]string {
	t.Helper()
	stored := h.databases(t)
	copyPair(t, attn, filepath.Join(h.tree, "bin"))
	h.ClosePeers()
	if kill != "" {
		killed := h.PauseEvery(kill)
		starting := h.Launch(testworld.Invocation{Binary: "/bin/sh", Args: h.ensureArgs(), Env: h.PauseEnv()})
		pid := killed.Await()
		h.PassesOf(kill)
		h.kill(t, pid)
		killed.Release()
		got := starting.Wait()
		t.Logf("killed at %s on the way to %s: attnd daemon ensure exited %d", kill, version, got.Code)
	}
	h.ensure(t)
	h.childGone()
	h.app = h.App()
	if now := h.version(t); now != version {
		t.Fatalf("after the change the home runs %s, want %s", now, version)
	}
	return stored.Changes(h.databases(t))
}

func (h *practiceHome) stage(t *testing.T, attn string) *testworld.Running {
	t.Helper()
	checkout := t.TempDir()
	copyPair(t, attn, checkout)
	if err := os.WriteFile(filepath.Join(checkout, "Makefile"), fmt.Appendf(nil, practiceMakefile, h.tree), 0o644); err != nil {
		t.Fatal(err)
	}
	h.ClosePeers()
	return h.Launch(testworld.Invocation{Binary: filepath.Join(checkout, "attnd"), Args: []string{"update", "start", "--staged", checkout}})
}

// childGone waits once for the daemon that the stack itself started. attn starts every later one.
func (h *practiceHome) childGone() {
	if !h.replaced {
		h.AwaitDaemonReplaced()
		h.replaced = true
	}
}

func (h *practiceHome) kill(t *testing.T, pid int) {
	t.Helper()
	if err := syscall.Kill(pid, syscall.SIGKILL); err != nil {
		t.Fatalf("kill the daemon, process %d: %v", pid, err)
	}
	if exited, err := procwait.Exited(pid, fakeagent.HangGuard); err != nil || !exited {
		t.Fatalf("the killed daemon, process %d, still runs: %v", pid, err)
	}
}

func (h *practiceHome) running(t *testing.T) int { return runningIn(t, h.Dir) }

func runningIn(t *testing.T, dataDir string) int {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join(dataDir, "attn.pid"))
	if err != nil {
		t.Fatal(err)
	}
	pid, err := strconv.Atoi(strings.TrimSpace(string(raw)))
	if err != nil {
		t.Fatal(err)
	}
	return pid
}

func (h *practiceHome) killRunning(t *testing.T) {
	t.Helper()
	pid := h.running(t)
	h.ClosePeers()
	h.kill(t, pid)
	h.ensure(t)
	h.app = h.App()
}

// requireProgram tells the daemons apart by their files, because a Go and a Rust attnd of one version report the same.
func (h *practiceHome) requireProgram(t *testing.T, attn string) {
	t.Helper()
	requireRuns(t, h.running(t), filepath.Join(h.tree, "bin", "attnd"), attn)
}

func requireRuns(t *testing.T, pid int, path, attn string) {
	t.Helper()
	program, err := switchpractice.ProgramOf(pid)
	if err != nil {
		t.Fatal(err)
	}
	if strings.TrimSuffix(program, " (deleted)") != path {
		t.Fatalf("the daemon runs %s, want %s", program, path)
	}
	requireSameProgram(t, program, attn)
}

// requireSameProgram compares the program with the attnd beside attn.
func requireSameProgram(t *testing.T, program, attn string) {
	t.Helper()
	if output, err := exec.Command("cmp", program, filepath.Join(filepath.Dir(attn), "attnd")).CombinedOutput(); err != nil {
		t.Fatalf("the daemon runs another program: %v\n%s", err, output)
	}
}

// ensureArgs start the daemon by a shell, which keeps the stack from handing over the port that it gave up.
func (h *practiceHome) ensureArgs() []string {
	return []string{"-c", "exec \"$0\" daemon ensure", filepath.Join(h.tree, "bin", "attnd")}
}

// ensure starts the daemon as the app does.
func (h *practiceHome) ensure(t *testing.T) {
	t.Helper()
	got := h.Run(testworld.Invocation{Binary: "/bin/sh", Args: h.ensureArgs(), Env: h.PauseEnv()})
	if got.Code != 0 {
		t.Fatalf("attnd daemon ensure exited %d: %s", got.Code, got.Stderr)
	}
}

func (h *practiceHome) version(t *testing.T) string {
	t.Helper()
	got := h.Attn("update", "status", "--json")
	var status protocol.UpdateStatus
	got.JSON(t, &status)
	return status.Version
}

func (h *practiceHome) updateLogs(t *testing.T) string {
	t.Helper()
	paths, err := filepath.Glob(filepath.Join(h.Dir, "update-logs", "*.log"))
	if err != nil {
		t.Fatal(err)
	}
	var out strings.Builder
	for _, path := range paths {
		raw, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		out.Write(raw)
	}
	return out.String()
}

func (h *practiceHome) requireAsItWas(t *testing.T) {
	t.Helper()
	for name, id := range h.shells {
		app := h.app
		if name == "work" {
			app = h.AppOn(h.work)
		}
		h.asks++
		app.TypeLine(id, fmt.Sprintf("echo still-$kept-%d", h.asks))
		app.AwaitScreen(id, fmt.Sprintf("still-%s-%d", name, h.asks))
	}
	h.agent.Input("And now?")
	h.agent.Prompted()
	h.agent.Reply("Still cold.")
	h.talk(t)
	h.worktrees.requireAsItWas(t)
	for _, o := range h.outposts {
		if !o.gone {
			o.requireAsItWas(t, h)
		}
	}
	if got := liveDocOf(t, openLiveDoc(t, h.app, "plan.md").Document); !reflect.DeepEqual(got, h.typed) {
		t.Errorf("the document is\n%+v\nwant\n%+v", got, h.typed)
	}
	if listed := h.Run(testworld.Invocation{Args: []string{"ask", "list"}, Session: h.agentID}); !strings.Contains(listed.Stdout, h.ask) {
		t.Errorf("attn ask list: %+v, want %s in it", listed, h.ask)
	}
	for title, id := range h.seeds {
		if shown := showSeed(t, h.Stack, h.agentID, id); shown.Seed.Title != title || !strings.Contains(shown.Seed.Body, "Body of "+title) {
			t.Errorf("seed %s is %+v", id, shown.Seed)
		}
	}
	var members []protocol.CrewMember
	h.asAgent(t, &members, "crew", "list", "--json")
	if !slices.ContainsFunc(members, func(m protocol.CrewMember) bool {
		return m.ID == "chief" && string(protocol.Deref(m.BindingSession)) == h.member
	}) {
		t.Errorf("the crew is %+v, want the Chief in session %s", members, h.member)
	}
}

func (h *practiceHome) databases(t *testing.T) switchpractice.Tables[string] {
	t.Helper()
	read, err := switchpractice.Read(h.Dir, switchpractice.Printed)
	if err != nil {
		t.Fatal(err)
	}
	return read
}

type build struct{ attn, version string }

// walk makes a home on the first build and gives it each next one, with use in between.
func walk(t *testing.T, builds []build, kill string) []map[string][]string {
	t.Helper()
	h := newPracticeHome(t, builds[0].attn)
	h.fill(t)
	var steps []map[string][]string
	for n, next := range builds[1:] {
		h.typeUnsaved(t, fmt.Sprintf("typed-%d", n))
		h.close(t)
		steps = append(steps, h.changeWithOutposts(t, next, kill)...)
		h.requireProgram(t, next.attn)
		h.reopen(t)
		h.requireAsItWas(t)
		h.plant(t, fmt.Sprintf("Planted after change %d", n+1))
		h.worktrees.use(t, n+1)
		h.typeUnsaved(t, fmt.Sprintf("used-%d", n))
		h.killRunning(t)
		h.requireProgram(t, next.attn)
		h.requireAsItWas(t)
		for _, o := range h.outposts {
			o.reconnectedWithoutRepair(t, h)
			o.killed(t, h)
			o.requireAsItWas(t, h)
			o.requireProgram(t, next.attn)
			o.worktrees.use(t, n+1)
		}
	}
	for _, o := range h.outposts {
		o.requireConversationKnown(t, h)
	}
	h.requireFinished(t)
	return steps
}

func (h *practiceHome) answer(t *testing.T, agent *fakeagent.Run) {
	t.Helper()
	agent.Input("Are you there?")
	agent.Prompted()
	agent.Reply("Here.")
}

// close closes an agent that hangs. Its terminal ends only when attn has given up waiting, so a change can come in between.
func (h *practiceHome) close(t *testing.T) {
	t.Helper()
	if err := syscall.Kill(h.hangs.PID, syscall.SIGSTOP); err != nil {
		t.Fatal(err)
	}
	closed := testworld.Request(h.app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(h.hangs.SessionID)}, protocol.EventSessionCloseResult,
		func(r protocol.SessionCloseResultMessage) bool { return string(r.SessionID) == h.hangs.SessionID })
	if !closed.Accepted {
		t.Fatalf("close the agent %s: %+v", h.hangs.SessionID, closed)
	}
	if !h.closes(t) {
		t.Fatalf("the close of %s ended before the change", h.hangs.SessionID)
	}
}

// reopen brings the agent back, for which a daemon waits until its close has ended.
func (h *practiceHome) reopen(t *testing.T) {
	t.Helper()
	if _, err := h.Client().SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(h.hangs.SessionID)}); err != nil {
		t.Fatalf("reopen %s, which closed before the change: %v", h.hangs.SessionID, err)
	}
	h.hangs = h.Launched(h.hangs.SessionID)
	if !h.hangs.Resumed {
		t.Errorf("the reopened session %s has a new conversation", h.hangs.SessionID)
	}
	h.answer(t, h.hangs)
	if h.closes(t) {
		t.Errorf("the reopened session %s still counts as closing", h.hangs.SessionID)
	}
}

func (h *practiceHome) closes(t *testing.T) bool {
	t.Helper()
	for id := range h.databases(t)["home.db session_teardown_tombstones"].Rows {
		if strings.Contains(id, h.hangs.SessionID) {
			return true
		}
	}
	return false
}

// requireFinished waits until no job runs and requires that none is left as running, and that every row which waited for an
// outpost has gone there. A row that changes again gets a new id.
func (h *practiceHome) requireFinished(t *testing.T) {
	t.Helper()
	const outbox = "home.db outpost_outbox"
	queued := h.databases(t)[outbox].Rows
	for _, o := range h.outposts {
		// The home takes the rows of one round out of the queue before it sends the next.
		o.requireCopied(t, h)
		o.requireCopied(t, h)
		o.AwaitJobsSettled()
	}
	h.AwaitJobsSettled()
	home := h.databases(t)
	for id := range home[outbox].Rows {
		if row, waited := queued[id]; waited {
			t.Errorf("a row still waits for an outpost: %q", row)
		}
	}
	for _, o := range h.outposts {
		requireNoneRuns(t, o.name, o.databases(t))
	}
	requireNoneRuns(t, "the home", home)
}

func requireNoneRuns(t *testing.T, machine string, stored switchpractice.Tables[string]) {
	t.Helper()
	jobs := stored["home.db jobs"]
	state := slices.Index(jobs.Columns, "state")
	for _, job := range jobs.Rows {
		if job[state] == `string:"running"` {
			t.Errorf("a job is left as running on %s: %q", machine, job)
		}
	}
}

// inProgress changes with the work that a comparison catches: a job that runs, rows on their way to an outpost, or a close
// that the next daemon takes up again. A control does not always show it, and requireFinished and reopen see that the
// work ends.
var inProgress = []string{"home.db session_teardown_tombstones.requested_at", "home.db jobs.attempts", "home.db jobs.result", "home.db jobs.state", "home.db jobs.last_error", "home.db outpost_outbox +", "home.db outpost_outbox -"}

// outpostShellTurn is set at some starts for an idle shell on an outpost. Go did it in 1 of 10 walks between Go daemons.
const outpostShellTurn = "outpost's mirror.db session_runtime.turn_opened_at"

// lateTranscriptPath can change at any start: the path that an agent on an outpost reports when it starts can be lost until
// a daemon has been replaced. Go lost it in 5 of 25 walks between Go daemons.
var lateTranscriptPath = []string{"home.db session_runtime.conversation_transcript_path", "outpost's mirror.db session_runtime.conversation_transcript_path"}

func TestTheSwitchToTheRustDaemonAndBack(t *testing.T) {
	rust := os.Getenv("ATTN_PRACTICE_RUST")
	if rust == "" {
		t.Skip("ATTN_PRACTICE_RUST names no attn of the Rust daemon: run scripts/switch-practice.sh")
	}
	builds := func(daemons ...string) []build {
		var out []build
		for n, attn := range daemons {
			version := fmt.Sprintf("%d.0.0", n+1)
			out = append(out, build{testworld.AttnSourceBuildOf(t, attn, version, t.TempDir()), version})
		}
		return out
	}
	goes := testworld.AttnBinary(t)
	control, practised := builds(goes, goes, goes, goes), builds(goes, rust, goes, rust)
	for name, kill := range map[string]string{
		"undisturbed":                                 "",
		"the old daemon killed while it stages":       pausepoint.UpdateOutpostsStaged,
		"the new daemon killed before it opens":       pausepoint.PIDLockTaken,
		"the new daemon killed while it recovers":     pausepoint.DaemonStartupRecovery,
		"the new daemon killed as it finds terminals": pausepoint.DaemonTerminalsFound,
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			if kill == pausepoint.UpdateOutpostsStaged && !updatesItself {
				t.Skip("no update is staged here")
			}
			usual := map[string]bool{outpostShellTurn: true}
			for _, change := range lateTranscriptPath {
				usual[change] = true
			}
			for _, change := range inProgress {
				usual[change], usual["outpost's "+change] = true, true
			}
			for _, step := range walk(t, control, kill) {
				for change := range step {
					usual[change] = true
				}
			}
			for n, step := range walk(t, practised, kill) {
				t.Logf("start %d changed %s", n+1, strings.Join(slices.Sorted(maps.Keys(step)), ", "))
				for _, change := range slices.Sorted(maps.Keys(step)) {
					if !usual[change] {
						t.Errorf("start %d: only the switch changed %s:\n%s", n+1, change, strings.Join(step[change], "\n"))
					}
				}
			}
		})
	}
}
