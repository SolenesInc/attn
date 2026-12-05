package main_test

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// wrapUpHome is a home with the Chief and Scout in session, an automation whose run is working, and an automation
// that fires once a day, beside the outpost it moves to. That outpost dials the home, as a Mac does, when dialsHome
// holds, and is reached over ssh otherwise.
type wrapUpHome struct {
	home, outpost *testworld.Stack
	pair          *testworld.OutpostPair
	chief, scout  string
	chiefRun      *fakeagent.Run
	scoutRun      *fakeagent.Run
	check, tick   int
	run           string
	worker        *fakeagent.Run
}

func newWrapUpHome(t *testing.T, dialsHome bool) *wrapUpHome {
	t.Helper()
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	for _, s := range []*testworld.Stack{home, outpost} {
		s.Vars = append(s.Vars, "SHELL=/bin/bash")
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	if dialsHome {
		outpost.Start()
		t.Cleanup(outpost.FireTimers(bridge.RetryTimer))
		home.Start()
		pair.App = home.App()
		mark := pair.App.EventCount()
		requireStdout(t, outpost.Attn("enrollment", "join", "--name", "outpost", "oldhome"), "dial:       oldhome (bridged)")
		pair.Host = outpostStateSince(pair.App, "outpost", protocol.OutpostStateConnected, mark).ID
	} else {
		pair.Start()
	}

	h := &wrapUpHome{home: home, outpost: outpost, pair: pair}
	giveMemberClaude(t, home, "chief")
	h.chief, h.chiefRun = startMemberRun(t, home, "chief")
	requireStdout(t, home.Attn("crew", "create", "Scout", "--agent", "claude"))
	h.scout, h.scoutRun = startMemberRun(t, home, "scout")
	work := filepath.Join(filepath.Dir(filepath.Dir(crewRoster(t, home)["chief"].HomeDir)), "projects", "work")
	for _, dir := range []string{work, home.Path(".")} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	h.check = applyDirectoryAutomation(t, home, "Check", work)
	due := time.Now().UTC().Add(150 * time.Second)
	h.tick = applyScheduledAutomation(t, home, "Tick", fmt.Sprintf("%d %d * * *", due.Minute(), due.Hour()), work)
	advanceBridged(home, time.Minute)
	if runs := automationRunStates(t, home, h.tick); len(runs) != 0 {
		t.Fatalf("Tick ran before the move began: %v", runs)
	}
	var started protocol.AutomationRunSummary
	home.Attn("automation", "run", strconv.Itoa(h.check), "--json").JSON(t, &started)
	h.run = string(protocol.Deref(started.SessionID))
	h.worker = home.Launched(h.run)
	h.worker.Prompted()
	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	return h
}

func startMemberRun(t *testing.T, s *testworld.Stack, name string) (string, *fakeagent.Run) {
	t.Helper()
	var woken protocol.CrewStartResult
	s.Attn("crew", "start", name, "--json").JSON(t, &woken)
	run := s.Launched(string(woken.SessionID))
	run.Prompted()
	run.Reply("Ready.")
	return string(woken.SessionID), run
}

// stopRun closes the working automation session as the app's Stop run does.
func (h *wrapUpHome) stopRun() {
	testworld.Request(h.pair.App, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(h.run)}, protocol.EventSessionCloseResult,
		func(r protocol.SessionCloseResultMessage) bool { return r.SessionID == protocol.SessionID(h.run) })
}

// applyScheduledAutomation applies an automation that fires at each instant of cron and, by its catch_up, at the
// latest instant it missed.
func applyScheduledAutomation(t *testing.T, s *testworld.Stack, name, cron, dir string) int {
	t.Helper()
	spec := s.Path(strings.ToLower(name) + ".yaml")
	raw := fmt.Sprintf("api_version: attn.dev/automations/v1alpha1\nname: %s\ntrigger: {type: scheduled, schedule: {cron: %q, time_zone: UTC}, catch_up: latest}\nprompt: Tick.\nlaunch: {driver: claude}\nlocation: {type: directory, path: %q}\n", name, cron, dir)
	if err := os.WriteFile(spec, []byte(raw), 0o600); err != nil {
		t.Fatal(err)
	}
	var applied protocol.AutomationDefinitionSummary
	s.Attn("automation", "apply", "--file", spec).JSON(t, &applied)
	return applied.ID
}

