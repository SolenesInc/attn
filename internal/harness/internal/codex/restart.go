package codex

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/codexshared"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/server"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	codexRestartGrace       = 60 * time.Second
	codexServerReleaseGrace = 5 * time.Second
	codexStartCooldown      = 10 * time.Second
	codexRefusalLimit       = 4096
)

var codexServerAgentEnv = []string{"ATTN_TERMINAL_ID=", "ATTN_SESSION_ID=", "ATTN_AGENT="}

type codexStarting struct {
	terminal harness.TerminalID
	session  protocol.SessionID
}

func (s *codexServer) cooledDown() error {
	elapsed, err := s.inst.CooledDown(codexStartCooldown, time.Now())
	if err == nil {
		return nil
	}
	return fmt.Errorf("the shared Codex app-server of profile %s exited before answering %s ago, and attn starts it again %s after that: %w",
		s.profile, elapsed.Round(time.Second), codexStartCooldown, err)
}

func (s *codexServer) startFailed(err error) {
	s.inst.RecordStartFailure(time.Now(), err)
}

func (r *codexShared) forget(s *codexServer) {
	s.mu.Lock()
	gone := s.hold(nil)
	client := s.control
	s.control = nil
	s.mu.Unlock()
	s.inst.Clear(nil)
	if client != nil {
		client.Close()
	}
	r.lose(s, gone)
	r.serverGone(s.profile)
	r.versionsChanged(s.profile)
}

func (r *codexShared) stop(s *codexServer, grace time.Duration) {
	r.sup.StopProcess(s.inst, grace, func() { r.forget(s) })
}

func (r *codexShared) desiredSpec(profile string) (server.Spec, bool) {
	r.mu.Lock()
	installed := r.installed
	r.mu.Unlock()
	return server.Spec{Version: installed, ConfigHash: r.configHash(profile)}, true
}

func (r *codexShared) refusalKey(desired server.Spec) string {
	return desired.Version + "|" + desired.ConfigHash
}

func (r *codexShared) shouldRestart(inst *server.Instance, applied, desired server.Spec, restart server.RestartState) bool {
	s := r.server(inst.Profile)
	if s.client() == nil || applied.Version == "" || restart.Swapping {
		return false
	}
	versionDrift := codexReleaseVersion(desired.Version) && desired.Version != applied.Version
	configDrift := desired.ConfigHash != "" && applied.ConfigHash != "" && desired.ConfigHash != applied.ConfigHash
	return restart.Requested || versionDrift || configDrift
}

func (r *codexShared) waitingOn(s *codexServer) (blockers []protocol.SharedCodexBlocker, quiet bool) {
	s.mu.Lock()
	active := map[string]protocol.SharedCodexBlockerReason{}
	for conversation, status := range s.held {
		if blocks, reason := status.blocks(); blocks {
			active[conversation] = reason
		}
	}
	parents := make(map[string]string, len(s.parents))
	for child, parent := range s.parents {
		parents[child] = parent
	}
	s.mu.Unlock()
	quiet = true
	for conversation, reason := range active {
		quiet = false
		for range 8 {
			if session := r.holder(s.profile, conversation); session != "" {
				blockers = append(blockers, protocol.SharedCodexBlocker{SessionID: session, Reason: reason})
				break
			}
			if conversation = parents[conversation]; conversation == "" {
				break
			}
		}
	}
	for _, starting := range r.startingViews(s.profile) {
		quiet = false
		if starting.session != "" {
			blockers = append(blockers, protocol.SharedCodexBlocker{SessionID: starting.session, Reason: protocol.SharedCodexBlockerReasonStarting})
		}
	}
	slices.SortFunc(blockers, func(a, b protocol.SharedCodexBlocker) int {
		if c := strings.Compare(string(a.SessionID), string(b.SessionID)); c != 0 {
			return c
		}
		return slices.Index(blockerReasonsByUrgency, a.Reason) - slices.Index(blockerReasonsByUrgency, b.Reason)
	})
	return slices.CompactFunc(blockers, func(a, b protocol.SharedCodexBlocker) bool { return a.SessionID == b.SessionID }), quiet
}

