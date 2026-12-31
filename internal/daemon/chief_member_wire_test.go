package daemon_test

import (
	"database/sql"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func chiefOfRoster(t *testing.T, members []protocol.CrewMember) protocol.CrewMember {
	t.Helper()
	return chiefOfProfileRoster(t, members, "")
}

func chiefOfProfileRoster(t *testing.T, members []protocol.CrewMember, profileID string) protocol.CrewMember {
	t.Helper()
	var chiefs []protocol.CrewMember
	for _, member := range members {
		if protocol.Deref(member.Chief) && (profileID == "" || string(member.ProfileID) == profileID) {
			chiefs = append(chiefs, member)
		}
	}
	if len(chiefs) != 1 {
		t.Fatalf("the roster has %d Chiefs, want exactly one: %+v", len(chiefs), members)
	}
	return chiefs[0]
}

func profileChief(t *testing.T, w *world) protocol.CrewMember {
	t.Helper()
	return chiefOfRoster(t, crewRoster(t, w.Client()))
}

func startConfiguredChief(t *testing.T, w *world, cli *client.Client) *fakeagent.Run {
	t.Helper()
	setCrew(t, cli, "chief", protocol.CrewSetMessage{Agent: protocol.Ptr("claude"), Model: protocol.Ptr("claude-sonnet-fake")})
	woken := startCrew(t, cli, "chief", "")
	run := w.Launched(string(woken.SessionID))
	run.Prompted()
	run.Reply("Ready. <!-- attn:state=idle -->")
	return run
}

func chiefSession(t *testing.T, cli *client.Client) protocol.SessionID {
	t.Helper()
	chief := chiefOfRoster(t, crewRoster(t, cli))
	if chief.BindingSession == nil {
		t.Fatalf("the Chief is asleep: %+v", chief)
	}
	return *chief.BindingSession
}

func TestEveryProfileHasItsOwnChiefMember(t *testing.T) {
	w := newWorld(t)
	chief := profileChief(t, w)
	defaultProfile := w.App().SelectedProfile()
	if chief.Name != "Chief" || chief.Agent != nil || chief.BindingSession != nil || string(chief.ProfileID) != defaultProfile {
		t.Fatalf("a fresh Chief = %+v, want an asleep Chief without a harness", chief)
	}
	if _, err := os.Stat(chief.CharterPath); err != nil {
		t.Fatalf("the Chief has no charter file to write on its first day: %v", err)
	}
	work := createProfile(w.App(), "Work")
	workChief := chiefOfProfileRoster(t, w.AppOn(string(work.ID)).Initial.Crew, string(work.ID))
	if workChief.ID == chief.ID || workChief.ProfileID != work.ID {
		t.Fatalf("Work's Chief = %+v, want its own member", workChief)
	}
	w.restart()
	if again := chiefOfProfileRoster(t, w.AppOn(defaultProfile).Initial.Crew, defaultProfile); again.ID != chief.ID {
		t.Fatalf("Default's Chief changed across a restart: %s, was %s", again.ID, chief.ID)
	}
	if again := chiefOfProfileRoster(t, w.AppOn(string(work.ID)).Initial.Crew, string(work.ID)); again.ID != workChief.ID {
		t.Fatalf("Work's Chief changed across a restart: %s, was %s", again.ID, workChief.ID)
	}
}

func TestAChiefWithoutAHarnessKeepsItsMailUntilItIsConfigured(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	profileChief(t, w)
	registerSessions(t, w, cli, "sender")
	mail, err := cli.AgentMsg("chief", "sender", "keep this until configured")
	if err != nil || mail.Status == protocol.AgentMsgStatusRefused || !strings.Contains(mail.Detail, "no harness") {
		t.Fatalf("mail to an unconfigured Chief = %+v, %v; want it kept and the reason named", mail, err)
	}
	_, err = crewStartFrom(t, cli, "chief", "")
	crewErrorContains(t, err, "no harness", "attn crew set chief --agent")
	_, err = cli.CrewSet("chief", nil, protocol.Ptr(""), nil, nil, nil)
	crewErrorContains(t, err, "needs a harness")
	if awake := chiefOfRoster(t, crewRoster(t, cli)).BindingSession; awake != nil {
		t.Fatalf("an unconfigured Chief woke in %s", *awake)
	}

	setCrew(t, cli, "chief", protocol.CrewSetMessage{Agent: protocol.Ptr("claude"), Model: protocol.Ptr("claude-sonnet-fake")})
	woken := startCrew(t, cli, "chief", "")
	desktop, _ := placedPane(t, w, string(woken.SessionID))
	if desktop.Name != "Chief" {
		t.Fatalf("the Chief's first wake landed on %+v, want its own desktop", desktop)
	}
	run := w.Launched(string(woken.SessionID))
	if guidance := launchGuidance(t, w, run); !strings.Contains(guidance, "You are the Chief") || !strings.Contains(guidance, "CHARTER.md") || strings.Contains(guidance, "You are the chief of staff") {
		t.Fatalf("the Chief's launch guidance: %s", guidance)
	}
	if prompt := run.Prompted(); !strings.Contains(prompt, "This is a new session") {
		t.Fatalf("the Chief's first prompt: %s", prompt)
	}
	run.Reply("Ready. <!-- attn:state=idle -->")
	if prompt := run.Prompted(); !strings.Contains(prompt, inboxDoorbell) {
		t.Fatalf("the kept mail did not ring the Chief: %s", prompt)
	}
	items := readInbox(t, cli, string(woken.SessionID), 0).Items
	if len(items) != 1 || !strings.Contains(items[0].Content, "keep this until configured") {
		t.Fatalf("the Chief's inbox = %+v", items)
	}
	testworld.AwaitSession(app, string(woken.SessionID), func(s protocol.Session) bool { return protocol.Deref(s.ChiefOfStaff) })
}

func TestChiefMailReachesItAfterCloseAndRename(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	cli := w.Client()
	profileChief(t, w)
	registerSessions(t, w, cli, "sender")
	startConfiguredChief(t, w, cli)
	first := chiefSession(t, cli)
	crewHandoff(t, cli, string(first), "Return when mail arrives.", false)
	if _, err := cli.CrewRename("chief", "Alfred"); err != nil {
		t.Fatal(err)
	}
	sent, err := cli.AgentMsg("chief", "sender", "the release landed")
	if err != nil {
		t.Fatal(err)
	}
	chief := chiefOfRoster(t, crewRoster(t, cli))
	if chief.Name != "Alfred" || chief.BindingSession == nil || *chief.BindingSession == first || sent.TargetSessionID != *chief.BindingSession {
		t.Fatalf("mail to `chief` after a rename = %+v, Chief %+v; want Alfred woken for it", sent, chief)
	}
	next := w.Launched(string(*chief.BindingSession))
	if guidance := launchGuidance(t, w, next); !strings.Contains(guidance, "You are **Alfred**") || !strings.Contains(guidance, "You are the Chief") {
		t.Fatalf("the renamed Chief's guidance: %s", guidance)
	}
	next.Prompted()
	next.Reply("Ready. <!-- attn:state=idle -->")
	if prompt := next.Prompted(); !strings.Contains(prompt, inboxDoorbell) {
		t.Fatalf("mail did not ring: %s", prompt)
	}
	_, err = cli.CrewRetire("chief")
	crewErrorContains(t, err, "can't be retired", "attn crew close chief")
	app := w.App()
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: *chief.BindingSession})
	if refused := testworld.Refused(app); !strings.Contains(protocol.Deref(refused.Error), "Alfred is protected from closing; ask Alfred to close first") {
		t.Fatalf("closing the Chief's session = %+v", refused)
	}
	crewHandoff(t, cli, string(*chief.BindingSession), "Back to the old name.", false)
	if renamed, err := cli.CrewRename("alfred", "Chief"); err != nil || renamed.Name != "Chief" {
		t.Fatalf("renaming the Chief back to Chief = %+v, %v", renamed, err)
	}
	registerSessions(t, w, cli, "pretender")
	_, err = cli.CrewCreate("chief", "claude")
	crewErrorContains(t, err, "reserved")
}