func automationRunStates(t *testing.T, s *testworld.Stack, id int) []string {
	t.Helper()
	var runs []protocol.AutomationRunSummary
	s.Attn("automation", "runs", strconv.Itoa(id), "--json").JSON(t, &runs)
	states := []string{}
	for _, run := range runs {
		states = append(states, run.State)
	}
	return states
}

// handOff files the member's letter from its own session, which closes the session.
func handOff(t *testing.T, s *testworld.Stack, session, member string) {
	t.Helper()
	requireStdout(t, s.Run(testworld.Invocation{Args: []string{"handoff", "-m", "-"}, Session: session, Stdin: "Dear next " + member + ",\nthe home is moving.\n"}), "between sessions")
}

func inSession(t *testing.T, s *testworld.Stack, member string) bool {
	t.Helper()
	return protocol.Deref(crewRoster(t, s)[member].BindingSession) != ""
}

func TestAHomeMoveWrapsUpTheHomesAgentsBeforeItMoves(t *testing.T) {
	h := newWrapUpHome(t, false)

	checked := homeMoveJSON(t, h.home, "move", "outpost", "--via", "oldhome", "--check")
	if agents := describeAgents(checked.Agents); agents != "crew Chief in_session, crew Scout in_session, automation Check running" {
		t.Fatalf("the check lists the agents that move with the home as %q", agents)
	}

	mover := h.home.Launch(testworld.Invocation{Args: []string{"home", "move", "outpost", "--via", "oldhome"}})
	mover.AwaitStderr("Chief: writing its letter")
	mover.AwaitStderr("Scout: writing its letter")
	mover.AwaitStderr("Check: running; the move waits for it to finish, or stop the run with `attn agent close " + h.run + " -m <why>`")
	for _, member := range []*fakeagent.Run{h.chiefRun, h.scoutRun} {
		member.Prompted()
		requireStdout(t, h.home.Run(testworld.Invocation{Args: []string{"agent", "inbox"}, Session: member.SessionID}), "The user is asking you to close this session")
	}

	t.Run("no automation run starts and no crew member starts while the move wraps up", func(t *testing.T) {
		advanceBridged(h.home, 3*time.Minute)
		if runs := automationRunStates(t, h.home, h.tick); len(runs) != 0 {
			t.Errorf("Tick ran during the wrap-up: %v", runs)
		}
		if run := h.home.Attn("automation", "run", strconv.Itoa(h.check)); run.Code == 0 || !strings.Contains(run.Stderr, "the home is moving to another machine") {
			t.Errorf("a manual run during the wrap-up: exit %d, stderr %q", run.Code, run.Stderr)
		}
		handOff(t, h.home, h.scout, "Scout")
		mover.AwaitStderr("Scout: wrote its letter and closed")
		if start := h.home.Attn("crew", "start", "scout"); start.Code == 0 || !strings.Contains(start.Stderr, "Scout does not start: the home is moving to another machine") {
			t.Errorf("crew start during the wrap-up: exit %d, stderr %q", start.Code, start.Stderr)
		}
	})

	handOff(t, h.home, h.chief, "Chief")
	mover.AwaitStderr("Chief: wrote its letter and closed")
	h.stopRun()
	mover.AwaitStderr("Check: stopped")
	moved := mover.Wait()
	t.Logf("attn home move:\n%s%s", moved.Stderr, moved.Stdout)
	if moved.Code != 0 || !strings.Contains(moved.Stdout, ": committed") {
		t.Fatalf("the move once its agents wrapped up: exit %d\n%s%s", moved.Code, moved.Stderr, moved.Stdout)
	}
	h.home.AwaitStopped()
	h.outpost.AwaitStopped()

	next := h.outpost.NextLaunch()
	h.home.Start()
	h.outpost.Start()
	t.Run("on the new home the Chief starts and its mail lists the stopped run, while Scout stays closed", func(t *testing.T) {
		chief := next()
		if opening := chief.Prompted(); !strings.Contains(opening, "A message from attn about the move of the home to outpost") {
			t.Fatalf("the Chief on the new home opened with %q, want the move named as its cause", opening)
		}
		session := string(protocol.Deref(crewRoster(t, h.outpost)["chief"].BindingSession))
		inbox := h.outpost.Run(testworld.Invocation{Args: []string{"agent", "inbox"}, Session: session})
		t.Logf("the Chief's inbox on the new home:\n%s", inbox.Stdout)
		requireStdout(t, inbox, "The user moved the home from", "to outpost", fmt.Sprintf("- Check (automation %d): run", h.check), "session "+h.run, "automation_run({id: <automation>})")
		if inSession(t, h.outpost, "scout") {
			t.Errorf("Scout is in session on the new home; the move starts only the Chief")
		}
	})
	t.Run("the new home keeps a copy of the stopped run's conversation", func(t *testing.T) {
		var listed protocol.KeptConversationListResult
		h.outpost.Attn("conversation", "list", "--json").JSON(t, &listed)
		for _, row := range listed.Rows {
			if slices.Contains(row.SessionIds, protocol.SessionID(h.run)) && row.Kept != nil && row.Kept.DeletedAt == nil {
				return
			}
		}
		t.Errorf("the new home keeps no copy of the stopped run %s's conversation: %+v", h.run, listed.Rows)
	})
	t.Run("the daily tick that fell due during the wrap-up fires on the new home by its catch_up", func(t *testing.T) {
		advanceBridged(h.outpost, 3*time.Minute)
		if runs := automationRunStates(t, h.outpost, h.tick); len(runs) != 1 || runs[0] != "delivered" {
			t.Errorf("Tick on the new home ran %v, want the one tick it missed while the move wrapped up", runs)
		}
	})
}

