package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"database/sql"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

var crewHomeLetters = map[string]string{
	"alder":   "2026-08-10T19-20Z-alder.md",
	"keel":    "2026-08-13T22-10Z-keel.md",
	"trellis": "2026-08-13T22-20Z-trellis.md",
}

func startCrewDay(t *testing.T, w *world, settings map[string]string) (*testworld.Peer, *terminalClaude) {
	t.Helper()
	writeCrewCharter(t, w, "trellis")
	w.restart()
	app, cli := w.App(), w.Client()
	for key, value := range settings {
		setSetting(t, app, key, value)
	}
	day := w.bootTerminalClaude(t, string(startCrew(t, cli, "trellis", "").SessionID))
	day.reply("Ready. <!-- attn:state=idle -->")
	return app, day
}

func pastedContaining(term *testworld.Terminal, text string) int {
	count := 0
	for _, pasted := range term.Pasted() {
		if strings.Contains(pasted, text) {
			count++
		}
	}
	return count
}

func newCrewWorld(t *testing.T, agents ...fakeagent.Harness) *world {
	t.Helper()
	w := &world{World: prepareWorld(t, agents...)}
	writeCrewHomes(t, w)
	w.start()
	return w
}

func newCrewWorldBesideOthers(t *testing.T, agents ...fakeagent.Harness) *world {
	t.Helper()
	w := &world{World: testworld.Prepare(t, testworld.AttnBinary(t), agents...), besideOthers: true}
	writeCrewHomes(t, w)
	w.start()
	return w
}

func writeCrewHomes(t *testing.T, w *world) {
	t.Helper()
	for member, letter := range crewHomeLetters {
		writeCrewHomeFile(t, w, member, crew.CharterFileName, "# "+member+"\n\nWhat I care about.\n")
		writeCrewHomeFile(t, w, member, filepath.Join(crew.HandoffsDirName, letter), "Where I left off.\n")
	}
}

func crewHome(w *world, member string) string {
	return filepath.Join(w.Dir, crew.HomesDirName, member)
}

