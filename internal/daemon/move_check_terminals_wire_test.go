package daemon_test

import (
	"context"
	"encoding/json"
	"errors"
	"slices"
	"sync"
	"testing"

	"github.com/google/uuid"
	"golang.org/x/crypto/ssh"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/testworld"
)

func moveCheckHolds(bindings []protocol.TerminalBinding, check string, session protocol.SessionID) bool {
	return slices.ContainsFunc(bindings, func(b protocol.TerminalBinding) bool {
		return b.SessionID == session && protocol.Deref(b.MoveCheck) == check && b.AskID == nil
	})
}

func TestMoveCheckFixShellsStayVisibleAcrossProfilesAndSettleOnVanishedCheckAndRestart(t *testing.T) {
	inProcess(t, needsScriptedOutpost)
	w := newWorld(t)
	var mu sync.Mutex
	live := map[protocol.TerminalID]bool{}
	var checkErr error
	checks := []protocol.HomeMoveCheck{
		{Name: "linger", Ok: false, Detail: protocol.Ptr("linger is off"), Fix: protocol.Ptr("loginctl enable-linger me")},
		{Name: "ssh third", Ok: false, Detail: protocol.Ptr("cannot reach third"), Fix: protocol.Ptr("ssh third")},
	}
	setChecks := func(next []protocol.HomeMoveCheck, err error) {
		mu.Lock()
		defer mu.Unlock()
		checks = slices.Clone(next)
		checkErr = err
	}
	farDir := w.Path("far")
	handlers := bridge.Handlers{
		daemon.BridgeCall: func(_ *bridge.Conn, incoming ssh.NewChannel) {
			bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
				var header struct {
					Cmd        string              `json:"cmd"`
					TerminalID protocol.TerminalID `json:"terminal_id"`
					ID         protocol.TerminalID `json:"id"`
				}
				if err := json.Unmarshal(raw, &header); err != nil {
					return struct{}{}, nil
				}
				switch header.Cmd {
				case protocol.CmdTerminalShell:
					return protocol.TerminalShellResult{Home: farDir}, nil
				case protocol.CmdTerminalStart:
					mu.Lock()
					live[header.TerminalID] = true
					mu.Unlock()
					return struct{}{}, nil
				case protocol.CmdTerminalKill, protocol.CmdTerminalRemove:
					mu.Lock()
					delete(live, header.ID)
					delete(live, header.TerminalID)
					mu.Unlock()
					return struct{}{}, nil
				default:
					return struct{}{}, nil
				}
			})
		},
		daemon.BridgeCallRecovery: func(_ *bridge.Conn, incoming ssh.NewChannel) {
			bridge.Answer(incoming, func(_ context.Context, _ []byte) (any, error) {
				mu.Lock()
				defer mu.Unlock()
				type liveEntry struct {
					Info     ptybackend.SessionInfo
					HaveInfo bool
				}
				report := struct {
					Live map[protocol.TerminalID]liveEntry
				}{Live: make(map[protocol.TerminalID]liveEntry, len(live))}
				for id := range live {
					report.Live[id] = liveEntry{
						Info:     ptybackend.SessionInfo{Running: true},
						HaveInfo: true,
					}
				}
				return report, nil
			})
		},
		"home-move-check": func(_ *bridge.Conn, incoming ssh.NewChannel) {
			bridge.Answer(incoming, func(_ context.Context, _ []byte) (any, error) {
				mu.Lock()
				defer mu.Unlock()
				if checkErr != nil {
					return nil, checkErr
				}
				return struct {
					Checks []protocol.HomeMoveCheck `json:"checks"`
				}{Checks: slices.Clone(checks)}, nil
			})
		},
	}

	recovered := w.PauseEvery(pausepoint.OutpostRecoveryApplied)
	far := startFarOutpostWith(t, w, nil, handlers)
	app := w.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: outpostAddress.String()})
	host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
	}).Outposts[0].ID
	recovered.Await()
	recovered.Release()

	profileReqID := uuid.NewString()
	other := mustProfileRequest(app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: profileReqID, Name: "Other"}, profileReqID).Profile
	otherApp := w.AppOn(other.ID)

	spawnFix := func(checkName string) protocol.SessionID {
		t.Helper()
		mark := len(otherApp.Log())
		id := protocol.SessionID(w.Spawn(app, shellHarness, farDir, func(m *protocol.SpawnSessionMessage) {
			m.Host = protocol.Ptr(host)
			m.Cwd = "~"
			m.Placement = &protocol.SessionPlacement{MoveCheck: protocol.Ptr(checkName)}
		}))
		testworld.Await(app, protocol.EventTerminalBindingsUpdated, func(m protocol.TerminalBindingsUpdatedMessage) bool {
			return moveCheckHolds(m.TerminalBindings, checkName, id)
		})
		testworld.AwaitSince(otherApp, mark, protocol.EventTerminalBindingsUpdated, func(m protocol.TerminalBindingsUpdatedMessage) bool {
			return moveCheckHolds(m.TerminalBindings, checkName, id)
		})
		return id
	}

	lingerShell := spawnFix("linger")
	sshShell := spawnFix("ssh third")

	freshOther := w.AppOn(other.ID)
	if !moveCheckHolds(freshOther.Initial.TerminalBindings, "linger", lingerShell) {
		t.Fatalf("initial_state on another profile stripped MoveCheck for %s: %+v", lingerShell, freshOther.Initial.TerminalBindings)
	}

	runCheck := func(reqID string) {
		t.Helper()
		testworld.Request(app, protocol.HomeMoveMessage{
			Cmd:       protocol.CmdHomeMove,
			Machine:   host,
			Check:     protocol.Ptr(true),
			Via:       protocol.Ptr("home"),
			RequestID: protocol.Ptr(reqID),
		}, protocol.EventHomeMoveResult, func(m protocol.HomeMoveResultMessage) bool {
			return m.RequestID == reqID
		})
	}

	runCheck("check-both-fail")
	if !sessionListed(t, w.Client(), lingerShell) || !sessionListed(t, w.Client(), sshShell) {
		t.Fatalf("both move-check shells should stay open while both checks fail")
	}

	setChecks([]protocol.HomeMoveCheck{
		{Name: "linger", Ok: false, Detail: protocol.Ptr("linger is off"), Fix: protocol.Ptr("loginctl enable-linger me")},
	}, nil)
	runCheck("check-ssh-vanished")
	awaitClosed(app, string(sshShell))
	if !sessionListed(t, w.Client(), lingerShell) {
		t.Fatalf("vanished check settling closed unrelated failing check shell %s", lingerShell)
	}

	setChecks(nil, errors.New("target check unavailable"))
	runCheck("check-target-failed")
	if !sessionListed(t, w.Client(), lingerShell) {
		t.Fatalf("incomplete check settled active fix shell %s", lingerShell)
	}

	far.link.Store(int32(linkRefused))
	startup := w.PauseAt(pausepoint.DaemonStartupRecovery)
	w.stop()
	w.start()
	startup.Await()
	startup.Release()
	restartedApp := w.App()
	if !sessionListed(t, w.Client(), lingerShell) {
		t.Fatalf("expected %s to wait for outpost reconnect while outpost link is refused", lingerShell)
	}
	far.link.Store(int32(linkUp))
	restartedApp.Send(protocol.RepairOutpostMessage{Cmd: protocol.CmdRepairOutpost, ID: host})
	recovered.Await()
	recovered.Release()
	awaitClosed(restartedApp, string(lingerShell))
}