var blockerReasonsByUrgency = []protocol.SharedCodexBlockerReason{
	protocol.SharedCodexBlockerReasonQuestion,
	protocol.SharedCodexBlockerReasonApproval,
	protocol.SharedCodexBlockerReasonStarting,
	protocol.SharedCodexBlockerReasonTurn,
}

func (r *codexShared) blockersChanged(s *codexServer) {
	restart := s.inst.Restart()
	shown := restart.Swapping || restart.Requested || r.sup.DriftPending(s.profile)
	if shown {
		r.versionsChanged(s.profile)
	}
	r.sup.ReconcileWhenQuiet(s.profile)
}

func (r *codexShared) viewsChanged(profile string) {
	r.mu.Lock()
	s := r.servers[profile]
	r.mu.Unlock()
	if s != nil {
		s.events.run(r.host, func() { r.blockersChanged(s) })
	}
}

func (r *codexShared) swapServer(inst *server.Instance, desired server.Spec, now bool) error {
	s := r.server(inst.Profile)
	binary, err := r.binary("")
	if err == nil {
		err = r.terminals.RequireStartable(r.host.Life().Context())
	}
	var version string
	if err == nil {
		version, err = r.preflight(s, binary)
	}
	if err == nil && codexReleaseVersion(desired.Version) && version != desired.Version {
		err = fmt.Errorf("it starts as Codex %s, not the installed %s", version, desired.Version)
	}
	if err != nil {
		r.host.Logf("shared Codex: the app-server of profile %s keeps running %s: %s at %s refused to start: %v", s.profile, s.versionRunning(), desired.Version, binary, err)
		return err
	}
	starting, swapErr := r.swap(s, binary, now)
	for _, st := range starting {
		r.relaunchStarting(st)
	}
	return swapErr
}

func (s *codexServer) versionRunning() string {
	return s.inst.Applied().Version
}

func (r *codexShared) swap(s *codexServer, binary string, now bool) (relaunch []codexStarting, err error) {
	s.inst.EnsureMu.Lock()
	defer s.inst.EnsureMu.Unlock()
	client := s.client()
	if client == nil {
		r.host.Logf("shared Codex: the app-server of profile %s went away before its restart; the next connection starts the installed Codex", s.profile)
		s.inst.ClearRequested()
		return nil, nil
	}
	if blockers, quiet := r.waitingOn(s); !now && !quiet {
		r.host.Logf("shared Codex: the restart of the app-server of profile %s waits on %v", s.profile, blockers)
		return nil, nil
	}
	starting := r.startingViews(s.profile)
	r.dropViews(s.profile, starting)
	ctx := r.host.Life().Context()
	if now {
		r.interruptWaiting(ctx, s, client)
		s.inst.SetForceAt(time.Now().Add(codexRestartGrace))
		r.versionsChanged(s.profile)
	} else if busy := r.busy(ctx, s, client); busy != "" {
		r.host.Logf("shared Codex: the restart of the app-server of profile %s waits: %s", s.profile, busy)
		return nil, nil
	}
	previous := s.versionRunning()
	r.stop(s, codexRestartGrace)
	if r.host.Life().Context().Err() != nil {
		return nil, nil
	}
	err = r.startServer(ctx, s, binary)
	if err == nil {
		err = r.connect(ctx, s)
	}
	s.inst.ClearRequested()
	if err != nil {
		r.host.Logf("shared Codex: restarting the app-server of profile %s on %s: %v", s.profile, binary, err)
		s.startFailed(err)
		return starting, err
	}
	r.host.Logf("shared Codex: restarted the app-server of profile %s from %s on %s", s.profile, previous, s.versionRunning())
	return starting, nil
}

func (r *codexShared) relaunchStarting(starting codexStarting) {
	if starting.session == "" {
		return
	}
	info, supported, err := r.terminals.Info(context.Background(), starting.terminal)
	if !supported {
		return
	}
	if err == nil {
		err = r.host.Sessions().Reload(starting.session, int(info.Cols), int(info.Rows))
	}
	if err != nil {
		r.host.Logf("shared Codex: relaunching terminal %s, whose Codex showed no conversation when its app-server restarted: %v", starting.terminal, err)
		r.host.Sessions().LaunchUnconfirmed(starting.session, fmt.Sprintf("restarting shared Codex could not relaunch its terminal: %v", err))
		return
	}
	r.host.Logf("shared Codex: relaunched terminal %s, whose Codex showed no conversation when its app-server restarted", starting.terminal)
}