func writeCrewHomeFile(t *testing.T, w *world, member, name, body string) string {
	t.Helper()
	path := filepath.Join(crewHome(w, member), name)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

func crewRoster(t *testing.T, cli *client.Client) []protocol.CrewMember {
	t.Helper()
	roster, err := cli.CrewList()
	if err != nil {
		t.Fatalf("crew list: %v", err)
	}
	return roster.Members
}

func crewRosterMember(t *testing.T, cli *client.Client, id string) protocol.CrewMember {
	t.Helper()
	members := crewRoster(t, cli)
	index := slices.IndexFunc(members, func(m protocol.CrewMember) bool { return m.ID == id })
	if index < 0 {
		t.Fatalf("no member %q in the roster", id)
	}
	return members[index]
}

func rosterIDs(members []protocol.CrewMember) []string {
	ids := make([]string, len(members))
	for i, member := range members {
		ids[i] = member.ID
	}
	slices.Sort(ids)
	return ids
}

func memberOf(members []protocol.CrewMember, id string) (protocol.CrewMember, bool) {
	at := slices.IndexFunc(members, func(m protocol.CrewMember) bool { return m.ID == id })
	if at < 0 {
		return protocol.CrewMember{}, false
	}
	return members[at], true
}

func startCrew(t *testing.T, cli *client.Client, member, agent string) *protocol.CrewStartResult {
	t.Helper()
	if agent == "" {
		giveImportedMemberAHarness(t, cli, member)
	}
	woken, err := cli.CrewStart(member, agent, "")
	if err != nil {
		t.Fatalf("wake %s: %v", member, err)
	}
	return woken
}

func crewStartFrom(t *testing.T, cli *client.Client, member string, source protocol.SessionID) (*protocol.CrewStartResult, error) {
	t.Helper()
	giveImportedMemberAHarness(t, cli, member)
	return cli.CrewStart(member, "", source)
}

func giveImportedMemberAHarness(t *testing.T, cli *client.Client, member string) {
	t.Helper()
	listed, err := cli.CrewListAll()
	if err != nil {
		t.Fatalf("crew list: %v", err)
	}
	for _, m := range listed.Members {
		if strings.EqualFold(m.ID, member) || strings.EqualFold(m.Name, member) {
			if protocol.Deref(m.Agent) == "" && !protocol.Deref(m.Chief) {
				setCrew(t, cli, member, protocol.CrewSetMessage{Agent: protocol.Ptr("claude")})
			}
			return
		}
	}
}

func setCrew(t *testing.T, cli *client.Client, member string, change protocol.CrewSetMessage) protocol.CrewMember {
	t.Helper()
	set, err := cli.CrewSetMessage(protocol.CrewSetMessage{Member: member, Cwd: change.Cwd, Agent: change.Agent, Kind: change.Kind, Model: change.Model, Effort: change.Effort, AwarenessDirs: change.AwarenessDirs})
	if err != nil {
		t.Fatalf("crew set %s: %v", member, err)
	}
	return *set
}

func crewSessionCount(t *testing.T, cli *client.Client) int {
	t.Helper()
	list, err := cli.List("")
	if err != nil {
		t.Fatal(err)
	}
	return len(list.Sessions)
}

func crewErrorContains(t *testing.T, err error, wants ...string) {
	t.Helper()
	if err == nil {
		t.Fatalf("succeeded, want a refusal naming %q", wants)
	}
	for _, want := range wants {
		if !strings.Contains(err.Error(), want) {
			t.Errorf("refusal %q does not name %q", err, want)
		}
	}
}

func crewLaunchFlag(argv []string, flag string) string {
	index := slices.Index(argv, flag)
	if index < 0 || index+1 >= len(argv) {
		return ""
	}
	return argv[index+1]
}

func TestWakingAMemberStartsOneDayWhereItWorksAndBindsItOnTheRoster(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()
	workDir := w.Path("trellis-work")
	if err := os.MkdirAll(workDir, 0o755); err != nil {
		t.Fatal(err)
	}
	setCrew(t, cli, "trellis", protocol.CrewSetMessage{Cwd: protocol.Ptr(workDir)})

	woken := startCrew(t, cli, "Trellis", "")
	if woken.Member != "trellis" || woken.AlreadyInSession || string(woken.ProfileID) != app.SelectedProfile() {
		t.Fatalf("wake = %+v, want a fresh trellis day in the member's profile %s", woken, app.SelectedProfile())
	}
	w.Launched(string(woken.SessionID))
	session := testworld.AwaitSession(app, string(woken.SessionID), func(s protocol.Session) bool { return protocol.Deref(s.CrewMember) == "trellis" })
	if string(session.Directory) != workDir || session.Label != "Trellis" || session.ProfileID != woken.ProfileID {
		t.Errorf("day = dir %q label %q profile %q, want %q, Trellis, %q", session.Directory, session.Label, session.ProfileID, workDir, woken.ProfileID)
	}
	testworld.Await(app, protocol.EventCrewUpdated, func(e protocol.CrewUpdatedMessage) bool {
		return slices.ContainsFunc(e.Members, func(m protocol.CrewMember) bool {
			return m.ID == "trellis" && protocol.Deref(m.BindingSession) == woken.SessionID
		})
	})
	if got := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession); got != woken.SessionID {
		t.Fatalf("roster binding = %q, want %q", got, woken.SessionID)
	}

	again := startCrew(t, cli, "trellis", "")
	if !again.AlreadyInSession || again.SessionID != woken.SessionID {
		t.Fatalf("second wake = %+v, want the live day %s", again, woken.SessionID)
	}

	keel := startCrew(t, cli, "keel", "")
	w.Launched(string(keel.SessionID))
	homeDay := testworld.AwaitSession(app, string(keel.SessionID), func(s protocol.Session) bool { return s.Directory != "" })
	if string(homeDay.Directory) != crewHome(w, "keel") {
		t.Errorf("a member with no recorded cwd launched in %q, want its home %q", homeDay.Directory, crewHome(w, "keel"))
	}

	if got := crewSessionCount(t, cli); got != 2 {
		t.Errorf("sessions = %d, want one day per woken member", got)
	}
}

func TestCrewHomesJoinTheRosterAndAMemberWhoseSessionEndsIsReleasedForAFreshStart(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newCrewWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()

	members := crewRoster(t, cli)
	if got, want := rosterIDs(members), []string{"alder", "chief", "keel", "trellis"}; !slices.Equal(got, want) {
		t.Fatalf("roster = %v, want the 3 homes on disk and the Chief: %v", got, want)
	}
	for _, member := range members {
		if member.BindingSession != nil {
			t.Errorf("%s was imported awake in %s", member.ID, *member.BindingSession)
		}
		if _, err := os.Stat(member.CharterPath); err != nil {
			t.Errorf("%s's charter path does not point at its charter: %v", member.ID, err)
		}
	}

	first := startCrew(t, cli, "alder", "")
	w.Launched(string(first.SessionID)).Exit(1)
	testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return e.SessionID == first.SessionID })
	if binding := crewRosterMember(t, cli, "alder").BindingSession; binding != nil {
		t.Fatalf("the exited day still holds alder: %s", *binding)
	}
	list, err := cli.List("")
	if err != nil {
		t.Fatal(err)
	}
	if !slices.ContainsFunc(list.Sessions, func(s protocol.Session) bool { return s.ID == first.SessionID }) {
		t.Error("releasing the member erased the exited day's session")
	}

	second := startCrew(t, cli, "alder", "")
	if second.AlreadyInSession || second.SessionID == first.SessionID || protocol.Deref(second.ReleasedSessionID) != first.SessionID {
		t.Fatalf("wake after exit = %+v, want a fresh day naming %s released", second, first.SessionID)
	}
	day := w.Launched(string(second.SessionID))
	day.Prompted()
	day.Reply("Picked up where I left off. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, string(second.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	w.restartHoldingRevives()
	app = w.App()
	cli = w.Client()
	if !slices.ContainsFunc(app.Initial.Sessions, func(s protocol.Session) bool {
		return s.ID == second.SessionID && s.State == protocol.SessionStateRecoverable
	}) {
		t.Fatalf("the day that died with the daemon did not come back recoverable: %+v", app.Initial.Sessions)
	}
	if binding := crewRosterMember(t, cli, "alder").BindingSession; binding != nil {
		t.Fatalf("the recoverable day still holds alder after the restart: %s", *binding)
	}
	third := startCrew(t, cli, "alder", "")
	w.Launched(string(third.SessionID))
	if protocol.Deref(third.ReleasedSessionID) != second.SessionID {
		t.Fatalf("wake after the restart released %q, want %s", protocol.Deref(third.ReleasedSessionID), second.SessionID)
	}

	if err := cli.Unregister(third.SessionID); err != nil {
		t.Fatal(err)
	}
	if binding := crewRosterMember(t, cli, "alder").BindingSession; binding != nil {
		t.Fatalf("the binding survived its closed session: %s", *binding)
	}
}