func TestAnOnboardingChiefTakesTheNameItAgreesOnAndItsHomeFollowsAtItsNextSession(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	cli := w.Client()
	fresh := profileChief(t, w)
	startConfiguredChief(t, w, cli)
	day := chiefSession(t, cli)

	renamed, err := cli.WithGardenProfile("", day).CrewRename("chief", "Alfred")
	if err != nil || renamed.Name != "Alfred" || renamed.HomeDir != nil || !protocol.Deref(renamed.HomeMovesAtStart) || protocol.Deref(renamed.SessionID) != day {
		t.Fatalf("the onboarding Chief renaming itself = %+v, %v; want Alfred now and its home moving at its next wake", renamed, err)
	}
	awake := chiefOfRoster(t, crewRoster(t, cli))
	session := queriedSession(t, cli, string(day))
	if awake.Name != "Alfred" || awake.HomeDir != fresh.HomeDir || session.Label != "Alfred" || string(session.Directory) != fresh.HomeDir {
		t.Fatalf("while awake, Alfred = %+v in session %+v; want the new name and the home its session works from", awake, session)
	}
	crewHandoff(t, cli, string(day), "Onboarding: named Alfred; delegation roles are next.", false)

	woken := startCrew(t, cli, "chief", "")
	next := w.Launched(string(woken.SessionID))
	home := filepath.Join(filepath.Dir(fresh.HomeDir), "alfred")
	closedAgain := chiefOfRoster(t, crewRoster(t, cli))
	if closedAgain.ID != fresh.ID || closedAgain.HomeDir != home || closedAgain.CharterPath != filepath.Join(home, "CHARTER.md") {
		t.Fatalf("Alfred after its next wake = %+v; want the same member with its home at %s", closedAgain, home)
	}
	if _, err := os.Stat(fresh.HomeDir); !os.IsNotExist(err) {
		t.Fatalf("the Chief's old home folder remains: %v", err)
	}
	if session := queriedSession(t, cli, string(woken.SessionID)); string(session.Directory) != home {
		t.Fatalf("Alfred's next day launched in %s, want %s", session.Directory, home)
	}
	guidance := launchGuidance(t, w, next)
	for _, want := range []string{"You are **Alfred**", "You are the Chief", "Onboarding: named Alfred; delegation roles are next.", "Onboarding isn't finished"} {
		if !strings.Contains(guidance, want) {
			t.Fatalf("Alfred's next guidance lacks %q: %s", want, guidance)
		}
	}
}

