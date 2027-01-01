package daemon_test

import (
	"fmt"
	"os"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func readLaunchSetting(app *testworld.Peer, kind, id string) protocol.LaunchDesktopItem {
	app.T.Helper()
	req := protocol.LaunchDesktopGetMessage{Cmd: protocol.CmdLaunchDesktopGet, RequestID: "get-" + kind + id, Kind: protocol.LaunchDesktopKind(kind), ItemID: id}
	result := testworld.Request(app, req, protocol.EventLaunchDesktopResult, func(r protocol.LaunchDesktopResultMessage) bool { return r.RequestID == req.RequestID })
	if !result.Success || result.Item == nil {
		app.T.Fatalf("read launch setting: %+v", result)
	}
	return *result.Item
}

// awaitDesktopRemoved waits, on a client that saw the desktop, for the arrangement without it.
func awaitDesktopRemoved(t *testing.T, w *world, profileID, desktopID string) {
	t.Helper()
	observer := w.AppOn(profileID)
	defer observer.Close()
	gone := func(desktops []protocol.Desktop) bool {
		return !slices.ContainsFunc(desktops, func(d protocol.Desktop) bool { return d.ID == desktopID })
	}
	if gone(observer.Initial.Desktops) {
		return
	}
	testworld.Await(observer, protocol.EventProfileArrangementChanged, func(m protocol.ProfileArrangementChangedMessage) bool {
		return string(m.Profile.ID) == profileID && gone(m.Desktops)
	})
}

func assertBackgroundPlacement(t *testing.T, w *world, profileID, sessionID, target, current, active string) {
	t.Helper()
	view := viewProfile(t, w, profileID)
	desktop, _ := view.paneOf(t, sessionID)
	if desktop.ID != target || view.profile.CurrentDesktopID != current || view.desktops[current].ActivePaneID != active {
		t.Fatalf("launch %s placed on %s, current=%s active=%s; want target=%s current=%s active=%s", sessionID, desktop.ID, view.profile.CurrentDesktopID, view.desktops[current].ActivePaneID, target, current, active)
	}
}

func writeLaunchChoice(app *testworld.Peer, kind, id string, setting protocol.LaunchDesktopSetting) protocol.LaunchDesktopItem {
	req := protocol.LaunchDesktopSetMessage{Cmd: protocol.CmdLaunchDesktopSet, RequestID: "choice-" + kind + id, Kind: protocol.LaunchDesktopKind(kind), ItemID: id, Setting: &setting}
	result := testworld.Request(app, req, protocol.EventLaunchDesktopResult, func(r protocol.LaunchDesktopResultMessage) bool { return r.RequestID == req.RequestID })
	if !result.Success || result.Item == nil {
		app.T.Fatalf("launch choice: %+v", result)
	}
	return *result.Item
}

func TestANewDesktopChoiceExistsAtOnceAndItemsChoosingItShareIt(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	profile := app.SelectedProfile()
	caller := w.Spawn(app, fakeagent.Claude, w.Path("requester"))
	w.Launched(caller)
	focusAgent(t, w, app, caller)
	before := viewProfile(t, w, profile)
	current, active := before.profile.CurrentDesktopID, before.desktops[before.profile.CurrentDesktopID].ActivePaneID
	slot5 := profile + "/desktop_5"
	chosen := writeLaunchChoice(app, "crew", "trellis", protocol.LaunchDesktopSetting{DesktopName: protocol.Ptr("Review"), DesktopID: protocol.Ptr(slot5)})
	if protocol.Deref(chosen.Setting.DesktopID) != slot5 || protocol.Deref(chosen.Setting.Label) != "5 · Review" || !chosen.Confirmed {
		t.Fatalf("new desktop on an empty slot: %+v", chosen)
	}
	if created, exists := viewProfile(t, w, profile).desktops[slot5]; !exists || created.Name != "Review" || len(created.Panes) != 0 {
		t.Fatalf("the chosen desktop was not created empty and named: %+v", created)
	}
	if shared := writeLaunchChoice(app, "crew", "alder", protocol.LaunchDesktopSetting{DesktopID: protocol.Ptr(slot5)}); protocol.Deref(shared.Setting.Label) != "5 · Review" {
		t.Fatalf("shared choice: %+v", shared)
	}
	for _, member := range []string{"trellis", "alder"} {
		day, err := crewStartFrom(t, cli, member, protocol.SessionID(caller))
		if err != nil {
			t.Fatal(err)
		}
		w.Launched(string(day.SessionID))
		assertBackgroundPlacement(t, w, profile, string(day.SessionID), slot5, current, active)
	}

	mustProfileRequest(app, protocol.DesktopRenameMessage{Cmd: protocol.CmdDesktopRename, RequestID: "rename", DesktopID: slot5, Name: "Renamed"}, "rename")
	testworld.Await(app, protocol.EventCrewUpdated, func(e protocol.CrewUpdatedMessage) bool {
		renamed := 0
		for _, m := range e.Members {
			if (m.ID == "alder" || m.ID == "trellis") && m.LaunchDesktop != nil && protocol.Deref(m.LaunchDesktop.Label) == "5 · Renamed" {
				renamed++
			}
		}
		return renamed == 2
	})
}

func TestSettingAMemberRefusesADesktopOfAnotherProfile(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app := w.App()
	profile := app.SelectedProfile()
	side := createProfile(app, "Side")
	foreign := viewProfile(t, w, string(side.ID)).profile.CurrentDesktopID
	before := viewProfile(t, w, profile)
	set := testworld.Request(app, protocol.CrewSetMessage{
		Cmd: protocol.CmdCrewSet, RequestID: protocol.Ptr("foreign-desktop"), Member: "keel",
		LaunchDesktopSetting: &protocol.LaunchDesktopSetting{DesktopID: protocol.Ptr(foreign), DesktopName: protocol.Ptr("Review")},
	}, protocol.EventCrewSetResult, func(r protocol.CrewSetResultMessage) bool { return r.RequestID == "foreign-desktop" })
	if set.Success || !strings.Contains(protocol.Deref(set.Error), "belongs to profile") {
		t.Fatalf("crew_set with a desktop of another profile = success %v, error %q", set.Success, protocol.Deref(set.Error))
	}
	if after := viewProfile(t, w, profile); len(after.desktops) != len(before.desktops) {
		t.Fatalf("the refused change made a desktop: %+v", after.desktops)
	}
}

func TestReopenReturnsToItsNumberedDesktopEvenAfterItWasRemoved(t *testing.T) {
	t.Setenv("ATTN_EMPTY_DESKTOP_GRACE", "0")
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	profile := app.SelectedProfile()
	anchor := w.Spawn(app, fakeagent.Codex, w.Path("anchor"))
	w.Launched(anchor)
	focusAgent(t, w, app, anchor)
	current, active := placedPane(t, w, anchor)
	session := w.Spawn(app, fakeagent.Codex, w.Path("resume"))
	agent := w.Launched(session)
	app.TypeLine(session, "hello")
	agent.Prompted()
	agent.Reply("Ready. <!-- attn:state=idle -->")
	target := createDesktop(app, profile)
	if target.ID != fmt.Sprintf("%s/desktop_%d", profile, protocol.Deref(target.ShortcutSlot)) {
		t.Fatalf("a desktop on ⌘%d has id %s", protocol.Deref(target.ShortcutSlot), target.ID)
	}
	targetAnchor := w.Spawn(app, fakeagent.Codex, w.Path("target-anchor"))
	w.Launched(targetAnchor)
	switchDesktop(app, profile, current.ID)
	if err := cli.RunCommand("terminal move", protocol.SessionID(session), map[string]any{"terminal": session, "desktop": target.ID}, new(protocol.TerminalMoveResult)); err != nil {
		t.Fatal(err)
	}
	closeSession(t, cli, session, "done")
	awaitClosed(app, session)
	closeSession(t, cli, targetAnchor, "empty the desktop")
	awaitClosed(app, targetAnchor)
	awaitDesktopRemoved(t, w, profile, target.ID)
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)}); err != nil {
		t.Fatal(err)
	}
	w.Launched(session)
	assertBackgroundPlacement(t, w, profile, session, target.ID, current.ID, active)
}