func TestConcurrentStartsOfOneMemberShareOneSession(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	results := make(chan *protocol.CrewStartResult, 2)
	failures := make(chan error, 2)
	giveImportedMemberAHarness(t, w.Client(), "keel")
	for range 2 {
		go func() {
			woken, err := w.Client().CrewStart("keel", "", "")
			if err != nil {
				failures <- err
				return
			}
			results <- woken
		}()
	}
	var wakes []*protocol.CrewStartResult
	for range 2 {
		select {
		case err := <-failures:
			t.Fatalf("concurrent wake: %v", err)
		case woken := <-results:
			wakes = append(wakes, woken)
		}
	}
	if wakes[0].SessionID != wakes[1].SessionID || wakes[0].AlreadyInSession == wakes[1].AlreadyInSession {
		t.Fatalf("concurrent wakes = %+v and %+v, want one launch and one answer naming the same day", wakes[0], wakes[1])
	}
	w.Launched(string(wakes[0].SessionID))
	if got := crewSessionCount(t, w.Client()); got != 1 {
		t.Fatalf("concurrent wakes left %d sessions, want one", got)
	}
}

func TestCrewStartAndSetRefusalsNameWhatToDo(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()

	_, err := crewStartFrom(t, cli, "nobody", "")
	crewErrorContains(t, err, "attn crew list")

	moved := w.Path("moved")
	if err := os.MkdirAll(moved, 0o755); err != nil {
		t.Fatal(err)
	}
	setCrew(t, cli, "alder", protocol.CrewSetMessage{Cwd: protocol.Ptr(moved)})
	if err := os.RemoveAll(moved); err != nil {
		t.Fatal(err)
	}
	_, err = crewStartFrom(t, cli, "alder", "")
	crewErrorContains(t, err, "Alder launches in", moved, "attn crew set Alder --cwd")
	if binding := crewRosterMember(t, cli, "alder").BindingSession; binding != nil {
		t.Errorf("a refused wake left alder bound to %s", *binding)
	}
	if got := crewSessionCount(t, cli); got != 0 {
		t.Errorf("a refused wake started %d sessions", got)
	}

	missing := w.Path("not-there")
	_, err = cli.CrewSet("keel", protocol.Ptr(missing), nil, nil, nil, nil)
	crewErrorContains(t, err, missing)

	giveImportedMemberAHarness(t, cli, "trellis")
	pinned := setCrew(t, cli, "trellis", protocol.CrewSetMessage{Effort: protocol.Ptr("high")})
	_, err = cli.CrewSet("trellis", nil, protocol.Ptr("nosuchharness"), protocol.Ptr("some-model"), protocol.Ptr("max"), nil)
	crewErrorContains(t, err, "nosuchharness")
	after := crewRosterMember(t, cli, "trellis")
	if after.Revision != pinned.Revision || protocol.Deref(after.Agent) != "claude" || after.Model != nil || protocol.Deref(after.Effort) != "high" {
		t.Fatalf("a refused selection changed trellis: before %+v, after %+v", pinned, after)
	}
}

