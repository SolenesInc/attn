package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAChatSignInHoldsAShellWithNoTileThatOnlyItsProfileSees(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	signIn := protocol.ChatSignInPlace{Agent: string(fakeagent.ClaudeChat), Provider: "claude"}
	held := func(p *testworld.Peer, h fakeagent.Harness, placement protocol.SessionPlacement) protocol.SpawnResultMessage {
		t.Helper()
		result, desktopID, paneID := w.RequestSpawn(p, h, w.Path("shell"), func(m *protocol.SpawnSessionMessage) {
			m.Placement = &placement
		})
		if result.Success && (desktopID != "" || paneID != "") {
			t.Errorf("a shell spawned into a chat sign-in got pane %q on desktop %q; want no pane", paneID, desktopID)
		}
		return result
	}
	holding := func(bindings []protocol.TerminalBinding, session protocol.SessionID) bool {
		return slices.ContainsFunc(bindings, func(b protocol.TerminalBinding) bool {
			return b.SessionID == session && b.ChatSignIn != nil && *b.ChatSignIn == signIn && b.AskID == nil && b.MoveCheck == nil
		})
	}
	refused := func(result protocol.SpawnResultMessage, want string) {
		t.Helper()
		if result.Success || !strings.Contains(protocol.Deref(result.Error), want) {
			t.Errorf("the spawn was answered success=%v %q; want a refusal saying %q", result.Success, protocol.Deref(result.Error), want)
		}
	}

	inSignIn := protocol.SessionPlacement{ChatSignIn: &signIn}
	shell := held(app, shellHarness, inSignIn)
	if !shell.Success {
		t.Fatalf("spawning a shell into the sign-in to claude of claude-chat: %q", protocol.Deref(shell.Error))
	}
	testworld.Await(app, protocol.EventTerminalBindingsUpdated, func(m protocol.TerminalBindingsUpdatedMessage) bool {
		return holding(m.TerminalBindings, shell.ID)
	})
	fresh := w.App()
	if !holding(fresh.Initial.TerminalBindings, shell.ID) {
		t.Errorf("an app connecting now sees bindings %+v; want the sign-in holding shell %s", fresh.Initial.TerminalBindings, shell.ID)
	}
	for _, desktop := range fresh.Initial.Desktops {
		for _, pane := range desktop.Panes {
			if pane.SessionID == shell.ID {
				t.Errorf("desktop %s shows pane %s for shell %s, which the sign-in holds", desktop.ID, pane.PaneID, shell.ID)
			}
		}
	}
	id := uuid.NewString()
	other := mustProfileRequest(app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: id, Name: "Other"}, id).Profile
	if elsewhere := w.AppOn(other.ID); holding(elsewhere.Initial.TerminalBindings, shell.ID) {
		t.Errorf("an app on profile Other sees the sign-in holding shell %s, which belongs to another profile", shell.ID)
	}

	refused(held(app, shellHarness, protocol.SessionPlacement{ChatSignIn: &signIn, DesktopID: protocol.Ptr(fresh.Initial.Desktops[0].ID)}), "beside chat_sign_in")
	refused(held(app, shellHarness, protocol.SessionPlacement{ChatSignIn: &signIn, MoveCheck: protocol.Ptr("linger")}), "beside chat_sign_in")
	refused(held(app, fakeagent.Claude, inSignIn), "holds only a shell")
	refused(held(app, shellHarness, protocol.SessionPlacement{ChatSignIn: &protocol.ChatSignInPlace{Agent: string(fakeagent.ClaudeChat)}}), "name both")

	mark := len(app.Log())
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: shell.ID})
	testworld.AwaitSince(app, mark, protocol.EventTerminalBindingsUpdated, func(m protocol.TerminalBindingsUpdatedMessage) bool {
		return !slices.ContainsFunc(m.TerminalBindings, func(b protocol.TerminalBinding) bool { return b.SessionID == shell.ID })
	})
}
