package daemon_test

import (
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestTheNarrowestTileWidthDefaultsPersistsAndRefusesWhatItCannotHonour(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	requireCols := func(when string, settings map[string]any, cols string) {
		t.Helper()
		if settings["narrowest_tile_cols"] != cols {
			t.Fatalf("%s: narrowest_tile_cols = %v, want %s", when, settings["narrowest_tile_cols"], cols)
		}
	}
	set := func(key, value string) protocol.SettingsUpdatedMessage {
		requestID := key + "=" + value
		return testworld.Request(app, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: key, Value: value, RequestID: protocol.Ptr(requestID)},
			protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == requestID })
	}
	requireCols("a fresh daemon", app.Initial.Settings, "66")

	for _, value := range []string{"wide", "0", "-3", "6.5"} {
		answer := set("narrowest_tile_cols", value)
		if protocol.Deref(answer.Success) {
			t.Fatalf("narrowest_tile_cols = %q was accepted", value)
		}
		if refusal := protocol.Deref(answer.Error); !strings.Contains(refusal, "narrowest_tile_cols") || !strings.Contains(refusal, value) {
			t.Fatalf("the refusal of %q must name the key and the value: %q", value, refusal)
		}
	}
	requireCols("after the refusals", w.App().Initial.Settings, "66")

	if answer := set("narrowest_tile_cols", "86"); !protocol.Deref(answer.Success) {
		t.Fatalf("set narrowest_tile_cols = 86: %s", protocol.Deref(answer.Error))
	}
	requireCols("after setting it", w.App().Initial.Settings, "86")
	w.restart()
	requireCols("after a restart", w.App().Initial.Settings, "86")

	app = w.App()
	if answer := set("narrowest_tile_cols", ""); !protocol.Deref(answer.Success) {
		t.Fatalf("clearing narrowest_tile_cols: %s", protocol.Deref(answer.Error))
	}
	requireCols("after clearing the width", w.App().Initial.Settings, "66")
}

func TestADesktopKeepsItsOwnNarrowestWidthAcrossARestartUntilItIsCleared(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	watcher := w.App()
	profileID := app.SelectedProfile()
	first := app.Initial.Desktops[0].ID
	slot := 2
	second := createOrderedDesktop(t, app, profileID, slot).ID
	setCols := func(desktopID string, cols int) protocol.ProfileActionResultMessage {
		t.Helper()
		id := uuid.NewString()
		return desktopRequest(app, protocol.DesktopSetNarrowestColsMessage{Cmd: protocol.CmdDesktopSetNarrowestCols, RequestID: id, DesktopID: desktopID, Cols: cols}, id)
	}
	requireCols := func(when string, desktops []protocol.Desktop, want map[string]int) {
		t.Helper()
		for id, cols := range want {
			if got := protocol.Deref(desktopNamed(t, desktops, id).NarrowestCols); got != cols {
				t.Fatalf("%s: desktop %s narrowest_cols = %d, want %d", when, id, got, cols)
			}
		}
	}
	requireCols("fresh desktops follow the home", w.App().Initial.Desktops, map[string]int{first: 0, second: 0})

	if result := setCols(second, 100); !result.Success {
		t.Fatalf("setting desktop %s to 100 cols: %s", second, protocol.Deref(result.Error))
	}
	awaitDesktop(watcher, second, func(d protocol.Desktop) bool { return protocol.Deref(d.NarrowestCols) == 100 })
	requireCols("after setting one desktop", w.App().Initial.Desktops, map[string]int{first: 0, second: 100})

	if result := setCols(first, -1); result.Success || !strings.Contains(protocol.Deref(result.Error), "-1") {
		t.Fatalf("a negative width must be refused naming it: %+v", result)
	}

	w.restart()
	app = w.App()
	requireCols("after a restart", app.Initial.Desktops, map[string]int{first: 0, second: 100})

	if result := setCols(second, 0); !result.Success {
		t.Fatalf("clearing desktop %s: %s", second, protocol.Deref(result.Error))
	}
	requireCols("after clearing it", w.App().Initial.Desktops, map[string]int{first: 0, second: 0})

	if result := setCols(second, 86); !result.Success {
		t.Fatalf("setting desktop %s to 86 cols: %s", second, protocol.Deref(result.Error))
	}
	closing := desktopNamed(t, w.App().Initial.Desktops, second)
	closeID := uuid.NewString()
	if result := desktopRequest(app, protocol.DesktopCloseMessage{Cmd: protocol.CmdDesktopClose, RequestID: closeID, DesktopID: second, ExpectedRevision: closing.Revision}, closeID); !result.Success {
		t.Fatalf("closing desktop %s: %s", second, protocol.Deref(result.Error))
	}
	again := createOrderedDesktop(t, app, profileID, slot)
	if again.ID != second || again.NarrowestCols != nil {
		t.Fatalf("a desktop made again on slot %d must start from the home's width: %s has %v", slot, again.ID, again.NarrowestCols)
	}
}