func TestCrewSetRecordsAndClearsEachFieldIndependently(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude, fakeagent.Codex)
	cli := w.Client()
	giveImportedMemberAHarness(t, cli, "keel")
	workDir, awareness := w.Path("keel-work"), w.Path("keel-notes")
	for _, dir := range []string{workDir, awareness} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}

	set := setCrew(t, cli, "keel", protocol.CrewSetMessage{Cwd: protocol.Ptr(workDir), AwarenessDirs: []string{awareness}})
	if string(protocol.Deref(set.Cwd)) != workDir || !slices.Equal(set.AwarenessDirs, []string{awareness}) {
		t.Fatalf("set = cwd %q dirs %q, want %q and [%q]", protocol.Deref(set.Cwd), set.AwarenessDirs, workDir, awareness)
	}
	setCrew(t, cli, "keel", protocol.CrewSetMessage{AwarenessDirs: []string{}})
	keel := crewRosterMember(t, cli, "keel")
	if len(keel.AwarenessDirs) != 0 || string(protocol.Deref(keel.Cwd)) != workDir {
		t.Fatalf("after clearing awareness dirs keel has cwd %q dirs %q, want %q and none", protocol.Deref(keel.Cwd), keel.AwarenessDirs, workDir)
	}

	setCrew(t, cli, "keel", protocol.CrewSetMessage{Effort: protocol.Ptr("high")})
	switched := setCrew(t, cli, "keel", protocol.CrewSetMessage{Agent: protocol.Ptr("codex")})
	if protocol.Deref(switched.Agent) != "codex" || switched.Effort != nil {
		t.Fatalf("switching harness left agent %q effort %q, want codex with its pins cleared", protocol.Deref(switched.Agent), protocol.Deref(switched.Effort))
	}
	_, err := cli.CrewSet("keel", nil, protocol.Ptr(""), nil, nil, nil)
	crewErrorContains(t, err, "needs a harness")
	if got := crewRosterMember(t, cli, "keel"); protocol.Deref(got.Agent) != "codex" || string(protocol.Deref(got.Cwd)) != workDir {
		t.Fatalf("roster keel = agent %v cwd %q after a refused clear, want codex and %q", protocol.Deref(got.Agent), protocol.Deref(got.Cwd), workDir)
	}
	if home := setCrew(t, cli, "keel", protocol.CrewSetMessage{Cwd: protocol.Ptr("")}); protocol.Deref(home.Cwd) != "" {
		t.Fatalf("an empty cwd left keel in %q, want it back in its home", protocol.Deref(home.Cwd))
	}
}

func TestAStartLaunchesTheMembersHarnessAndEffort(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	cli := w.Client()
	type launch struct {
		harness                 fakeagent.Harness
		model, effort           string
		registeredAgent, roster string
	}
	wake := func(step, member, flag string, want launch) {
		t.Helper()
		woken := startCrew(t, cli, member, flag)
		run := w.Launched(string(woken.SessionID))
		if run.Harness != want.harness {
			t.Errorf("%s: woke on %s, want %s", step, run.Harness, want.harness)
		}
		if got := crewLaunchFlag(run.Argv, "--model"); got != want.model {
			t.Errorf("%s: launched with --model %q, want %q (argv %q)", step, got, want.model, run.Argv)
		}
		if got := crewLaunchFlag(run.Argv, "--effort"); got != want.effort {
			t.Errorf("%s: launched with --effort %q, want %q (argv %q)", step, got, want.effort, run.Argv)
		}
		registered := crewRosterMember(t, cli, member)
		if got := protocol.Deref(registered.Agent); got != want.registeredAgent {
			t.Errorf("%s: roster agent = %q, want %q", step, got, want.registeredAgent)
		}
		if got := protocol.Deref(registered.ResolvedModel); got != want.roster {
			t.Errorf("%s: roster resolved model = %q, want %q", step, got, want.roster)
		}
		if run.Harness == fakeagent.Codex {
			run.Prompted()
			run.Reply("Ready. <!-- attn:state=idle -->")
		}
		if err := cli.Unregister(woken.SessionID); err != nil {
			t.Fatal(err)
		}
	}

	wake("a member given Claude wakes on it with Claude's default model", "trellis", "",
		launch{harness: fakeagent.Claude, model: fakeagent.ClaudeDefaultModel, registeredAgent: "claude"})

	defaultReachesRoster := func(key, value string, resolved func(protocol.CrewMember) string) {
		t.Helper()
		mark := app.EventCount()
		setSetting(t, app, key, value)
		testworld.AwaitSince(app, mark, protocol.EventCrewUpdated, func(e protocol.CrewUpdatedMessage) bool {
			return slices.ContainsFunc(e.Members, func(m protocol.CrewMember) bool { return m.ID == "trellis" && resolved(m) == value })
		})
	}

	defaultReachesRoster("default_terminal_model_claude", "claude-sonnet-fake", func(m protocol.CrewMember) string { return protocol.Deref(m.ResolvedModel) })
	wake("the harness's configured default model wins over the harness's own", "trellis", "",
		launch{harness: fakeagent.Claude, model: "claude-sonnet-fake", registeredAgent: "claude", roster: "claude-sonnet-fake"})

	setCrew(t, cli, "alder", protocol.CrewSetMessage{Agent: protocol.Ptr("codex")})
	wake("a member registered on codex wakes on codex with its default model", "alder", "",
		launch{harness: fakeagent.Codex, model: fakeagent.CodexDefaultModel, registeredAgent: "codex"})
	wake("the flag wins for one day without moving the member", "alder", "claude",
		launch{harness: fakeagent.Claude, model: "claude-sonnet-fake", registeredAgent: "codex"})

	setSetting(t, app, "default_terminal_model_codex", "gpt-5.6-sol")
	wake("a one-day codex wake takes codex's configured default model", "keel", "codex",
		launch{harness: fakeagent.Codex, model: "gpt-5.6-sol"})

	defaultReachesRoster("default_terminal_effort_claude", "medium", func(m protocol.CrewMember) string { return protocol.Deref(m.ResolvedEffort) })
	set := setCrew(t, cli, "trellis", protocol.CrewSetMessage{Effort: protocol.Ptr("HIGH")})
	if protocol.Deref(set.Effort) != "high" || protocol.Deref(set.ResolvedEffort) != "high" {
		t.Fatalf("effort HIGH stored %q resolving to %q, want high", protocol.Deref(set.Effort), protocol.Deref(set.ResolvedEffort))
	}
	wake("a member's effort reaches the launch", "trellis", "",
		launch{harness: fakeagent.Claude, model: "claude-sonnet-fake", effort: "high", registeredAgent: "claude", roster: "claude-sonnet-fake"})

	setCrew(t, cli, "alder", protocol.CrewSetMessage{Effort: protocol.Ptr("high")})
	codexDay := startCrew(t, cli, "alder", "")
	codexRun := w.Launched(string(codexDay.SessionID))
	if !slices.Contains(codexRun.Argv, `model_reasoning_effort="high"`) {
		t.Errorf("a codex member's effort did not reach its launch: argv %q", codexRun.Argv)
	}
	codexRun.Prompted()
	codexRun.Reply("Ready. <!-- attn:state=idle -->")
	if err := cli.Unregister(codexDay.SessionID); err != nil {
		t.Fatal(err)
	}
	plain := w.Spawn(app, fakeagent.Claude, w.Path("plain"))
	if run := w.Launched(plain); strings.Contains(crewLaunchFlag(run.Argv, "--append-system-prompt"), "crew member of this attn home") || slices.Contains(run.Argv, "--add-dir") {
		t.Errorf("a session nobody woke as a member was primed or widened anyway: argv %q", run.Argv)
	}

	cleared := setCrew(t, cli, "trellis", protocol.CrewSetMessage{Effort: protocol.Ptr("")})
	if cleared.Effort != nil || protocol.Deref(cleared.ResolvedEffort) != "medium" {
		t.Fatalf("cleared effort = %v resolving to %q, want unset resolving to the harness default medium", cleared.Effort, protocol.Deref(cleared.ResolvedEffort))
	}
}