func TestANamedDesktopIsNeverRemovedUntilItsNameIsCleared(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app := w.App()
		profile := app.SelectedProfile()
		left := app.LeaveHome().ID
		named := createDesktop(app, profile)
		mustProfileRequest(app, protocol.DesktopRenameMessage{Cmd: protocol.CmdDesktopRename, RequestID: "name", DesktopID: named.ID, Name: "Notes"}, "name")
		shown := createDesktop(app, profile)
		w.advance(time.Hour)
		view := viewProfile(t, w, profile)
		if _, exists := view.desktops[named.ID]; !exists {
			t.Fatal("an empty named desktop was removed")
		}
		_, leftRemains := view.desktops[left]
		if _, shownRemains := view.desktops[shown.ID]; leftRemains || !shownRemains || view.profile.CurrentDesktopID != shown.ID {
			t.Fatalf("after an hour the profile holds %v with %s current, want the empty desktop the user left removed and the empty current desktop %s kept", view.desktops, view.profile.CurrentDesktopID, shown.ID)
		}
		mustProfileRequest(app, protocol.DesktopRenameMessage{Cmd: protocol.CmdDesktopRename, RequestID: "unname", DesktopID: named.ID, Name: ""}, "unname")
		w.advance(29 * time.Second)
		if _, exists := viewProfile(t, w, profile).desktops[named.ID]; !exists {
			t.Fatal("a desktop unnamed 29s ago was removed")
		}
		w.advance(time.Second)
		testworld.Await(app, protocol.EventProfileArrangementChanged, func(m protocol.ProfileArrangementChangedMessage) bool {
			return !slices.ContainsFunc(m.Desktops, func(d protocol.Desktop) bool { return d.ID == named.ID })
		})
	})
}

