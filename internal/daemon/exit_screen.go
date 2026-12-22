package daemon

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

const exitScreenMaxBytes = 256 * 1024

const exitScreenSnapshotTimeout = 3 * time.Second

func (d *Daemon) sessionExit(session protocol.SessionID) *protocol.TerminalExit {
	if view, ok := d.sessionRuntimeView(session); ok {
		if exit := view.Exit.V; exit != nil {
			result := &protocol.TerminalExit{Code: exit.Code, At: string(protocol.NewTimestamp(exit.At))}
			if exit.Signal != "" {
				result.Signal = protocol.Ptr(exit.Signal)
			}
			return result
		}
		return nil
	}
	if d.store == nil {
		return nil
	}
	return d.store.GetSessionExit(session)
}

func (d *Daemon) holdExit(sessionID protocol.SessionID, info ptybackend.ExitInfo) sessionmonitor.Exit {
	exit := d.exitOf(sessionID, info)
	exit.Held = true
	if d.sessionMonitor(sessionID) != nil && d.store.Get(sessionID) != nil {
		d.reportExit(sessionID, exit)
	}
	return exit
}

func (d *Daemon) reportExit(sessionID protocol.SessionID, exit sessionmonitor.Exit) {
	if !d.sessionMonitor(sessionID).ReportExit(exit) {
		d.logf("exit view not applied: session=%s terminal=%s", sessionID, exit.Terminal)
	}
}

func (d *Daemon) exitOf(sessionID protocol.SessionID, info ptybackend.ExitInfo) sessionmonitor.Exit {
	exit := sessionmonitor.Exit{LifecycleID: info.LifecycleID, Terminal: info.ID, Code: info.ExitCode, Signal: info.Signal}
	if provider, ok := d.ptyBackend.(ptybackend.ScreenSnapshotProvider); ok {
		ctx, cancel := context.WithTimeout(context.Background(), exitScreenSnapshotTimeout)
		snapshot, err := provider.ScreenSnapshot(ctx, info.ID)
		cancel()
		switch {
		case err != nil:
			d.logf("exit screen unavailable: session=%s err=%v", sessionID, err)
		case snapshot.Screen != nil && snapshot.Screen.HasText:
			exit.Text = clampExitScreenText(snapshot.Screen.Text)
			exit.Cols = int(snapshot.Screen.Cols)
			exit.Rows = int(snapshot.Screen.Rows)
		}
	}
	exit.At = d.clock.Wall()
	return exit
}

func (d *Daemon) clearExitScreenBefore(session protocol.SessionID, before time.Time) {
	if monitor := d.sessionMonitor(session); monitor != nil {
		cleared, applied := monitor.ClearExitBefore(before)
		if !cleared || !applied {
			return
		}
	}
	if err := d.store.DeleteSessionExitScreenBefore(session, before); err != nil {
		d.logf("exit screen of the previous process not cleared: session=%s err=%v", session, err)
	}
}

func clampExitScreenText(text string) string {
	if len(text) <= exitScreenMaxBytes {
		return text
	}
	tail := text[len(text)-exitScreenMaxBytes:]
	if cut := strings.IndexByte(tail, '\n'); cut >= 0 {
		tail = tail[cut+1:]
	}
	return fmt.Sprintf("[exit screen truncated: %d bytes rendered, attn keeps the last %d]\n%s", len(text), exitScreenMaxBytes, tail)
}