func TestCancellingAMoveThatWrapsUpLiftsTheHoldAndStartsOnlyTheChiefAgain(t *testing.T) {
	h := newWrapUpHome(t, false)
	mover := h.home.Launch(testworld.Invocation{Args: []string{"home", "move", "outpost", "--via", "oldhome"}})
	mover.AwaitStderr("Check: running")
	handOff(t, h.home, h.scout, "Scout")
	handOff(t, h.home, h.chief, "Chief")
	mover.AwaitStderr("Chief: wrote its letter and closed")
	advanceBridged(h.home, 3*time.Minute)
	if runs := automationRunStates(t, h.home, h.tick); len(runs) != 0 {
		t.Fatalf("Tick ran during the wrap-up: %v", runs)
	}

	next := h.home.NextLaunch()
	cancelled := homeMoveJSON(t, h.home, "rollback")
	if cancelled.Step != "cancelled" {
		t.Fatalf("rollback during the wrap-up: %s", describeMove(cancelled))
	}
	moved := mover.Wait()
	t.Logf("attn home move:\n%s%s", moved.Stderr, moved.Stdout)
	if !strings.Contains(moved.Stdout, ": cancelled") {
		t.Fatalf("the move's own answer: %s%s", moved.Stderr, moved.Stdout)
	}
	if opening := next().Prompted(); !strings.Contains(opening, "A message from attn about the move of the home to outpost") {
		t.Fatalf("the Chief started again with %q, want the cancelled move named as its cause", opening)
	}
	if inSession(t, h.home, "scout") {
		t.Errorf("Scout started again after the cancel; members the move closed stay closed")
	}
	if !role(t, h.home).IsHome() {
		t.Errorf("the home after the cancel: %+v", role(t, h.home))
	}
	advanceBridged(h.home, time.Minute)
	if runs := automationRunStates(t, h.home, h.tick); len(runs) != 1 {
		t.Errorf("Tick ran %v once the cancel lifted the hold, want the one daily tick it missed", runs)
	}
	requireStdout(t, h.home.Attn("crew", "start", "scout"))
}