func TestTheChiefKeepsItsRoleAndAuthorityAcrossClear(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	profileChief(t, w)
	run := startConfiguredChief(t, w, cli)
	id := chiefSession(t, cli)
	worker := spawnPanes(w, app, w.Path("worker"))[0].session
	next := clearClaude(app, run, string(id))
	testworld.AwaitSession(app, string(next.ID), func(s protocol.Session) bool { return protocol.Deref(s.ChiefOfStaff) })
	app.TypeLine(string(next.ID), "orient again")
	run.Prompted()
	working := testworld.AwaitSession(app, string(next.ID), func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	run.Reply("Ready again. <!-- attn:state=idle -->")
	settled := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if !protocol.Deref(settled.TurnOwed) {
		t.Fatal("the Chief owes no turn for a prompt the user typed after /clear")
	}
	closed, err := cli.AgentClose(worker, next.ID, "the worker is finished")
	if err != nil || closed.Rule != protocol.AgentCloseRuleChiefOfStaff {
		t.Fatalf("the cleared Chief closing a worker = %+v, %v", closed, err)
	}
}

func TestDeletingAProfileRetiresItsChiefOnlyOnceItCloses(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	profileChief(t, w)
	work := createProfile(app, "Work")
	selectProfile(app, string(work.ID))
	chief := chiefOfProfileRoster(t, w.AppOn(string(work.ID)).Initial.Crew, string(work.ID))
	requestID := uuid.NewString()
	set := testworld.Request(app, protocol.CrewSetMessage{Cmd: protocol.CmdCrewSet, RequestID: protocol.Ptr(requestID), ProfileID: protocol.Ptr(protocol.ProfileRef(work.ID)), Member: "chief", Agent: protocol.Ptr("claude")}, protocol.EventCrewSetResult, func(m protocol.CrewSetResultMessage) bool { return m.RequestID == requestID })
	if !set.Success {
		t.Fatalf("configuring Work's Chief = %+v", set)
	}
	requestID = uuid.NewString()
	woken := testworld.Request(app, protocol.CrewStartMessage{Cmd: protocol.CmdCrewStart, RequestID: protocol.Ptr(requestID), ProfileID: protocol.Ptr(protocol.ProfileRef(work.ID)), Member: "chief"}, protocol.EventCrewStartResult, func(m protocol.CrewStartResultMessage) bool { return m.RequestID == requestID })
	if !woken.Success {
		t.Fatalf("waking Work's Chief = %+v", woken)
	}
	run := w.Launched(string(*woken.SessionID))
	run.Prompted()
	run.Reply("Ready. <!-- attn:state=idle -->")
	remove := func() protocol.ProfileActionResultMessage {
		requestID := uuid.NewString()
		return testworld.Request(app, protocol.ProfileDeleteMessage{Cmd: protocol.CmdProfileDelete, RequestID: requestID, ProfileID: work.ID, ExpectedRevision: work.Revision}, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool { return m.RequestID == requestID })
	}
	if refused := remove(); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "close the chief's session first: attn crew close chief") {
		t.Fatalf("deleting a profile with its Chief awake = %+v", refused)
	}
	crewHandoff(t, w.Client(), string(*woken.SessionID), "The profile is going away.", false)
	if deleted := remove(); !deleted.Success {
		t.Fatalf("deleting a profile with its Chief asleep = %+v", deleted)
	}
	w.restart()
	cli := w.Client()
	registerSessions(t, w, cli, "sender")
	if msg, err := cli.AgentMsg("member:"+chief.ID, "sender", "this profile is gone"); err == nil && msg.Status != protocol.AgentMsgStatusRefused {
		t.Fatalf("the deleted profile's Chief still takes mail: %+v", msg)
	}
	for _, member := range crewRoster(t, cli) {
		if member.ID == chief.ID {
			t.Fatalf("the deleted profile's Chief is still on the roster: %+v", member)
		}
	}
}

