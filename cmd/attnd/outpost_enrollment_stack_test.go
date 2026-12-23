package main_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func desktopsIncludeHome(desktops []protocol.Desktop) bool {
	return slices.ContainsFunc(desktops, func(d protocol.Desktop) bool {
		return d.Kind == protocol.DesktopKindHome
	})
}

func showHomeDesktop(t *testing.T, s *testworld.Stack) {
	t.Helper()
	for _, key := range []string{"surfaces_enabled", "modules_enabled"} {
		requireStdout(t, s.Attn("settings", "set", key, "true"), "true")
	}
}

func assertResetHomeDesktop(t *testing.T, app *testworld.Peer, profileID, requestID string) {
	t.Helper()
	reset := testworld.Request(app, protocol.DesktopResetHomeMessage{
		Cmd: protocol.CmdDesktopResetHome, ProfileID: profileID, RequestID: requestID,
	}, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool {
		return m.RequestID == requestID
	})
	if !reset.Success {
		t.Fatalf("reset Home desktop (%s) failed: %s", requestID, protocol.Deref(reset.Error))
	}
}

func TestLeavingAnOutpostRoutesSocketCommandsLocally(t *testing.T) {
	t.Parallel()
	for _, duringStartup := range []bool{false, true} {
		name := "running"
		if duringStartup {
			name = "during startup"
		}
		t.Run(name, func(t *testing.T) {
			home, outpost := testworld.NewStack(t), testworld.NewStack(t)
			pair := testworld.PrepareOutpostPair(t, home, outpost)
			if duringStartup {
				pair.Start()
			} else {
				outpost.Start()
				home.Start()
				showHomeDesktop(t, outpost)
				remote := outpost.App()
				pair.Connect()
				copied := remote.EventCount()
				showHomeDesktop(t, home)
				testworld.AwaitSince(remote, copied, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
					return m.Settings["surfaces_enabled"] == "true" && m.Settings["modules_enabled"] == "true"
				})
				remote.Close()
			}
			requireStdout(t, home.Attn("seed", "plant", "Home garden before leave", "-m", "Written at the home"))
			requireStdout(t, outpost.Attn("seed", "ls"), "Home garden before leave")

			mark := pair.App.EventCount()
			pair.Disconnect()
			testworld.AwaitSince(pair.App, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
				return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateLost
			})
			var loaded *testworld.Pause
			var ready func()
			var outpostApp *testworld.Peer
			var outpostProfileID string
			var outpostMark int
			if duringStartup {
				outpost.Stop()
				loaded = outpost.PauseAt(pausepoint.DaemonEnrollmentLoaded)
				ready = outpost.StartHeldBeforeReady(loaded)
			} else {
				outpost.Stop()
				outpost.Start()
				outpostApp = outpost.App()
				if desktopsIncludeHome(outpostApp.Initial.Desktops) {
					t.Fatalf("outpost listed Home desktop before leaving enrollment: %+v", outpostApp.Initial.Desktops)
				}
				outpostProfileID = protocol.Deref(outpostApp.Initial.SelectedProfileID)
				outpostMark = outpostApp.EventCount()
			}
			requireStdout(t, outpost.Attn("enrollment", "leave"), "no longer enrolled")
			if duringStartup {
				loaded.Release()
				ready()
			} else {
				testworld.AwaitSince(outpostApp, outpostMark, protocol.EventProfileArrangementChanged, func(m protocol.ProfileArrangementChangedMessage) bool {
					return m.Profile.ID == outpostProfileID && desktopsIncludeHome(m.Desktops)
				})
				assertResetHomeDesktop(t, outpostApp, outpostProfileID, "reset-home-after-outpost-leave")
			}
			requireStdout(t, outpost.Attn("seed", "plant", "Local garden after leave", "-m", "Written on the former outpost"))
			requireStdout(t, outpost.Attn("seed", "ls"), "Local garden after leave")
			requireStdout(t, outpost.Attn("crew", "list"), "Chief")
			if result := home.Attn("seed", "ls"); result.Code != 0 || strings.Contains(result.Stdout, "Local garden after leave") {
				t.Fatalf("leaving changed the home's garden: %+v", result)
			}
			if !duringStartup {
				outpostApp.Close()
				outpost.Stop()
				outpost.Start()
				requireStdout(t, outpost.Attn("seed", "ls"), "Local garden after leave")
			}
			t.Log("leave switches socket commands to the local garden")
		})
	}
}
