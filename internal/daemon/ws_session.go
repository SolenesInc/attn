package daemon

import (
	"context"
	"net"
	"os"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

func (d *Daemon) registerSessionCommands(commands *commandRegistry) {
	onSocketCall(commands, protocol.CmdUnregister, servedInRecovery, d.handleUnregister)
	onSocketCall(commands, protocol.CmdQuery, servedInRecovery, d.handleQuery)
	onSocketCall(commands, protocol.CmdCallerSession, servedInRecovery, d.handleCallerSession)
	onSocket(commands, protocol.CmdSetSessionPriority, servedInRecovery, func(conn net.Conn, msg *protocol.SetSessionPriorityMessage) {
		d.sendOutcome(conn, d.setSessionPriority(msg))
	})
	onSocket(commands, protocol.CmdSnoozeTurn, servedInRecovery, d.handleSnoozeTurnConn)
	onSocket(commands, protocol.CmdWakeTurn, servedInRecovery, d.handleWakeTurnConn)
	onSocket(commands, protocol.CmdRenameSession, servedInRecovery, d.handleRenameSessionConn)
	onSocket(commands, protocol.CmdSetSessionContextWindowCap, servedInRecovery, func(conn net.Conn, msg *protocol.SetSessionContextWindowCapMessage) {
		d.sendOutcome(conn, d.setSessionContextWindowCap(msg.SessionID, msg.Cap))
	})
	onSocket(commands, protocol.CmdInjectTestSession, servedInRecovery, d.handleInjectTestSession)
	onApp(commands, protocol.CmdSettleTurn, func(_ *wsClient, msg *protocol.SettleTurnMessage) way {
		return d.besideClientInOrderWhenRemote(msg.SessionID)
	}, servedInRecovery, func(client *wsClient, msg *protocol.SettleTurnMessage) {
		d.answerTurnCommand(client, msg.Cmd, "settle", msg.SessionID, msg.RequestID, d.handleSettleTurn(msg))
	})
	onApp(commands, protocol.CmdSnoozeTurn, func(_ *wsClient, msg *protocol.SnoozeTurnMessage) way {
		return d.besideClientInOrderWhenRemote(msg.SessionID)
	}, servedInRecovery, func(client *wsClient, msg *protocol.SnoozeTurnMessage) {
		d.answerTurnCommand(client, msg.Cmd, "snooze", msg.SessionID, msg.RequestID, d.handleSnoozeTurn(msg))
	})
	onApp(commands, protocol.CmdWakeTurn, func(_ *wsClient, msg *protocol.WakeTurnMessage) way {
		return d.besideClientInOrderWhenRemote(msg.SessionID)
	}, servedInRecovery, func(client *wsClient, msg *protocol.WakeTurnMessage) {
		d.answerTurnCommand(client, msg.Cmd, "unsnooze", msg.SessionID, msg.RequestID, d.handleWakeTurn(msg))
	})
	onApp(commands, protocol.CmdCancelCountdown, func(_ *wsClient, msg *protocol.CancelCountdownMessage) way {
		return d.besideClientInOrderWhenRemote(msg.SessionID)
	}, servedInRecovery, func(client *wsClient, msg *protocol.CancelCountdownMessage) {
		d.answerTurnCommand(client, msg.Cmd, "cancel countdown", msg.SessionID, msg.RequestID, d.handleCancelCountdown(msg))
	})
	onApp(commands, protocol.CmdWaitSession, func(_ *wsClient, msg *protocol.WaitSessionMessage) way {
		return besideClientInOrder(d.sessionOrder(protocol.TrimID(msg.SessionID)))
	}, refusedInRecovery, d.handleWaitSessionWS)
	onApp(commands, protocol.CmdRenameSession, func(_ *wsClient, msg *protocol.RenameSessionMessage) way {
		return d.besideClientInOrderWhenRemote(msg.SessionID)
	}, servedInRecovery, d.handleRenameSession)
	onApp(commands, protocol.CmdSessionMessagesGet, func(_ *wsClient, msg *protocol.SessionMessagesGetMessage) way {
		return d.besideClientInOrderWhenRemote(msg.SessionID)
	}, servedInRecovery, d.handleSessionMessagesGet)
	onApp(commands, protocol.CmdUnregister, func(client *wsClient, msg *protocol.UnregisterMessage) way {
		if d.sessionHost(msg.ID) == "" {
			return holdsClientThenQueues(client, msg)
		}
		return besideClientInOrder(d.primaryTerminal(msg.ID))
	}, refusedInRecovery, d.handleUnregisterWS)
	onApp(commands, protocol.CmdKillSession, func(client *wsClient, msg *protocol.KillSessionMessage) way {
		if d.sessionHost(msg.ID) == "" {
			return holdsClientThenQueues(client, msg)
		}
		return besideClientInOrder(d.primaryTerminal(msg.ID))
	}, refusedInRecovery, d.handleKillSession)
	onApp(commands, protocol.CmdReloadSession, func(client *wsClient, msg *protocol.ReloadSessionMessage) way {
		if d.sessionHost(msg.ID) == "" {
			return besideClient(client, msg)
		}
		return besideClientInOrder(d.primaryTerminal(msg.ID))
	}, refusedInRecovery, d.handleReloadSession)
	onAppCall(commands, protocol.CmdSpawnSession, besideClient, refusedInRecovery, d.handleSpawnSession)
	onApp(commands, protocol.CmdClearWarnings, holdsClient, servedInRecovery, d.handleClearWarningsWS)
	onApp(commands, protocol.CmdGetRecentLocations, holdsClient, servedInRecovery, d.handleGetRecentLocationsWS)
	onApp(commands, protocol.CmdRecentFiles, besideClient, servedInRecovery, d.handleRecentFilesWS)
	onApp(commands, protocol.CmdSetSessionPriority, holdsClient, servedInRecovery, func(client *wsClient, msg *protocol.SetSessionPriorityMessage) {
		err := d.setSessionPriority(msg)
		if !d.answerCommand(client, msg.RequestID, err) && err != nil {
			d.sendCommandError(client, protocol.CmdSetSessionPriority, err.Error())
		}
	})
	onApp(commands, protocol.CmdSetSessionContextWindowCap, holdsClientThenQueues, servedInRecovery, d.handleSetSessionContextWindowCap)
}

func (d *Daemon) answerTurnCommand(client *wsClient, cmd, change string, session protocol.SessionID, requestID *string, err error) {
	if err != nil {
		d.logf("%s rejected: %v", change, err)
	}
	if !d.answerCommand(client, requestID, err) && err != nil && d.sessionHost(session) != "" {
		d.sendCommandError(client, cmd, err.Error())
	}
}

func (d *Daemon) handleWaitSessionWS(client *wsClient, msg *protocol.WaitSessionMessage) {
	err := d.handleWaitSession(msg)
	if err != nil {
		d.logf("wait request rejected: %v", err)
	}
	if !d.answerCommand(client, msg.RequestID, err) && err != nil {
		d.sendCommandError(client, protocol.CmdWaitSession, err.Error())
	}
}

func (d *Daemon) handleClearWarningsWS(*wsClient, *protocol.ClearWarningsMessage) {
	d.logf("Clearing daemon warnings")
	d.clearWarnings()
}

func unregisterSessionClose(msg *protocol.UnregisterMessage, by who.Actor) store.SessionClose {
	closed := store.SessionClose{By: by, Reason: strings.TrimSpace(protocol.Deref(msg.CloseReason))}
	if by := protocol.TrimID(protocol.Deref(msg.ClosedBy)); by != "" && by != "user" {
		closed.By = who.Session(protocol.SessionID(by)).Actor()
	}
	return closed
}

func (d *Daemon) handleUnregisterWS(client *wsClient, msg *protocol.UnregisterMessage) {
	d.logf("Unregistering session %s via WebSocket", msg.ID)
	closing, err := d.beginSessionCloseAsUser(msg.ID, unregisterSessionClose(msg, client.caller), client)
	if err != nil {
		if !d.answerCommand(client, msg.RequestID, err) {
			d.sendCommandError(client, protocol.CmdUnregister, err.Error())
		}
		d.answerSessionClose(client, msg.ID, err)
		return
	}
	d.answerSessionClose(client, msg.ID, nil)
	d.answerCommand(client, msg.RequestID, nil)
	if done := d.finishSessionClose(msg.ID, closing); done != nil && d.sessionHost(msg.ID) != "" {
		<-done
	}
}

func (d *Daemon) answerSessionClose(client *wsClient, sessionID protocol.SessionID, refusal error) {
	answer := &protocol.SessionCloseResultMessage{
		Event:     protocol.EventSessionCloseResult,
		SessionID: sessionID,
		Accepted:  refusal == nil,
	}
	if refusal != nil {
		answer.Error = protocol.Ptr(refusal.Error())
	}
	d.sendToClient(client, answer)
}

func (d *Daemon) handleGetRecentLocationsWS(client *wsClient, msg *protocol.GetRecentLocationsMessage) {
	limit := 20
	if msg.Limit != nil {
		limit = int(*msg.Limit)
	}
	d.logf("Getting recent locations (limit=%d)", limit)
	locations := d.store.ForProfile(client.selectedProfile()).GetRecentLocations(limit, protocol.Deref(msg.HomeOnly))
	homePath, _ := os.UserHomeDir()
	d.sendToClient(client, &protocol.RecentLocationsResultMessage{
		Event:           protocol.EventRecentLocationsResult,
		RecentLocations: protocol.RecentLocationsToValues(locations),
		RequestID:       msg.RequestID,
		HomePath:        protocol.Ptr(homePath),
		Success:         true,
	})
}

func (d *Daemon) handleRecentFilesWS(client *wsClient, msg *protocol.RecentFilesMessage) {
	limit := 20
	if msg.Limit != nil && *msg.Limit > 0 {
		limit = int(*msg.Limit)
	}
	d.sendToClient(client, &protocol.RecentFilesResultMessage{
		Event:     protocol.EventRecentFilesResult,
		Files:     d.openableRecentFiles(limit, client.selectedProfile()),
		RequestID: strings.TrimSpace(protocol.Deref(msg.RequestID)),
		Success:   true,
	})
}

const recentFileStatDeadline = 500 * time.Millisecond

// All of a request's checks of one outpost share this. Each batch costs a bridge
// round trip, 35-89ms in the checkout_inspect receipts.
const outpostMissingFilesBudget = time.Second

func (d *Daemon) openableRecentFiles(limit int, selectedProfile string) []protocol.FileActivity {
	d.recentFilePruneGate <- struct{}{}
	defer func() { <-d.recentFilePruneGate }()
	ps := d.store.ForProfile(selectedProfile)
	ranked := ps.GetRecentFiles()
	byMachine := map[string][]string{}
	for _, file := range ranked {
		host := protocol.Deref(file.Host)
		byMachine[host] = append(byMachine[host], file.Path)
	}
	var mu sync.Mutex
	missing := map[store.HostPath]bool{}
	tasks := make([]func(), 0, len(byMachine))
	for host, paths := range byMachine {
		tasks = append(tasks, func() {
			forgotten := d.forgetMissingFiles(ps, host, paths, limit)
			mu.Lock()
			defer mu.Unlock()
			for _, path := range forgotten {
				missing[store.HostPath{Host: host, Path: path}] = true
			}
		})
	}
	runJoined(tasks...)
	listed := map[string]int{}
	return slices.DeleteFunc(ranked, func(file protocol.FileActivity) bool {
		key := store.HostPath{Host: protocol.Deref(file.Host), Path: file.Path}
		if missing[key] || listed[key.Host] == limit {
			return true
		}
		listed[key.Host]++
		return false
	})
}

func (d *Daemon) forgetMissingFiles(ps store.ProfileStore, host string, ranked []string, limit int) []string {
	ctx := d.life.Context()
	if host != "" {
		var cancel context.CancelFunc
		ctx, cancel = context.WithTimeout(ctx, outpostMissingFilesBudget)
		defer cancel()
	}
	var missing []string
	batch := limit
	for present := 0; present < limit && len(ranked) > 0; batch *= 2 {
		paths := ranked[:min(batch, len(ranked))]
		ranked = ranked[len(paths):]
		gone := d.findMissingFiles(ctx, host, paths)
		ps.DeleteFileActivity(d.machineFor(host).ID(), gone...)
		missing = append(missing, gone...)
		present += len(paths) - len(gone)
	}
	return missing
}

func (d *Daemon) findMissingFiles(ctx context.Context, host string, paths []string) []string {
	ask := protocol.FindMissingFilesMessage{Cmd: protocol.CmdFindMissingFiles, Paths: paths}
	if host != "" {
		ask.Host = protocol.Ptr(host)
	}
	found, err := Call[protocol.MissingFiles](ctx, d.router(), ask)
	if err != nil {
		d.logf("recent_files: %s did not check its files, listed unchecked: %v", host, err)
		return nil
	}
	return found.Missing
}

func (d *Daemon) findMissingFilesHere(_ context.Context, msg protocol.FindMissingFilesMessage) (protocol.MissingFiles, error) {
	type statAnswer struct {
		path string
		err  error
	}
	answers := make(chan statAnswer, len(msg.Paths))
	pending := make(map[string]struct{}, len(msg.Paths))
	stat := d.recentFileStat
	deadline := time.NewTimer(recentFileStatDeadline)
	defer deadline.Stop()
	for _, path := range msg.Paths {
		pending[path] = struct{}{}
		go func() {
			_, err := stat(path)
			answers <- statAnswer{path: path, err: err}
		}()
	}
	missing := []string{}
collect:
	for len(pending) > 0 {
		select {
		case answer := <-answers:
			delete(pending, answer.path)
			if answer.err != nil {
				missing = append(missing, answer.path)
			}
		case <-deadline.C:
			for path := range pending {
				d.logf("recent_files: stat %q exceeded deadline=%s; forgotten", path, recentFileStatDeadline)
				missing = append(missing, path)
			}
			break collect
		}
	}
	return protocol.MissingFiles{Missing: missing}, nil
}