func (r *codexShared) startingViews(profile string) []codexStarting {
	r.mu.Lock()
	var terminals []harness.TerminalID
	for _, v := range r.views {
		if v.profile == profile && (!v.started || v.opening > 0) {
			terminals = append(terminals, v.terminal)
		}
	}
	r.mu.Unlock()
	slices.Sort(terminals)
	starting := make([]codexStarting, 0, len(terminals))
	for _, t := range terminals {
		session, _ := r.host.Sessions().Showing(t)
		starting = append(starting, codexStarting{terminal: t, session: protocol.SessionID(session)})
	}
	return starting
}

func (r *codexShared) dropViews(profile string, keep []codexStarting) {
	r.mu.Lock()
	var drops []*codexProxy
	for _, v := range r.views {
		if v.profile != profile || slices.ContainsFunc(keep, func(k codexStarting) bool { return k.terminal == v.terminal }) {
			continue
		}
		for proxy := range v.proxies {
			drops = append(drops, proxy)
		}
	}
	r.mu.Unlock()
	for _, proxy := range drops {
		proxy.drop()
	}
}

func (r *codexShared) busy(ctx context.Context, s *codexServer, client *codexshared.Client) string {
	callCtx, cancel := context.WithTimeout(ctx, codexServerCallLimit)
	defer cancel()
	raw, err := client.Call(callCtx, "thread/loaded/list", map[string]any{})
	var loaded struct {
		Data []string `json:"data"`
	}
	if err == nil {
		err = json.Unmarshal(raw, &loaded)
	}
	if err != nil {
		return "listing its conversations: " + err.Error()
	}
	for _, conversation := range loaded.Data {
		status, err := r.readStatus(callCtx, client, conversation)
		if err != nil {
			return fmt.Sprintf("reading conversation %s: %v", conversation, err)
		}
		s.mu.Lock()
		if _, held := s.held[conversation]; held {
			s.held[conversation] = status
		}
		s.mu.Unlock()
		if status.Type == "active" {
			return fmt.Sprintf("conversation %s runs a turn", conversation)
		}
	}
	return ""
}

func (r *codexShared) readStatus(ctx context.Context, client *codexshared.Client, conversation string) (codexThreadStatus, error) {
	raw, err := client.Call(ctx, "thread/read", map[string]any{"threadId": conversation})
	var read struct {
		Thread struct {
			Status codexThreadStatus `json:"status"`
		} `json:"thread"`
	}
	if err == nil {
		err = json.Unmarshal(raw, &read)
	}
	return read.Thread.Status, err
}

func (r *codexShared) interruptWaiting(ctx context.Context, s *codexServer, client *codexshared.Client) {
	s.mu.Lock()
	var waiting []string
	for conversation, status := range s.held {
		if blocks, reason := status.blocks(); blocks && reason != protocol.SharedCodexBlockerReasonTurn {
			waiting = append(waiting, conversation)
		}
	}
	s.mu.Unlock()
	for _, conversation := range waiting {
		callCtx, cancel := context.WithTimeout(ctx, codexServerCallLimit)
		raw, err := client.Call(callCtx, "thread/turns/list", map[string]any{"threadId": conversation, "limit": 1, "sortDirection": "desc"})
		var turns struct {
			Data []struct {
				ID     string `json:"id"`
				Status string `json:"status"`
			} `json:"data"`
		}
		if err == nil {
			err = json.Unmarshal(raw, &turns)
		}
		if err == nil && len(turns.Data) > 0 && turns.Data[0].Status == "inProgress" {
			_, err = client.Call(callCtx, "turn/interrupt", map[string]any{"threadId": conversation, "turnId": turns.Data[0].ID})
		}
		cancel()
		if err != nil {
			r.host.Logf("shared Codex: stopping the turn of conversation %s, which waits on an answer nobody can give during the restart: %v", conversation, err)
		}
	}
}