func TestRegisteringAsAMemberBindsOneLiveSessionPerMember(t *testing.T) {
	w := newCrewWorld(t)
	cli, app := w.Client(), w.App()
	register := func(session, member string) error {
		return w.InjectCrewSession(session, session, w.Path(session), member)
	}
	bindings := func() map[string]string {
		out := map[string]string{}
		for _, member := range crewRoster(t, cli) {
			out[member.ID] = string(protocol.Deref(member.BindingSession))
		}
		return out
	}

	if err := register("sess-first", "keel"); err != nil {
		t.Fatal(err)
	}
	crewErrorContains(t, register("sess-second", "keel"), "Keel", "sess-fir")
	if err := register("sess-first", "keel"); err != nil {
		t.Fatalf("a member's own session re-announcing itself was refused: %v", err)
	}
	crewErrorContains(t, register("sess-second", "nobody"), "attn crew list")
	if err := register("sess-second", "trellis"); err != nil {
		t.Fatal(err)
	}
	crewErrorContains(t, register("sess-first", "trellis"), "Trellis")
	if got := bindings(); got["keel"] != "sess-first" || got["trellis"] != "sess-second" {
		t.Fatalf("after refused claims the roster binds %v, want keel to sess-first and trellis to sess-second", got)
	}

	if err := register("sess-first", "alder"); err != nil {
		t.Fatal(err)
	}
	if got := bindings(); got["alder"] != "sess-first" || got["keel"] != "" {
		t.Fatalf("a session taking a second name left the roster binding %v, want alder to sess-first and keel released", got)
	}

	refused := outcomeOf(app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: "sess-first", RequestID: protocol.Ptr("close")}, "close")
	if reason := protocol.Deref(refused.Reason); refused.Outcome != protocol.CommandOutcomeRefused || !strings.Contains(reason, "ask Alder to close first") {
		t.Fatalf("closing a member's session from the app = %+v, want it refused", refused)
	}
	ended := crewHandoff(t, cli, "sess-first", "The work is settled.", false)
	if protocol.Deref(ended.Outcome) != protocol.CrewDayCloseClosed {
		t.Fatalf("a handoff with no other harness due = %+v, want the session closed", ended)
	}
	if got := bindings(); got["alder"] != "" || got["trellis"] != "sess-second" {
		t.Fatalf("after its letter the roster binds %v, want alder released and trellis kept", got)
	}
}

