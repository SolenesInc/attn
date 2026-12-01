package daemon_test

import (
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestThePresenceTierIsTheHighestAcrossConnectedApps(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		presenceTierIs(t, cli, "with no app connected", "away")

		background := w.App()
		presenceReport(background, protocol.SetClientPresenceMessage{Visible: true, SystemIdleSeconds: protocol.Ptr(600.0)})
		presenceTierIs(t, cli, "with only a computer left idle", "away")

		foreground := w.App()
		presenceReport(foreground, protocol.SetClientPresenceMessage{Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(3.5)})
		presenceTierIs(t, cli, "with one app showing Home", "watching")

		foreground.Close()
		synctest.Wait()
		presenceTierIs(t, cli, "after the app showing Home quit", "present")
		w.advance(86 * time.Second)
		presenceTierIs(t, cli, "just before one idle limit after the quit app's last input", "present")
		w.advance(time.Second)
		presenceTierIs(t, cli, "one idle limit after the quit app's last input", "away")
	})
}

func TestTheLatestInputOnAnyComputerKeepsYouPresent(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		presenceReport(w.App(), protocol.SetClientPresenceMessage{SystemIdleSeconds: protocol.Ptr(80.0)})
		presenceReport(w.App(), protocol.SetClientPresenceMessage{SystemIdleSeconds: protocol.Ptr(10.0)})

		w.advance(11 * time.Second)
		presenceTierIs(t, cli, "after the first computer's input lapsed", "present")
		w.advance(69 * time.Second)
		presenceTierIs(t, cli, "one idle limit after the later input", "away")
	})
}

func TestALockedScreenIsAwayAtOnce(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli, desk := w.Client(), w.App()
		home := protocol.SetClientPresenceMessage{Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)}
		presenceReport(desk, home)
		presenceTierIs(t, cli, "at an unlocked computer", "watching")

		locked := home
		locked.ScreenLocked = protocol.Ptr(true)
		presenceReport(desk, locked)
		presenceTierIs(t, cli, "right after the screen locked with input still recent", "away")

		laptop := w.App()
		presenceReport(laptop, protocol.SetClientPresenceMessage{Visible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
		presenceTierIs(t, cli, "at a second, unlocked computer while Home stays on the locked one", "present")
		laptop.Close()
		synctest.Wait()
		w.advance(90 * time.Second)

		unlocked := home
		unlocked.ScreenLocked = protocol.Ptr(false)
		presenceReport(desk, unlocked)
		presenceTierIs(t, cli, "after the screen unlocked", "watching")
	})
}

func TestAnAppThatCannotReadSystemIdleCountsByInputToAttn(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli, app := w.Client(), w.App()
		presenceReport(app, protocol.SetClientPresenceMessage{Visible: true, IdleSeconds: protocol.Ptr(30.0)})
		w.advance(59 * time.Second)
		presenceTierIs(t, cli, "one second before the idle limit of attn input", "present")
		w.advance(time.Second)
		presenceTierIs(t, cli, "at the idle limit of attn input", "away")

		presenceReport(app, protocol.SetClientPresenceMessage{Visible: true, IdleSeconds: protocol.Ptr(600.0), SystemIdleSeconds: protocol.Ptr(0.0)})
		presenceTierIs(t, cli, "when system idle is fresh and attn input is old", "present")

		w.advance(30 * time.Second)
		presenceReport(app, protocol.SetClientPresenceMessage{Visible: true, IdleSeconds: protocol.Ptr(630.0)})
		presenceTierIs(t, cli, "after a report whose system idle read failed", "present")
	})
}

func TestInputToAttnCountsWhenTheComputerReadsLongerIdle(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		presenceReport(w.App(), protocol.SetClientPresenceMessage{Visible: true, IdleSeconds: protocol.Ptr(0.0), SystemIdleSeconds: protocol.Ptr(160.0)})
		presenceTierIs(t, cli, "right after input to attn that the computer's idle clock missed", "present")
		w.advance(89 * time.Second)
		presenceTierIs(t, cli, "one second before the idle limit of attn input", "present")
		w.advance(time.Second)
		presenceTierIs(t, cli, "at the idle limit of attn input", "away")
	})
}

func TestPresenceComesFromInputNotFromWhatIsOnScreen(t *testing.T) {
	for _, tc := range []struct {
		name   string
		report protocol.SetClientPresenceMessage
		tier   string
	}{
		{"a covered window with recent input to another app", protocol.SetClientPresenceMessage{SystemIdleSeconds: protocol.Ptr(0.0)}, "present"},
		{"a covered window with Home and recent input to a popped-out tile", protocol.SetClientPresenceMessage{DashboardVisible: true, IdleSeconds: protocol.Ptr(0.0)}, "present"},
		{"a window on screen showing an agent", protocol.SetClientPresenceMessage{Visible: true, SystemIdleSeconds: protocol.Ptr(10.0)}, "present"},
		{"a window on screen showing Home", protocol.SetClientPresenceMessage{Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(10.0)}, "watching"},
		{"a window showing Home with no input seen", protocol.SetClientPresenceMessage{Visible: true, DashboardVisible: true}, "away"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inBubble(t, func(t *testing.T, w *world) {
				cli := w.Client()
				presenceReport(w.App(), tc.report)
				presenceTierIs(t, cli, "with "+tc.name, tc.tier)
			})
		})
	}
}