func TestAFreshInstanceStartsCrewFoundAtFirstStartOnTheirOwnDesktopsWithoutALaunchReview(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	profile := app.SelectedProfile()
	view := viewProfile(t, w, profile)
	if len(view.desktops) != 2 {
		t.Fatalf("fresh instance created %d desktops, want Home and an empty one, before any crew woke: %+v", len(view.desktops), view.desktops)
	}
	for member, name := range map[string]string{"alder": "Alder", "keel": "Keel", "trellis": "Trellis"} {
		item := readLaunchSetting(app, "crew", member)
		wantLabel := name + " (no ⌘ number)"
		if !item.Confirmed || protocol.Deref(item.Setting.DesktopID) == "" || protocol.Deref(item.Setting.Label) != wantLabel {
			t.Fatalf("%s starts on %+v, want confirmed lazy own desktop %q", member, item, wantLabel)
		}
	}
	giveImportedMemberAHarness(t, cli, "alder")
	wake := startCrew(t, cli, "alder", "")
	w.Launched(string(wake.SessionID))
	desktop, _ := viewProfile(t, w, profile).paneOf(t, string(wake.SessionID))
	if desktop.Name != "Alder" || desktop.ShortcutSlot != nil {
		t.Fatalf("woken alder placed on %+v, want unslotted Alder desktop", desktop)
	}
}