func TestARestartReimportsCrewHomesWithoutRewritingTheRoster(t *testing.T) {
	w := newCrewWorld(t)
	cli := w.Client()
	workDir := w.Path("keel-work")
	if err := os.MkdirAll(workDir, 0o755); err != nil {
		t.Fatal(err)
	}
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Cwd: protocol.Ptr(workDir)})

	w.restart()
	cli = w.Client()
	if got, want := rosterIDs(crewRoster(t, cli)), []string{"alder", "chief", "keel", "trellis"}; !slices.Equal(got, want) {
		t.Fatalf("roster after a restart = %v, want %v", got, want)
	}
	if got := string(protocol.Deref(crewRosterMember(t, cli, "keel").Cwd)); got != workDir {
		t.Fatalf("keel's cwd after a restart = %q, want %q", got, workDir)
	}

	writeCrewCharter(t, w, "sable")
	writeCrewHomeFile(t, w, "scratch", "note.md", "not a member\n")
	writeCrewHomeFile(t, w, "Not A Member", crew.CharterFileName, "# nope\n")
	writeCrewHomeFile(t, w, crew.DaemonID, crew.CharterFileName, "# attn\n")
	writeCrewHomeFile(t, w, strings.Repeat("a", crew.MaxIDChars+1), crew.CharterFileName, "# long\n")
	w.restart()
	cli = w.Client()
	if got, want := rosterIDs(crewRoster(t, cli)), []string{"alder", "chief", "keel", "sable", "trellis"}; !slices.Equal(got, want) {
		t.Fatalf("roster after a home and some non-homes were added by hand = %v, want %v", got, want)
	}
}