func (st codexThreadStatus) blocks() (bool, protocol.SharedCodexBlockerReason) {
	if st.Type != "active" {
		return false, ""
	}
	switch {
	case slices.Contains(st.ActiveFlags, "waitingOnApproval"):
		return true, protocol.SharedCodexBlockerReasonApproval
	case slices.Contains(st.ActiveFlags, "waitingOnUserInput"):
		return true, protocol.SharedCodexBlockerReasonQuestion
	}
	return true, protocol.SharedCodexBlockerReasonTurn
}

func (r *codexShared) preflight(s *codexServer, binary string) (string, error) {
	if err := r.ensureDir(); err != nil {
		return "", err
	}
	socket := filepath.Join(r.dir(), server.ProfileKey(s.profile)+"-preflight.sock")
	if err := os.Remove(socket); err != nil && !errors.Is(err, os.ErrNotExist) {
		return "", err
	}
	defer os.Remove(socket)
	cmd := exec.Command(binary, r.serverArgs(s.profile, socket)...)
	cmd.Dir = r.dir()
	cmd.Env = launchenv.MergeEnvironment(launchenv.MergeEnvironment(launchenv.MergeEnvironment(os.Environ(), r.host.LoginEnv()), codexServerAgentEnv), r.host.SpawnRoutingEnv())
	refusal := &tailBuffer{limit: codexRefusalLimit}
	cmd.Stdout, cmd.Stderr = nil, refusal
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	if err := cmd.Start(); err != nil {
		return "", err
	}
	exited := make(chan error, 1)
	if !r.host.Life().Go("codexPreflightWait", func() { exited <- cmd.Wait() }) {
		_ = syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
		return "", errCodexStopping
	}
	ctx, cancel := context.WithTimeout(r.host.Life().Context(), codexServerStartLimit)
	defer cancel()
	version := ""
	for {
		attempt, cancelAttempt := context.WithTimeout(ctx, codexServerCallLimit)
		client, err := codexshared.Connect(attempt, socket, codexshared.ClientInfo{Name: codexClientName, Version: "1"}, nil)
		cancelAttempt()
		if err == nil {
			version = client.ServerVersion()
			client.Close()
			break
		}
		select {
		case waited := <-exited:
			if line := server.LastLine(refusal.String()); line != "" {
				return "", errors.New(line)
			}
			return "", fmt.Errorf("it exited before answering: %v", waited)
		case <-ctx.Done():
			_ = syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
			<-exited
			return "", fmt.Errorf("it did not answer within %s: %w", codexServerStartLimit, err)
		case <-time.After(25 * time.Millisecond):
		}
	}
	_ = syscall.Kill(cmd.Process.Pid, syscall.SIGTERM)
	select {
	case <-exited:
	case <-time.After(codexServerReleaseGrace):
		_ = syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
		<-exited
	}
	return version, nil
}

type tailBuffer struct {
	mu    sync.Mutex
	limit int
	buf   bytes.Buffer
}

func (b *tailBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.buf.Write(p)
	if over := b.buf.Len() - b.limit; over > 0 {
		b.buf.Next(over)
	}
	return len(p), nil
}

func (b *tailBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

func (h codexHarness) handleRestartSharedCodex(_ string, raw any) any {
	msg := raw.(*protocol.RestartSharedCodexMessage)
	err := h.shared.requestRestart(msg.ProfileID, msg.Now)
	result := protocol.RestartSharedCodexResultMessage{Event: protocol.EventRestartSharedCodexResult, RequestID: msg.RequestID, ProfileID: msg.ProfileID, Success: err == nil}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return result
}

func (r *codexShared) requestRestart(profile string, now bool) error {
	r.mu.Lock()
	s := r.servers[profile]
	r.mu.Unlock()
	if s == nil || s.client() == nil {
		return fmt.Errorf("no shared Codex app-server runs in profile %s; the next shared Codex terminal starts one on the installed Codex", profile)
	}
	r.refreshInstalled()
	if !r.sup.RequestRestart(profile, now) {
		return fmt.Errorf("no shared Codex app-server runs in profile %s; the next shared Codex terminal starts one on the installed Codex", profile)
	}
	return nil
}