func TestCancellingAMoveWhileTheChiefWritesItsLetterTellsTheChiefItNeedNotClose(t *testing.T) {
	h := newWrapUpHome(t, false)
	mover := h.home.Launch(testworld.Invocation{Args: []string{"home", "move", "outpost", "--via", "oldhome"}})
	mover.AwaitStderr("Chief: writing its letter")
	if cancelled := homeMoveJSON(t, h.home, "rollback"); cancelled.Step != "cancelled" {
		t.Fatalf("rollback during the wrap-up: %s", describeMove(cancelled))
	}
	mover.Wait()
	inbox := h.home.Run(testworld.Invocation{Args: []string{"agent", "inbox"}, Session: h.chief})
	t.Logf("the Chief's inbox after the cancel:\n%s", inbox.Stdout)
	requireStdout(t, inbox, "the move ended without moving it", "If you are still in session, you need not close")
}

func TestAHomeKilledAfterItsMoveWrappedUpStartsTheChiefWithTheStoppedRunsWhenItComesBack(t *testing.T) {
	h := newWrapUpHome(t, false)
	h.home.Stop()
	h.home.StartCrashingAt("home-move-fenced")
	h.pair.App = h.home.App()
	awaitConnected(t, h.pair.App, h.pair.Host)
	awaitMachineNotebook(t, h.pair.App, h.pair.Host, protocol.OutpostNotebookStateInSync)
	mover := h.home.Launch(testworld.Invocation{Args: []string{"home", "move", "outpost", "--via", "oldhome"}})
	mover.AwaitStderr("Check: running")
	handOff(t, h.home, h.scout, "Scout")
	handOff(t, h.home, h.chief, "Chief")
	h.pair.App.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(h.run)})
	h.home.AwaitCrash()
	mover.Wait()

	next := h.home.NextLaunch()
	h.home.Start()
	if opening := next().Prompted(); !strings.Contains(opening, "A message from attn about the move of the home to outpost") {
		t.Fatalf("the Chief after the restart opened with %q, want the ended move named as its cause", opening)
	}
	session := string(protocol.Deref(crewRoster(t, h.home)["chief"].BindingSession))
	inbox := h.home.Run(testworld.Invocation{Args: []string{"agent", "inbox"}, Session: session})
	t.Logf("the Chief's inbox after the restart:\n%s", inbox.Stdout)
	requireStdout(t, inbox, "the move ended without moving it", fmt.Sprintf("- Check (automation %d): run", h.check), "session "+h.run)
	if inSession(t, h.home, "scout") {
		t.Errorf("Scout is in session after the restart; the move starts only the Chief")
	}
	if !role(t, h.home).IsHome() {
		t.Errorf("the home after the restart: %+v", role(t, h.home))
	}
}

func TestAMoveAskedFromACrewMembersSessionReturnsForItsLetterAndGoesOnAfterTheHandoff(t *testing.T) {
	h := newWrapUpHome(t, false)
	h.stopRun()
	handOff(t, h.home, h.scout, "Scout")

	asked := h.home.Run(testworld.Invocation{Args: []string{"home", "move", "outpost", "--via", "oldhome"}, Session: h.chief})
	t.Logf("attn home move, from the Chief's session:\n%s%s", asked.Stderr, asked.Stdout)
	requireStdout(t, asked, ": wrapping-up", "agent   Chief: writing its letter", "the move waits for your letter")
	handOff(t, h.home, h.chief, "Chief")
	h.home.AwaitStopped()
	h.outpost.AwaitStopped()
	h.home.Start()
	if status := homeMoveJSON(t, h.home, "status"); status.Step != "committed" && status.Step != "applied" && status.Step != "done" {
		t.Fatalf("the move after the Chief's handoff: %s", describeMove(status))
	}
}