func TestACopiedCrewUsesOnlyItsOwnFilesAndCanCloseSessions(t *testing.T) {
	source := newCrewWorld(t)
	source.stop()
	copied := &world{World: prepareWorld(t, fakeagent.Claude)}
	database, err := sql.Open("sqlite3", filepath.Join(source.Dir, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer database.Close()
	if _, err := database.Exec("VACUUM INTO ?", filepath.Join(copied.Dir, "home.db")); err != nil {
		t.Fatal(err)
	}
	if err := os.CopyFS(filepath.Join(copied.Dir, crew.HomesDirName), os.DirFS(filepath.Join(source.Dir, crew.HomesDirName))); err != nil {
		t.Fatal(err)
	}
	copied.start()
	cli := copied.Client()
	if got, want := rosterIDs(crewRoster(t, cli)), []string{"alder", "chief", "keel", "trellis"}; !slices.Equal(got, want) {
		t.Fatalf("copied roster = %v, want all three members and the Chief: %v", got, want)
	}
	for id := range crewHomeLetters {
		member := crewRosterMember(t, cli, id)
		if member.HomeDir != crewHome(copied, member.ID) || member.CharterPath != filepath.Join(crewHome(copied, member.ID), crew.CharterFileName) {
			t.Fatalf("copied member still points outside this instance: %+v", member)
		}
	}
	setCrew(t, cli, "chief", protocol.CrewSetMessage{Agent: protocol.Ptr("claude")})
	_, err = crewStartFrom(t, cli, "chief", "")
	crewErrorContains(t, err, "outside instance harness root")
	woken := startCrew(t, cli, "trellis", "")
	day := copied.Launched(string(woken.SessionID))
	day.Prompted()
	priming := crewPriming(t, cli, string(woken.SessionID))
	if !strings.Contains(priming, crewHome(copied, "trellis")) || !strings.Contains(priming, "Where I left off.") || strings.Contains(priming, source.Dir) {
		t.Fatalf("copied member was primed with the wrong files: %s", priming)
	}
	letter := "A letter filed by the copied instance.\n"
	handed := crewHandoff(t, cli, string(woken.SessionID), letter, false)
	if filepath.Dir(handed.Path) != filepath.Join(crewHome(copied, "trellis"), crew.HandoffsDirName) {
		t.Fatalf("letter filed outside the copied instance: %s", handed.Path)
	}
	if body, err := os.ReadFile(handed.Path); err != nil || string(body) != letter {
		t.Fatalf("copied letter = %q, %v", body, err)
	}
	if _, err := os.Stat(filepath.Join(crewHome(source, "trellis"), crew.HandoffsDirName, filepath.Base(handed.Path))); !os.IsNotExist(err) {
		t.Fatalf("copied instance touched the source letter: %v", err)
	}
	if got := crewSessionCount(t, cli); got != 0 {
		t.Fatalf("copied crew day did not close: %d sessions remain", got)
	}
	plain := copied.Spawn(copied.App(), fakeagent.Claude, copied.Path("plain"))
	copied.Launched(plain)
	if err := cli.Unregister(protocol.SessionID(plain)); err != nil {
		t.Fatalf("close an unrelated session in a copied instance: %v", err)
	}
}

func TestMissingCrewFilesAffectOnlyTheirMember(t *testing.T) {
	for _, missing := range []string{"home", "charter"} {
		t.Run(missing, func(t *testing.T) {
			w := newCrewWorld(t, fakeagent.Claude)
			path := crewHome(w, "trellis")
			if missing == "charter" {
				path = filepath.Join(path, crew.CharterFileName)
			}
			if err := os.RemoveAll(path); err != nil {
				t.Fatal(err)
			}
			w.restart()
			cli := w.Client()
			if got, want := rosterIDs(crewRoster(t, cli)), []string{"alder", "chief", "keel", "trellis"}; !slices.Equal(got, want) {
				t.Fatalf("missing %s changed the roster to %v, want %v", missing, got, want)
			}
			_, err := crewStartFrom(t, cli, "trellis", "")
			crewErrorContains(t, err, "Trellis", path)
			if got := crewSessionCount(t, cli); got != 0 {
				t.Fatalf("a member with missing %s launched %d sessions", missing, got)
			}
			keel := startCrew(t, cli, "keel", "")
			w.Launched(string(keel.SessionID))
			if err := cli.Unregister(keel.SessionID); err != nil {
				t.Fatalf("another member could not close: %v", err)
			}
			plain := w.Spawn(w.App(), fakeagent.Claude, w.Path("plain"))
			w.Launched(plain)
			if err := cli.Unregister(protocol.SessionID(plain)); err != nil {
				t.Fatalf("an unrelated session could not close: %v", err)
			}
		})
	}
}

func TestSeedTendersResolveToTheMemberTheyName(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	for _, session := range []string{"sess-keel", "sess-a", "sess-b"} {
		member := ""
		if session == "sess-keel" {
			member = "keel"
		}
		if err := w.InjectCrewSession(session, session, w.Path(session), member); err != nil {
			t.Fatal(err)
		}
	}
	tend := func(session, seed, member string) (*protocol.SeedTransitionResult, error) {
		return cli.SeedTransition(protocol.SessionID(session), seed, "tend", "", false, client.SeedTransitionOptions{Assignee: member})
	}

	byName := plantSeedAs(t, cli, "sess-a", "Named after a member")
	if moved, err := tend("sess-a", byName, "Keel"); err != nil || tenderMemberOf(moved.Seed) != "keel" {
		t.Fatalf("tending as Keel = %+v, %v; want the member keel", moved, err)
	}
	bySession := plantSeedAs(t, cli, "sess-a", "Tended from a member's day")
	if moved, err := tend("sess-keel", bySession, ""); err != nil || tenderMemberOf(moved.Seed) != "keel" {
		t.Fatalf("tending from keel's day = %+v, %v; want the member keel", moved, err)
	}

	unbound := plantSeedAs(t, cli, "sess-a", "Picked up by a worker")
	_, err := tend("sess-a", unbound, "some-worker")
	crewErrorContains(t, err, `no crew member named "some-worker"`)

	held := plantSeedAs(t, cli, "sess-a", "A member's work")
	if _, err := tend("", held, "trellis"); err != nil {
		t.Fatal(err)
	}
	if _, err := tend("", held, "Trellis"); err != nil {
		t.Fatalf("trellis could not re-tend its seed as Trellis: %v", err)
	}
	_, err = tend("", held, "keel")
	crewErrorContains(t, err, "Trellis")
}

func TestAStartedMemberIsPrimedWithItsCharterLettersAndGarden(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	if err := w.InjectSession("planter", "planter", w.Path("planter"), "claude"); err != nil {
		t.Fatal(err)
	}
	plant := func(title, partOf string) string {
		t.Helper()
		planted, err := cli.SeedPlant("planter", title, "", partOf, "")
		if err != nil {
			t.Fatalf("plant %q: %v", title, err)
		}
		return planted.ID
	}
	tendAs := func(seed, member string) {
		t.Helper()
		if _, err := cli.SeedTransition("", seed, "tend", "", false, client.SeedTransitionOptions{Assignee: member}); err != nil {
			t.Fatalf("%s tends %s: %v", member, seed, err)
		}
	}
	plot := plant("Finish the garden", "")
	withNote := plant("Wake priming lists the seeds a member holds", plot)
	quiet := plant("Closing a seed says what it unblocked", plot)
	alders := plant("Find seeds by keyword from the CLI", plot)
	plant("Pending decisions are a visible queue", plot)
	plant("Dropping a seed on Growing offers dispatch", plot)
	tendAs(withNote, "trellis")
	tendAs(quiet, "trellis")
	tendAs(alders, "alder")
	if _, err := cli.SeedNote("", withNote, "The tripwires are measured; the daemon adapter is next.", "handoff", false, nil); err != nil {
		t.Fatal(err)
	}

	trellis := startCrew(t, cli, "trellis", "")
	w.Launched(string(trellis.SessionID))
	primed := crewPriming(t, cli, string(trellis.SessionID))
	for _, want := range []string{
		"You are **Trellis**",
		"Where I left off.",
		crewHomeLetters["trellis"],
		"## What you hold in the garden",
		"`" + withNote + "` wake-priming-lists-seeds-member-holds — Wake priming lists the seeds a member holds",
		"Freshest handoff: The tripwires are measured; the daemon adapter is next.",
		"`" + quiet + "` closing-seed-says-what-unblocked — Closing a seed says what it unblocked",
		"No handoff note yet.",
		"`" + plot + "` finish-garden — 2 ready",
	} {
		if !strings.Contains(primed, want) {
			t.Errorf("trellis's priming does not carry %q:\n%s", want, primed)
		}
	}
	if strings.Contains(primed, alders) {
		t.Error("trellis was primed with a seed alder holds")
	}

	workDir, notes := w.Path("keel-work"), w.Path("keel-notes")
	for _, dir := range []string{workDir, notes} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Cwd: protocol.Ptr(workDir), AwarenessDirs: []string{notes}})
	keel := startCrew(t, cli, "keel", "")
	keelRun := w.Launched(string(keel.SessionID))
	if instructions := crewLaunchFlag(keelRun.Argv, "--append-system-prompt"); !strings.Contains(instructions, "You are **Keel**") {
		t.Errorf("keel launched without its priming in the system prompt:\n%s", instructions)
	}
	if got := crewLaunchFlag(keelRun.Argv, "--add-dir"); got != notes {
		t.Errorf("keel launched with --add-dir %q, want its awareness dir %s (argv %q)", got, notes, keelRun.Argv)
	}
	for _, dir := range []string{workDir, notes} {
		if err := os.RemoveAll(dir); err != nil {
			t.Fatal(err)
		}
	}
	primed = crewPriming(t, cli, string(keel.SessionID))
	for _, want := range []string{"You hold no seeds in the garden.", workDir, notes} {
		if !strings.Contains(primed, want) {
			t.Errorf("keel's priming after its directories moved does not carry %q:\n%s", want, primed)
		}
	}

	claims := crew.MaxHeldSeeds + 3
	for i := range claims {
		tendAs(plant(fmt.Sprintf("Held seed number %d", i), ""), "alder")
	}
	alder := startCrew(t, cli, "alder", "")
	w.Launched(string(alder.SessionID))
	primed = crewPriming(t, cli, string(alder.SessionID))
	cut := fmt.Sprintf("You hold %d seeds, and this block lists the %d you claimed most recently. `seed_ls({flat: true})` lists them all.", claims+1, crew.MaxHeldSeeds)
	if !strings.Contains(primed, cut) {
		t.Errorf("alder's priming does not say %q:\n%s", cut, primed)
	}
	if got := strings.Count(primed, "Held seed number"); got != crew.MaxHeldSeeds {
		t.Errorf("alder's priming lists %d held seeds, want the %d the tripwire allows", got, crew.MaxHeldSeeds)
	}

	for _, session := range []string{"planter", ""} {
		nobody, err := cli.CrewPrime(protocol.SessionID(session))
		if err != nil || nobody.Member != nil || nobody.Guidance != nil {
			t.Errorf("priming %q = %+v, %v; want nobody", session, nobody, err)
		}
	}
}