func TestSendingASeedToAChiefBetweenSessionsStartsIt(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		cli, app := w.Client(), w.App()
		profileChief(t, w)
		setCrew(t, cli, "chief", protocol.CrewSetMessage{Agent: protocol.Ptr("claude")})
		planted, err := cli.SeedPlant("", "Choose where this runs", "Pick the working context.", "", "")
		if err != nil {
			t.Fatal(err)
		}
		shown, err := cli.SeedShow("", planted.ID)
		if err != nil {
			t.Fatal(err)
		}
		sent, err := cli.SeedSendToChief("", shown.Seed, "")
		if err != nil {
			t.Fatalf("sending a seed to a sleeping Chief: %v", err)
		}
		chief := chiefOfRoster(t, crewRoster(t, cli))
		if sent.Seed.Tender == nil || sent.Seed.Tender.Ref != protocol.PartyRef("member:"+chief.ID) {
			t.Fatalf("the seed went to %+v; want the Chief member %s to tend it", sent.Seed.Tender, chief.ID)
		}
		woken := testworld.Await(app, protocol.EventCrewUpdated, func(e protocol.CrewUpdatedMessage) bool {
			awake, found := memberOf(e.Members, chief.ID)
			return found && awake.BindingSession != nil
		})
		awake, _ := memberOf(woken.Members, chief.ID)
		day := string(*awake.BindingSession)
		if prompt := startPrompt(t, w, day); prompt != crewStartGreeting {
			t.Errorf("a Chief woken by its seed assignment opened with %q, want today's greeting", prompt)
		}
		w.advance(0)
		if items := readInbox(t, cli, day, 0).Items; len(items) != 1 || protocol.Deref(items[0].Hint) == "tended" || !strings.Contains(items[0].Content, "attn seed show "+planted.ID) {
			t.Errorf("the woken Chief's inbox holds %q, want only the assignment pointing at %s and no tended update", inboxContents(items), planted.ID)
		}
		if home := filepath.Dir(chief.CharterPath); home != chief.HomeDir {
			t.Fatalf("charter %s is outside home %s", chief.CharterPath, chief.HomeDir)
		}
	})
}