func TestAReviewAutomationWhoseLastRunRanOnTheOldHomeStartsItsNextRunFreshOnTheNewHome(t *testing.T) {
	github := testworld.NewGitHub(t)
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	for _, s := range []*testworld.Stack{home, outpost} {
		s.Vars = append(append(s.Vars, "SHELL=/bin/bash"), github.Env()...)
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	clone := home.Path("shop")
	gitRepo(t, clone)
	if _, err := gitOutput(t, clone, "remote", "add", "origin", "git@github.test:acme/shop.git"); err != nil {
		t.Fatal(err)
	}
	head, err := gitOutput(t, clone, "rev-parse", "HEAD")
	if err != nil {
		t.Fatal(err)
	}
	home.SetClaudeFolderTrust(clone)
	outpost.SetClaudeFolderTrust(clone)
	pair.Start()
	spec := home.Path("review.yaml")
	raw := fmt.Sprintf("api_version: attn.dev/automations/v1alpha1\nname: Review\ntrigger: {type: github_review_requested}\nprompt: Review this pull request.\nlaunch: {driver: claude, model: sonnet}\nlocation:\n  type: repository_worktree\n  repository_sources:\n    default: {type: managed_cache}\n    overrides:\n      github.test/acme/shop: {type: local_clone, path: %q}\n", clone)
	if err := os.WriteFile(spec, []byte(raw), 0o600); err != nil {
		t.Fatal(err)
	}
	var applied protocol.AutomationDefinitionSummary
	home.Attn("automation", "apply", "--file", spec).JSON(t, &applied)
	refreshPullRequests(t, home)

	github.Request(42, head, false)
	first := awaitReviewRun(t, home, applied.ID, nil)
	reviewer := home.Launched(string(protocol.Deref(first.SessionID)))
	reviewer.Prompted()
	reviewer.Reply("Reviewed.")
	requireStdout(t, home.Attn("agent", "close", reviewer.SessionID, "--source-session", reviewer.SessionID, "-m", "reviewed"))
	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	if move := homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" || move.Error != nil {
		t.Fatalf("move: %s", describeMove(move))
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	home.Start()
	outpost.Start()

	github.Withdraw(42)
	refreshPullRequests(t, outpost)
	github.Request(42, head, false)
	next := awaitReviewRun(t, outpost, applied.ID, &first)
	if next.State != "delivered" || protocol.Deref(next.SessionID) == protocol.Deref(first.SessionID) {
		t.Fatalf("the review after the move: %s in session %s (error %q), want a delivered run in a fresh session, not %s",
			next.State, protocol.Deref(next.SessionID), protocol.Deref(next.LastError), protocol.Deref(first.SessionID))
	}
	outpost.Launched(string(protocol.Deref(next.SessionID))).Prompted()
}

func refreshPullRequests(t *testing.T, s *testworld.Stack) {
	t.Helper()
	result := testworld.Request(s.App(), protocol.RefreshPRsMessage{Cmd: protocol.CmdRefreshPRs}, protocol.EventRefreshPRsResult,
		func(protocol.RefreshPRsResultMessage) bool { return true })
	if !result.Success {
		t.Fatalf("refresh_prs: %s", protocol.Deref(result.Error))
	}
}

// awaitReviewRun refreshes the pull requests and answers the automation's run that is not earlier, once it is no
// longer pending.
func awaitReviewRun(t *testing.T, s *testworld.Stack, id int, earlier *protocol.AutomationRunSummary) protocol.AutomationRunSummary {
	t.Helper()
	app := s.App()
	refreshPullRequests(t, s)
	for {
		var runs []protocol.AutomationRunSummary
		s.Attn("automation", "runs", strconv.Itoa(id), "--json").JSON(t, &runs)
		for _, run := range runs {
			if (earlier == nil || run.ID != earlier.ID) && run.State != "pending" {
				return run
			}
		}
		testworld.Await(app, protocol.EventAutomationsChanged, func(m protocol.AutomationsChangedMessage) bool { return slices.Contains(m.DefinitionIds, id) })
	}
}

func TestTheNativeAppWrapsUpAMoveWithOpenAndStopRunAndTheMoveGoesOnOnceTheyEnd(t *testing.T) {
	h := newWrapUpHome(t, true)
	app := h.home.StartNativeApp()
	key := func(k string) map[string]any { return map[string]any{"target": map[string]string{"key": k}} }
	row := "settings.machine." + h.pair.Host
	waiting := func(session, part string) string { return row + ".move.waiting." + session + "." + part }
	openSettings := func() {
		chord := "mod+,"
		if runtime.GOOS == "linux" {
			chord = "mod+shift+,"
		}
		app.Must("key", map[string]string{"chord": chord}, nil)
		app.Must("press", key("settings.nav.machines"), nil)
		app.Must("press", key(row), nil)
	}
	shows := func(k, name string) {
		app.Must("wait", map[string]any{"target": map[string]string{"key": k, "name": name}}, nil)
	}
	named := func(k string) string {
		var found struct {
			Name string `json:"name"`
		}
		app.Must("wait", key(k), &found)
		return found.Name
	}

	openSettings()
	app.Must("press", key(row+".move"), nil)
	if said := named(row + ".move.agents." + h.run + ".subtitle"); !strings.HasSuffix(said, "The move waits for it to finish.") {
		t.Fatalf("the check says of the working run %q", said)
	}
	app.Must("press", key(row+".move.go"), nil)
	if said := named(row + ".move.wrap-up"); said != "Moving home to outpost · waiting for 3 agents to finish" {
		t.Fatalf("the wrap-up says %q", said)
	}
	named(waiting(h.chief, "open"))
	named(waiting(h.run, "open"))
	if found, err := app.Do("find", key(waiting(h.chief, "stop"))); err != nil || string(found) != "null" {
		t.Fatalf("a crew member's row offers Stop run")
	}

	app.Must("press", key(waiting(h.chief, "open")), nil)
	app.Must("wait", map[string]any{"target": map[string]string{"key": "settings-dialog"}, "gone": true}, nil)
	openSettings()
	app.Must("press", key(waiting(h.run, "stop")), nil)
	shows(waiting(h.run, "row.subtitle"), "Stopped. The Chief checks whether it needs to run again.")
	shows(row+".move.wrap-up", "Moving home to outpost · waiting for 2 agents to finish")

	handOff(t, h.home, h.scout, "Scout")
	handOff(t, h.home, h.chief, "Chief")
	app.Must("wait", map[string]any{"target": map[string]string{"key": row + ".move.wrap-up"}, "gone": true}, nil)
	h.home.AwaitStopped()
	h.outpost.AwaitStopped()
	h.home.Start()
	if status := homeMoveJSON(t, h.home, "status"); !slices.Contains([]string{"committed", "applied", "done"}, status.Step) {
		t.Fatalf("the move once its agents wrapped up: %s", describeMove(status))
	}
}

// advanceBridged moves s's clock by d in steps short of bridge.LostAfter, each awaiting the heartbeat that re-arms the
// bridge's lost timer, so the bridge to the other machine stays up across the advance, and the jobs the step made due,
// so a cron re-arms from the moment it fired rather than from a later step.
func advanceBridged(s *testworld.Stack, d time.Duration) {
	s.T.Helper()
	for d > 0 {
		step := min(d, bridge.LostAfter-time.Second)
		s.Advance(step)
		s.AwaitTimer(bridge.LostTimer)
		s.AwaitJobsSettled()
		d -= step
	}
}

func describeAgents(agents []protocol.HomeMoveAgent) string {
	var parts []string
	for _, agent := range agents {
		parts = append(parts, fmt.Sprintf("%s %s %s", agent.Kind, agent.Name, agent.State))
	}
	return strings.Join(parts, ", ")
}