func crewPriming(t *testing.T, cli *client.Client, session string) string {
	t.Helper()
	primed, err := cli.CrewPrime(protocol.SessionID(session))
	if err != nil {
		t.Fatalf("prime %s: %v", session, err)
	}
	return protocol.Deref(primed.Guidance)
}

func TestCrewEditsFromTheAppAreRevisionChecked(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		writeCrewCharter(t, w, "alder")
		w.restart()
		app := w.App()
		cli := w.Client()
		giveImportedMemberAHarness(t, cli, "alder")
		save := func(requestID string, revision int, effort string) protocol.CrewSetResultMessage {
			t.Helper()
			msg := protocol.CrewSetMessage{Cmd: protocol.CmdCrewSet, Member: "alder", ExpectedRevision: protocol.Ptr(revision), Effort: protocol.Ptr(effort)}
			if requestID != "" {
				msg.RequestID = protocol.Ptr(requestID)
			}
			return testworld.Request(app, msg, protocol.EventCrewSetResult, func(r protocol.CrewSetResultMessage) bool { return r.RequestID == requestID })
		}

		read := crewRosterMember(t, cli, "alder").Revision
		saved := save("save-1", read, "high")
		if !saved.Success || saved.Member == nil || saved.Member.Revision <= read {
			t.Fatalf("save = %+v, want success past revision %d", saved, read)
		}
		stale := save("save-stale", read, "low")
		if stale.Success || !stale.Conflict || stale.Member == nil || stale.Member.Revision != saved.Member.Revision || protocol.Deref(stale.Member.Effort) != "high" {
			t.Fatalf("stale save = %+v, want a conflict carrying the saved member", stale)
		}
		unaddressed := save("", saved.Member.Revision, "max")
		if unaddressed.Success || !strings.Contains(protocol.Deref(unaddressed.Error), "request id") {
			t.Fatalf("save without a request id = %+v, want it refused", unaddressed)
		}
		if current := crewRosterMember(t, cli, "alder"); current.Revision != saved.Member.Revision || protocol.Deref(current.Effort) != "high" {
			t.Fatalf("refused saves changed alder: %+v", current)
		}

		if err := w.InjectCrewSession("alder-day", "alder-day", w.Path("alder-day"), "alder"); err != nil {
			t.Fatal(err)
		}
		awake := crewRosterMember(t, cli, "alder").Revision
		crewHandoff(t, cli, "alder-day", "Filed from the day.", false)
		testworld.Await(app, protocol.EventCrewUpdated, func(e protocol.CrewUpdatedMessage) bool {
			return slices.ContainsFunc(e.Members, func(m protocol.CrewMember) bool { return m.ID == "alder" && m.Revision > awake })
		})
		if afterLetter := save("save-after-letter", awake, "low"); !afterLetter.Conflict {
			t.Fatalf("a save carrying the revision from before the letter = %+v, want a conflict", afterLetter)
		}
	})
}