func chiefSetupFromApp(app *testworld.Peer, requestID string, change protocol.CrewSetMessage) protocol.CrewSetResultMessage {
	change.Cmd, change.Member, change.RequestID = protocol.CmdCrewSet, "chief", protocol.Ptr(requestID)
	return testworld.Request(app, change, protocol.EventCrewSetResult, func(m protocol.CrewSetResultMessage) bool { return m.RequestID == requestID })
}

func TestChiefSetupPicksTheProfilesNotebookFolderAndMovesTheChiefsHomeThere(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	chief := profileChief(t, w)
	if !awaitTerminalOffered(app, "claude").Options.LaunchInstructions {
		t.Fatal("claude launch_instructions = false, want true so setup offers Claude Code")
	}
	root := w.Path("work-notebook")
	set := chiefSetupFromApp(app, "setup", protocol.CrewSetMessage{Agent: protocol.Ptr("claude"), Model: protocol.Ptr("claude-sonnet-fake"), ExpectedRevision: protocol.Ptr(chief.Revision), NotebookRoot: protocol.Ptr(root)})
	home := filepath.Join(root, "crew", "chief")
	if !set.Success || set.Member == nil || set.Member.HomeDir != home || protocol.Deref(set.Member.Agent) != "claude" {
		t.Fatalf("Chief setup with a Notebook folder = %+v, want the home at %s and the harness recorded", set, home)
	}
	if _, err := os.Stat(filepath.Join(home, "CHARTER.md")); err != nil {
		t.Fatalf("the Chief's charter did not move into the picked Notebook: %v", err)
	}
	if _, err := os.Stat(chief.HomeDir); !os.IsNotExist(err) {
		t.Fatalf("the Chief's old home %s is still there: %v", chief.HomeDir, err)
	}
	if got := w.App().Initial.Settings["notebook.root.effective"]; got != root {
		t.Fatalf("the profile's Notebook folder = %v, want %q", got, root)
	}
	woken := startCrew(t, cli, "chief", "")
	w.Launched(string(woken.SessionID))
	if session := queriedSession(t, cli, string(woken.SessionID)); string(session.Directory) != home {
		t.Fatalf("the Chief woke in %s, want its home in the picked Notebook, %s", session.Directory, home)
	}

	again := chiefSetupFromApp(app, "again", protocol.CrewSetMessage{NotebookRoot: protocol.Ptr(w.Path("other"))})
	if again.Success || !strings.Contains(protocol.Deref(again.Error), "picked once, at setup") {
		t.Fatalf("picking the Notebook folder of a configured Chief = %+v, want a refusal naming the profile setting", again)
	}
}

func TestChiefSetupThatCannotMoveTheHomeLeavesTheNotebookFolderAndTheChiefAsTheyWere(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	own, defaultFolder := w.Path("own-notebook"), fsNotebookRoot(t, w)
	setSetting(t, app, "notebook.root", own)
	chief := moveCrewHome(t, w, "chief").Member
	for _, c := range []struct{ requestID, root, refusal string }{
		{"inside-home", filepath.Join(chief.HomeDir, "nested"), "inside it"},
		{"inside-default", filepath.Join(defaultFolder, "nested"), "the default Notebook folder " + defaultFolder},
	} {
		set := chiefSetupFromApp(app, c.requestID, protocol.CrewSetMessage{Agent: protocol.Ptr("claude"), Model: protocol.Ptr("claude-sonnet-fake"), NotebookRoot: protocol.Ptr(c.root)})
		if set.Success || !strings.Contains(protocol.Deref(set.Error), c.refusal) {
			t.Fatalf("Chief setup into %s = %+v (%s), want a refusal naming %q", c.root, set, protocol.Deref(set.Error), c.refusal)
		}
		if got := w.App().Initial.Settings["notebook.root.effective"]; got != own {
			t.Fatalf("a failed setup left the Notebook folder at %v, want %v", got, own)
		}
		if after := chiefOfRoster(t, crewRoster(t, cli)); after.Agent != nil || after.HomeDir != chief.HomeDir {
			t.Fatalf("a failed setup changed the Chief: %+v", after)
		}
	}
}

func execOnWorldDB(t *testing.T, dir, statement string, args ...any) {
	t.Helper()
	db, err := sql.Open("sqlite3", filepath.Join(dir, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if _, err := db.Exec(statement, args...); err != nil {
		t.Fatal(err)
	}
}