func TestHomeLeftOnScreenIsAwayOnceTheComputerIsIdle(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli, app := w.Client(), w.App()
		for elapsed := time.Duration(0); elapsed <= 60*time.Second; elapsed += 30 * time.Second {
			presenceReport(app, protocol.SetClientPresenceMessage{Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(elapsed.Seconds())})
			presenceTierIs(t, cli, "after "+elapsed.String()+" untouched", "watching")
			w.advance(30 * time.Second)
		}
		presenceTierIs(t, cli, "90s untouched, between heartbeats", "away")
	})
}

func TestAwayTimeCountsFromWhenPresenceLapsed(t *testing.T) {
	locked := protocol.SetClientPresenceMessage{SystemIdleSeconds: protocol.Ptr(0.0), ScreenLocked: protocol.Ptr(true)}
	for _, tc := range []struct {
		name      string
		leave     func(app *testworld.Peer)
		heartbeat *protocol.SetClientPresenceMessage
		lapse     time.Duration
	}{
		{"the app quits", func(app *testworld.Peer) { app.Close(); synctest.Wait() }, nil, 60 * time.Second},
		{"the screen locks and the app keeps reporting", func(app *testworld.Peer) { presenceReport(app, locked) }, &locked, 0},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inBubbleWithAgents(t, func(t *testing.T, w *world) {
				for _, member := range []string{"trellis", "alder"} {
					writeCrewCharter(t, w, member)
				}
				w.restart()
				app, cli := w.App(), w.Client()
				for _, member := range []string{"trellis", "alder"} {
					giveImportedMemberAHarness(t, cli, member)
				}
				for key, value := range map[string]string{"crew.away_seconds": "60", "crew.mail_start_limit": "0", "crew.heartbeat_enabled": "false", "crew.away_close_enabled": "false"} {
					setSetting(t, app, key, value)
				}
				days := make(map[string]string)
				for _, member := range []string{"trellis", "alder"} {
					day := w.bootBubbleClaude(t, string(startCrew(t, cli, member, "codex").SessionID))
					day.reply("Ready. <!-- attn:state=idle -->")
					days[member] = day.id
					applyCrew(t, cli, member)
				}
				w.advance(4 * time.Minute)
				presenceReport(app, protocol.SetClientPresenceMessage{SystemIdleSeconds: protocol.Ptr(0.0)})
				w.advance(30 * time.Second)
				tc.leave(app)
				var sinceLeave time.Duration
				wait := func(span time.Duration) {
					for span > 0 {
						step := min(span, 30*time.Second-sinceLeave%(30*time.Second))
						w.advance(step)
						sinceLeave += step
						span -= step
						if tc.heartbeat != nil && sinceLeave%(30*time.Second) == 0 {
							presenceReport(app, *tc.heartbeat)
						}
					}
				}
				wait(tc.lapse)
				presenceTierIs(t, cli, "at the lapse", "away")
				wait(59 * time.Second)
				early := crewHandoff(t, cli, days["trellis"], "The last presence is still recent.", false)
				if protocol.Deref(early.Outcome) != protocol.CrewDayCloseSuccessor || early.SuccessorError != nil {
					t.Fatalf("59 seconds after the lapse the handoff = %+v, want a successor", early)
				}
				wait(time.Second)
				ended := crewHandoff(t, cli, days["alder"], "The user has been away for a minute.", false)
				if ended.SessionID != nil || !strings.Contains(protocol.Deref(ended.SuccessorError), "crew.mail_start_limit=0") {
					t.Fatalf("60 seconds after the lapse the handoff = %+v, want the autonomous wake limit to refuse its successor", ended)
				}
			})
		})
	}
}

func presenceReport(app *testworld.Peer, report protocol.SetClientPresenceMessage) {
	app.T.Helper()
	report.Cmd = protocol.CmdSetClientPresence
	app.Send(report)
	synctest.Wait()
}

func presenceTierIs(t *testing.T, cli *client.Client, when, want string) {
	t.Helper()
	status, err := cli.ActivityStatus()
	if err != nil {
		t.Fatal(err)
	}
	if status.PresenceTier != want {
		t.Errorf("%s the presence tier is %q, want %q", when, status.PresenceTier, want)
	}
}
