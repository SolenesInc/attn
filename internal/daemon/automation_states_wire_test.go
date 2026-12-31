package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func automationStates(app *testworld.Peer, ids ...int) []protocol.AutomationState {
	app.T.Helper()
	return testworld.Request(app, protocol.AutomationStatesGetMessage{Cmd: protocol.CmdAutomationStatesGet, DefinitionIds: ids}, protocol.EventAutomationStates, func(m protocol.AutomationStatesMessage) bool {
		return slices.Equal(m.DefinitionIds, ids)
	}).Automations
}

func automationVersions(app *testworld.Peer, id int) []protocol.AutomationVersion {
	app.T.Helper()
	return testworld.Request(app, protocol.AutomationVersionsGetMessage{Cmd: protocol.CmdAutomationVersionsGet, DefinitionID: id}, protocol.EventAutomationVersions, func(m protocol.AutomationVersionsMessage) bool {
		return m.DefinitionID == id
	}).Versions
}

func TestTheAppReadsAProfilesAutomationsWithTheirRunsAndKeptVersions(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.reports(rent.ID, "The rent is paid.\nSee [rent.md].")
	r.takesNote("The rent is paid.")
	run := r.awaitOutcome(rent.ID, "answered")
	var sweep protocol.AutomationDefinitionSummary
	automationUnreachableFolder(t, r.world, "gone", func() {
		sweep = applyAutomation(t, r.cli, automationOneTimeSpec(r.world, "Sweep", "2099-01-01T09:00", "latest"))
	})
	chat := r.chatOf(rent.ID)

	states := automationStates(r.app)
	if len(states) != 2 {
		t.Fatalf("the app reads %+v, want the routine and the automation", states)
	}
	routine, other := states[0], states[1]
	if routine.ID != rent.ID || routine.Name != "Rent check" || !routine.Enabled || routine.Removed || protocol.Deref(routine.Bot) != r.bot.ID ||
		routine.When != rent.When || protocol.Deref(routine.Cron) != "0 * * * *" || protocol.Deref(routine.TimeZone) != "Europe/Stockholm" ||
		protocol.Deref(routine.NextRunAt) == "" || routine.Prompt != "Check the rent." || routine.Revision != 1 || protocol.Deref(routine.Session) != chat {
		t.Errorf("the routine reads %+v", routine)
	}
	if len(routine.Runs) != 1 || routine.Runs[0].ID != run.ID || routine.Runs[0].At != run.At || protocol.Deref(routine.Runs[0].Outcome) != "answered" ||
		protocol.Deref(routine.Runs[0].Line) != "The rent is paid." || protocol.Deref(routine.Runs[0].Session) != chat {
		t.Errorf("the routine's runs read %+v, want the one that answered", routine.Runs)
	}
	if other.ID != sweep.ID || other.Bot != nil || other.Session != nil || protocol.Deref(other.At) != "2099-01-01T09:00" || len(other.Runs) != 0 {
		t.Errorf("the automation that is no routine reads %+v", other)
	}

	r.set("Rent check", command.RoutineSetArgs{Name: "Rent and water", Prompt: "Check both."})
	runBot[protocol.Routine](t, r.cli, "routine remove", command.RoutineRemoveArgs{Bot: r.bot.ID, Routine: "Rent and water"})
	if again := automationStates(r.app, rent.ID); len(again) != 1 || !again[0].Removed || again[0].Revision != 3 || again[0].NextRunAt != nil {
		t.Errorf("the removed routine reads %+v, want it marked removed at revision 3", again)
	}
	versions := automationVersions(r.app, rent.ID)
	var read []string
	for _, v := range versions {
		if v.SavedAt == "" || v.When != rent.When {
			t.Errorf("version %d reads %+v, want when it was saved and its schedule", v.Revision, v)
		}
		read = append(read, strings.Join([]string{v.Name, v.Prompt}, ": "))
	}
	if !slices.Equal(read, []string{"Rent and water: Check both.", "Rent and water: Check both.", "Rent check: Check the rent."}) || !versions[0].Removed || versions[1].Removed {
		t.Errorf("the versions read %+v, want the removal, the change and the making, newest first", versions)
	}

	elsewhere := r.AppOn(string(createProfile(r.app, "Elsewhere").ID))
	if leaked := automationStates(elsewhere); len(leaked) != 0 {
		t.Errorf("another profile reads the automations %+v", leaked)
	}
	if leaked := automationStates(elsewhere, rent.ID); len(leaked) != 0 {
		t.Errorf("another profile reads the routine by its id: %+v", leaked)
	}
	if leaked := automationVersions(elsewhere, rent.ID); len(leaked) != 0 {
		t.Errorf("another profile reads the routine's versions: %+v", leaked)
	}
}

func TestAnAgentOnNoDesktopOpensBesideTheAgentItIsAskedToOpenBeside(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask().Answer(noWords)
	r.awaitOutcome(rent.ID, "no_reply")
	if shown := requestShowSession(r.app, string(r.bot.SessionID)); !shown.Success {
		t.Fatalf("show the bot chat: %s", protocol.Deref(shown.Error))
	}
	inFront := r.Spawn(r.app, fakeagent.Claude, r.Path("shop"))
	if shown := requestShowSession(r.app, inFront); !shown.Success {
		t.Fatalf("show the agent in front: %s", protocol.Deref(shown.Error))
	}
	home, botPane := placedPane(t, r.world, string(r.bot.SessionID))
	switchDesktop(r.app, string(home.ProfileID), createDesktop(r.app, string(home.ProfileID)).ID)

	chat := r.chatOf(rent.ID)
	mustProfileRequest(r.app, protocol.DesktopShowSessionMessage{Cmd: protocol.CmdDesktopShowSession, RequestID: "open-run", SessionID: chat, BesideSessionID: protocol.Ptr(r.bot.SessionID)}, "open-run")
	desktop, pane := placedPane(t, r.world, string(chat))
	_, frontPane := placedPane(t, r.world, inFront)
	place := func(id string) int { return strings.Index(desktop.TreeJson, id) }
	if desktop.ID != home.ID || place(botPane) > place(pane) || place(pane) > place(frontPane) {
		t.Errorf("the routine chat opened as %s on desktop %s with the layout %s, want it on %s between the bot chat %s and the agent %s", pane, desktop.ID, desktop.TreeJson, home.ID, botPane, frontPane)
	}
}