func TestEphemeralOwnLaunchDesktopsReapWhenEmptyAndRecreateOnNextRun(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		profile := app.SelectedProfile()
		startDesktop := app.LeaveHome().ID
		starting := len(viewProfile(t, w, profile).desktops)
		w.terminalClaude(t, app, "anchor")
		dir := w.Path("nightly")
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
		makeSpec := func(name string) string {
			return fmt.Sprintf("api_version: attn.dev/automations/v1alpha1\nname: %s\ntrigger: {type: manual}\nprompt: Check locally.\nlaunch: {driver: claude}\nlocation: {type: directory, path: %q}\n", name, dir)
		}
		defined := applyAutomation(t, cli, makeSpec("Nightly check"))
		if len(viewProfile(t, w, profile).desktops) != starting {
			t.Fatalf("defining an automation created an eager empty desktop: %+v", viewProfile(t, w, profile).desktops)
		}

		// User-kept launch desktops that must never be reaped when empty:
		// 1. Slotted launch desktop
		slottedDef := applyAutomation(t, cli, makeSpec("Slotted check"))
		slottedChoice := writeLaunchChoice(app, "automation", fmt.Sprint(slottedDef.ID), protocol.LaunchDesktopSetting{DesktopName: protocol.Ptr("Slotted check"), DesktopID: protocol.Ptr(profile + "/desktop_5")})
		slottedID := protocol.Deref(slottedChoice.Setting.DesktopID)
		// 2. Custom-named unslotted launch desktop (name differs from item's own name)
		customDef := applyAutomation(t, cli, makeSpec("Custom check"))
		customChoice := writeLaunchChoice(app, "automation", fmt.Sprint(customDef.ID), protocol.LaunchDesktopSetting{DesktopName: protocol.Ptr("Ops")})
		customID := protocol.Deref(customChoice.Setting.DesktopID)
		// 3. Shared unslotted launch desktop (two items share it)
		sharedDefA := applyAutomation(t, cli, makeSpec("Shared check"))
		sharedDefB := applyAutomation(t, cli, makeSpec("Shared buddy"))
		sharedChoice := writeLaunchChoice(app, "automation", fmt.Sprint(sharedDefA.ID), protocol.LaunchDesktopSetting{DesktopName: protocol.Ptr("Shared check")})
		sharedID := protocol.Deref(sharedChoice.Setting.DesktopID)
		writeLaunchChoice(app, "automation", fmt.Sprint(sharedDefB.ID), protocol.LaunchDesktopSetting{DesktopID: protocol.Ptr(sharedID)})

		// Run the default-own-desktop automation: lazily creates its unslotted desktop.
		firstRun, err := cli.AutomationRun(defined.ID, "first", "")
		if err != nil {
			t.Fatal(err)
		}
		firstSession := string(protocol.Deref(firstRun.SessionID))
		w.bootTerminalClaude(t, firstSession)
		firstDesktop, _ := viewProfile(t, w, profile).paneOf(t, firstSession)
		if firstDesktop.Name != "Nightly check" || firstDesktop.ShortcutSlot != nil || !protocol.Deref(firstDesktop.Ephemeral) {
			t.Fatalf("first run desktop = %+v", firstDesktop)
		}

		// Switch to it, close its run while viewing it: must stay alive while current.
		switchDesktop(app, profile, firstDesktop.ID)
		lifeMove(t, cli, firstSession, protocol.Deref(firstRun.SeedID), "harvest", "done", "")
		closeSession(t, cli, firstSession, "done")
		awaitClosed(app, firstSession)
		w.advance(time.Hour)
		if _, exists := viewProfile(t, w, profile).desktops[firstDesktop.ID]; !exists {
			t.Fatal("currently viewed empty ephemeral launch desktop was reaped")
		}

		// Leave it: stays for 29s grace, reaped at 30s.
		switchDesktop(app, profile, startDesktop)
		w.advance(29 * time.Second)
		if _, exists := viewProfile(t, w, profile).desktops[firstDesktop.ID]; !exists {
			t.Fatal("ephemeral launch desktop was reaped before the 30s grace elapsed")
		}
		w.advance(time.Second)
		awaitDesktopRemoved(t, w, profile, firstDesktop.ID)

		// All user-kept launch desktops survived the entire hour+30s and are non-ephemeral.
		kept := viewProfile(t, w, profile).desktops
		for label, id := range map[string]string{"slotted": slottedID, "custom-named": customID, "shared": sharedID} {
			desktop, exists := kept[id]
			if !exists {
				t.Fatalf("%s launch desktop %s was unexpectedly reaped", label, id)
			}
			if protocol.Deref(desktop.Ephemeral) {
				t.Fatalf("%s launch desktop %s was unexpectedly marked ephemeral", label, id)
			}
		}

		// Launch setting still shows the automation's own desktop label, and a second run recreates it.
		setting := readLaunchSetting(app, "automation", fmt.Sprint(defined.ID))
		if protocol.Deref(setting.Setting.Label) != "Nightly check (no ⌘ number)" {
			t.Fatalf("launch setting after reap = %+v", setting)
		}
		secondRun, err := cli.AutomationRun(defined.ID, "second", "")
		if err != nil {
			t.Fatal(err)
		}
		secondSession := string(protocol.Deref(secondRun.SessionID))
		w.bootTerminalClaude(t, secondSession)
		secondDesktop, _ := viewProfile(t, w, profile).paneOf(t, secondSession)
		if secondDesktop.Name != "Nightly check" || secondDesktop.ShortcutSlot != nil || secondDesktop.ID == firstDesktop.ID || !protocol.Deref(secondDesktop.Ephemeral) {
			t.Fatalf("recreated automation desktop = %+v (previous %s)", secondDesktop, firstDesktop.ID)
		}

		// Renaming the automation while its ephemeral desktop is live keeps it ephemeral and updates its name.
		renamedSpec := fmt.Sprintf("api_version: attn.dev/automations/v1alpha1\nid: %d\nname: Daily check\ntrigger: {type: manual}\nprompt: Check locally.\nlaunch: {driver: claude}\nlocation: {type: directory, path: %q}\n", defined.ID, dir)
		applyAutomation(t, cli, renamedSpec)
		if got := viewProfile(t, w, profile).desktops[secondDesktop.ID]; got.Name != "Daily check" || !protocol.Deref(got.Ephemeral) {
			t.Fatalf("renamed ephemeral desktop = %+v", got)
		}

		// Deleting the automation while its ephemeral desktop exists still lets it reap once empty.
		if err := cli.AutomationDelete(defined.ID); err != nil {
			t.Fatal(err)
		}
		lifeMove(t, cli, secondSession, protocol.Deref(secondRun.SeedID), "harvest", "done", "")
		closeSession(t, cli, secondSession, "done")
		awaitClosed(app, secondSession)
		w.advance(30 * time.Second)
		awaitDesktopRemoved(t, w, profile, secondDesktop.ID)

		// Crew member's own launch desktop follows the same lazy -> reap -> recreate lifecycle.
		agent := "claude"
		if _, err := cli.CrewSet("chief", &dir, &agent, nil, nil, nil); err != nil {
			t.Fatal(err)
		}
		chiefStart1, err := cli.CrewStart("chief", "", "")
		if err != nil {
			t.Fatal(err)
		}
		chiefSession1 := string(chiefStart1.SessionID)
		w.bootTerminalClaude(t, chiefSession1)
		chiefDesktop1, _ := viewProfile(t, w, profile).paneOf(t, chiefSession1)
		if chiefDesktop1.Name != "Chief" || chiefDesktop1.ShortcutSlot != nil || !protocol.Deref(chiefDesktop1.Ephemeral) {
			t.Fatalf("first chief desktop = %+v", chiefDesktop1)
		}
		if _, err := cli.CrewHandoff(chiefStart1.SessionID, "done", false); err != nil {
			t.Fatal(err)
		}
		awaitClosed(app, chiefSession1)
		w.advance(29 * time.Second)
		if _, exists := viewProfile(t, w, profile).desktops[chiefDesktop1.ID]; !exists {
			t.Fatal("chief ephemeral desktop was reaped before the 30s grace elapsed")
		}
		w.advance(time.Second)
		awaitDesktopRemoved(t, w, profile, chiefDesktop1.ID)

		chiefStart2, err := cli.CrewStart("chief", "", "")
		if err != nil {
			t.Fatal(err)
		}
		chiefSession2 := string(chiefStart2.SessionID)
		w.bootTerminalClaude(t, chiefSession2)
		chiefDesktop2, _ := viewProfile(t, w, profile).paneOf(t, chiefSession2)
		if chiefDesktop2.Name != "Chief" || chiefDesktop2.ShortcutSlot != nil || chiefDesktop2.ID == chiefDesktop1.ID || !protocol.Deref(chiefDesktop2.Ephemeral) {
			t.Fatalf("recreated chief desktop = %+v (previous %s)", chiefDesktop2, chiefDesktop1.ID)
		}
	})
}

func TestADesktopAnItemStartsOnIsNeverRemovedWhileItDoes(t *testing.T) {
	inCrewWorld(t, func(t *testing.T, w *world) {
		app := w.App()
		profile := app.SelectedProfile()
		tied := createDesktop(app, profile)
		writeLaunchChoice(app, "crew", "alder", protocol.LaunchDesktopSetting{DesktopID: protocol.Ptr(tied.ID)})
		other := createDesktop(app, profile)
		w.advance(time.Hour)
		if _, exists := viewProfile(t, w, profile).desktops[tied.ID]; !exists {
			t.Fatal("an empty desktop a crew member starts on was removed")
		}
		writeLaunchChoice(app, "crew", "alder", protocol.LaunchDesktopSetting{DesktopID: protocol.Ptr(other.ID)})
		w.advance(29 * time.Second)
		if _, exists := viewProfile(t, w, profile).desktops[tied.ID]; !exists {
			t.Fatal("a desktop untied 29s ago was removed")
		}
		w.advance(time.Second)
		awaitDesktopRemoved(t, w, profile, tied.ID)
	})
}
