package daemon_test

import (
	"fmt"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestADelegateLandsOnTheDesktopItsCallerNames(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	cwd := w.Path("notes")
	sourceResult, sourceDesktop, sourcePane := w.RequestSpawn(app, fakeagent.Codex, cwd)
	source := sourceResult.ID
	profile := app.SelectedProfile()
	id := "create-ops"
	ops := mustProfileRequest(app, protocol.DesktopCreateMessage{Cmd: protocol.CmdDesktopCreate, RequestID: id, ProfileID: profile, Name: protocol.Ptr("Ops")}, id).Desktops[0]
	w.Spawn(app, fakeagent.Codex, w.Path("ops-anchor"))
	unnamed := createDesktop(app, profile)
	w.Spawn(app, fakeagent.Codex, w.Path("unnamed-anchor"))
	focusAgent(t, w, app, string(source))
	side := createProfile(app, "Side")

	delegate := func(name, desktop string) (*protocol.DelegateResult, error) {
		request := brief(cwd, "Watch the deploy")
		request.Agent = protocol.Ptr("codex")
		request.SourceSessionID = protocol.Ptr(source)
		request.Label = protocol.Ptr(name)
		request.Desktop = protocol.Ptr(desktop)
		return cli.Delegate(request)
	}

	for i, row := range []struct {
		name, ref, want string
		wantPanes       int
	}{
		{name: "by shortcut digit onto another desktop", ref: fmt.Sprint(protocol.Deref(ops.ShortcutSlot)), want: ops.ID, wantPanes: 2},
		{name: "by name, in any case, beside the active pane", ref: "oPS", want: ops.ID, wantPanes: 3},
		{name: "by id", ref: unnamed.ID, want: unnamed.ID, wantPanes: 2},
		{name: "by the label an unnamed desktop shows", ref: fmt.Sprintf("desktop %d", protocol.Deref(unnamed.ShortcutSlot)), want: unnamed.ID, wantPanes: 3},
		{name: "by the caller's own desktop, beside the caller", ref: "1", want: sourceDesktop, wantPanes: 2},
	} {
		result, err := delegate(fmt.Sprintf("d%d", i), row.ref)
		if err != nil {
			t.Fatalf("%s: %v", row.name, err)
		}
		if got := protocol.Deref(result.DesktopID); got != row.want {
			t.Fatalf("%s: the delegate landed on desktop %s; want %s", row.name, got, row.want)
		}
		pane := protocol.Deref(result.PaneID)
		arrangement := testworld.Await(app, protocol.EventProfileArrangementChanged, func(e protocol.ProfileArrangementChangedMessage) bool {
			for _, desktop := range e.Desktops {
				if desktop.ID == row.want && strings.Contains(desktop.TreeJson, pane) {
					return true
				}
			}
			return false
		})
		for _, desktop := range arrangement.Desktops {
			if desktop.ID == row.want && len(desktop.Panes) != row.wantPanes {
				t.Errorf("%s: desktop %s holds %d panes; want %d", row.name, desktop.ID, len(desktop.Panes), row.wantPanes)
			}
			if desktop.ID == sourceDesktop && desktop.ActivePaneID != sourcePane {
				t.Errorf("%s: the caller's desktop now shows pane %s; want the caller's %s", row.name, desktop.ActivePaneID, sourcePane)
			}
		}
		if arrangement.Profile.CurrentDesktopID != sourceDesktop {
			t.Errorf("%s: the profile now shows desktop %s; want the caller's %s", row.name, arrangement.Profile.CurrentDesktopID, sourceDesktop)
		}
	}

	for _, row := range []struct {
		name, ref string
		want      []string
	}{
		{name: "an unknown name", ref: "nope", want: []string{`unknown desktop "nope"`, "1 Desktop 1", "2 Ops (" + ops.ID + ")"}},
		{name: "a desktop of another profile", ref: side.CurrentDesktopID, want: []string{`belongs to profile "Side"`, "2 Ops"}},
	} {
		_, err := delegate("refused", row.ref)
		if err == nil {
			t.Errorf("%s: the delegation was accepted; want it refused", row.name)
			continue
		}
		for _, want := range row.want {
			if !strings.Contains(err.Error(), want) {
				t.Errorf("%s: the refusal reads %q; want it to name %q", row.name, err, want)
			}
		}
	}
}

func TestALaunchOntoAMissingDesktopDropsTheAnchorAndRecreatesOnlyNumberedTargets(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	profile := app.SelectedProfile()
	cwd := w.Path("source")
	source, current, sourcePane := w.RequestSpawn(app, fakeagent.Codex, cwd)
	w.Launched(string(source.ID))
	numbered := profiles.NumberedDesktopID(profile, 8)
	for _, launch := range []struct{ name, desktop, want string }{
		{name: "numbered", desktop: numbered, want: numbered},
		{name: "unnumbered", desktop: "desktop-missing", want: current},
	} {
		spawned, desktopID, _ := w.RequestSpawn(app, fakeagent.Codex, w.Path(launch.name), func(m *protocol.SpawnSessionMessage) {
			m.Placement = &protocol.SessionPlacement{DesktopID: protocol.Ptr(launch.desktop), AnchorPaneID: protocol.Ptr("missing-anchor")}
		})
		if !spawned.Success || desktopID != launch.want {
			t.Fatalf("the %s spawn = %+v on %s; want success on %s", launch.name, spawned, desktopID, launch.want)
		}
		w.Launched(string(spawned.ID))
	}

	delegates := map[int]protocol.SessionID{}
	for _, delegation := range []struct {
		slot int
		ref  string
	}{
		{slot: 7, ref: "7"},
		{slot: 9, ref: profiles.NumberedDesktopID(profile, 9)},
	} {
		request := brief(cwd, "Watch the deploy")
		request.Agent = protocol.Ptr("codex")
		request.SourceSessionID = protocol.Ptr(source.ID)
		request.Label = protocol.Ptr(fmt.Sprintf("watcher-%d", delegation.slot))
		request.Desktop = protocol.Ptr(delegation.ref)
		result, err := w.Client().Delegate(request)
		if err != nil {
			t.Fatalf("delegating onto %s: %v", delegation.ref, err)
		}
		if target := profiles.NumberedDesktopID(profile, delegation.slot); protocol.Deref(result.DesktopID) != target {
			t.Fatalf("the delegate for %s landed on %s; want recreated %s", delegation.ref, protocol.Deref(result.DesktopID), target)
		}
		delegates[delegation.slot] = result.SessionID
	}

	arrangement := viewProfile(t, w, profile)
	if arrangement.profile.CurrentDesktopID != current {
		t.Errorf("current desktop = %s; want %s", arrangement.profile.CurrentDesktopID, current)
	}
	if caller := arrangement.desktops[current]; caller.ActivePaneID != sourcePane {
		t.Errorf("current desktop shows %s; want caller %s", caller.ActivePaneID, sourcePane)
	}
	for slot, delegate := range delegates {
		desktop := arrangement.desktops[profiles.NumberedDesktopID(profile, slot)]
		if protocol.Deref(desktop.ShortcutSlot) != slot || len(desktop.Panes) != 1 || desktop.Panes[0].SessionID != delegate {
			t.Errorf("recreated desktop = %+v; want slot %d holding only the delegate", desktop, slot)
		}
	}
}

func TestADelegateWhoseDispatcherClosedBeforeItsSpawnStillLaunchesOnTheDispatchersDesktop(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	spawning := w.PauseAt(pausepoint.DelegationSpawning)
	cli := w.Client()
	repo := newRepo(t, "shop")
	w.SetCodexFolderTrust(repo, "trusted")
	dispatcher, dispatcherDesktop, _ := w.RequestSpawn(app, fakeagent.Codex, repo)
	w.Launched(string(dispatcher.ID))

	request := brief(repo, "Add a discount field")
	request.Agent = protocol.Ptr("codex")
	request.SourceSessionID = protocol.Ptr(dispatcher.ID)
	request.Checkout = delegateNewWorktree("feature/discount", "main")
	operation, err := cli.StartDelegation(request)
	if err != nil {
		t.Fatal(err)
	}
	spawning.Await()
	closeSessionPane(app, string(dispatcher.ID))
	spawning.Release()

	operation, err = cli.AwaitDelegation(operation, func(*protocol.DelegationOperation) {})
	if err != nil || operation.State == protocol.DelegationOperationStateFailed || operation.Result == nil {
		t.Fatalf("delegation after its dispatcher closed = %+v, %v; want it completed", operation, err)
	}
	if got := protocol.Deref(operation.Result.DesktopID); got != dispatcherDesktop {
		t.Errorf("the delegate landed on desktop %s; want the closed dispatcher's %s", got, dispatcherDesktop)
	}
	pane := protocol.Deref(operation.Result.PaneID)
	testworld.Await(app, protocol.EventProfileArrangementChanged, func(e protocol.ProfileArrangementChangedMessage) bool {
		for _, desktop := range e.Desktops {
			if desktop.ID == dispatcherDesktop && strings.Contains(desktop.TreeJson, pane) {
				return true
			}
		}
		return false
	})
}
