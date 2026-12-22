package daemon

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"strconv"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

func (d *Daemon) machineParts() map[string]machinePart {
	parts := map[string]machinePart{}
	runs(parts, false, func(ctx context.Context, msg protocol.CodexMachineMessage) (protocol.Response, error) {
		return d.socketCommands[msg.CommandName()](ctx, &msg), nil
	})
	runs(parts, false, d.applySetting)
	runs(parts, true, d.readSettings)
	runs(parts, true, d.readSecret)
	runs(parts, false, d.broutApply)
	runs(parts, true, d.broutTest)
	runs(parts, false, d.applyMonitorView)
	runs(parts, false, d.adoptServerConversationHere)
	runs(parts, false, d.receiveHomeUpdateNotice)
	runs(parts, false, d.supplyOutpostBuild)
	runs(parts, false, d.updateFromSource)
	runs(parts, false, d.terminalExited)
	d.registerMonitorParts(parts)
	runs(parts, true, d.readAttachment)
	runs(parts, false, d.receiveNotebookSyncReport)
	runs(parts, false, d.receiveForwardedAnalytics)
	runs(parts, false, d.receiveNotebookFolders)
	runs(parts, false, d.receiveNotebookSyncVerdict)
	runs(parts, false, d.watchTileDocuments)
	runs(parts, false, d.tileDocumentChanged)
	runs(parts, true, d.readTileDocument)
	runs(parts, false, d.writeTileDocument)
	runs(parts, true, d.readChatRows)
	d.registerChatParts(parts)
	d.registerChatAccountParts(parts)
	runs(parts, false, d.writeViewResponses)
	runs(parts, true, d.readViewFolder)
	runs(parts, false, d.writeViewFolder)
	runs(parts, false, d.writeViewShot)
	runs(parts, true, d.readModuleFolder)
	runs(parts, false, d.writeModuleFolder)
	runs(parts, false, d.runOwnViewCommand)
	runs(parts, true, d.readTileAsset)
	runs(parts, true, d.checkAskCommand)
	runs(parts, true, d.readAskCommandFile)
	runs(parts, true, d.readReviewFile)
	runs(parts, true, d.searchReview)
	runs(parts, false, d.editReviewFile)
	runs(parts, false, d.markReviewSent)
	runs(parts, true, d.answerCodeNav)
	runs(parts, false, d.transferSeedFileHere)
	runs(parts, true, d.seedFilePathHere)
	runs(parts, false, d.startTerminal)
	runs(parts, false, d.startChat)
	runs(parts, false, d.restartTerminal)
	runs(parts, false, d.commitAgentLaunch)
	runs(parts, false, d.readConversationReadiness)
	runs(parts, true, d.readAgentCatalog)
	runs(parts, true, d.inspectCheckoutWhole)
	runs(parts, true, d.scanRepositoriesHere)
	runs(parts, false, d.cloneRepositoryHere)
	runs(parts, true, d.vitalsHere)
	runs(parts, true, d.processesHere)
	runs(parts, false, d.signalHere)
	runs(parts, true, d.inspectReopenHere)
	runs(parts, false, d.recreateReopenHere)
	runs(parts, false, d.createWorktreeHere)
	runs(parts, false, d.createWorktreeFromBranchHere)
	runs(parts, false, d.deleteWorktreeHere)
	runs(parts, false, d.prepareWorktreeRemovalHere)
	runs(parts, false, d.worktreeRemovedHere)
	runs(parts, true, d.worktreeSeedOwnersHere)
	runs(parts, true, d.worktreeWorkHere)
	runs(parts, true, d.browseDirectoryHere)
	runs(parts, true, d.inspectPathHere)
	runs(parts, true, d.findMissingFilesHere)
	runs(parts, true, d.inspectCallerPaths)
	runs(parts, true, d.readRepoInfoHere)
	runs(parts, false, d.closeAgentMachine)
	runs(parts, true, d.readTerminalLaunch)
	runs(parts, false, d.writeTerminal)
	runs(parts, true, d.readTerminalText)
	runs(parts, true, d.waitTerminalBlock)
	runs(parts, false, d.killTerminal)
	runs(parts, false, d.removeTerminal)
	runs(parts, false, d.themeTerminals)
	runs(parts, true, d.loginShell)
	runs(parts, true, d.screenSnapshot)
	runs(parts, true, d.kittyImage)
	runs(parts, false, d.resizeTerminal)
	runs(parts, false, d.notePointerActivity)
	return parts
}

func encodeLaunch(opts ptybackend.SpawnOptions) (string, error) {
	opts.Theme, opts.LoginShellEnv, opts.DaemonEnv = pty.TerminalTheme{}, nil, nil
	launch, err := json.Marshal(opts)
	return string(launch), err
}

func (d *Daemon) decodeLaunch(launch string) (ptybackend.SpawnOptions, error) {
	var opts ptybackend.SpawnOptions
	if err := json.Unmarshal([]byte(launch), &opts); err != nil {
		return opts, fmt.Errorf("decode terminal launch: %w", err)
	}
	opts.Theme = d.currentTerminalTheme()
	return opts, nil
}

func (d *Daemon) startTerminal(ctx context.Context, msg protocol.TerminalStartMessage) (struct{}, error) {
	start := machineLaunch{launch: msg.Launch, agent: msg.Agent, hostName: msg.HostName, copy: msg.Copy}
	return struct{}{}, d.startOnMachine(ctx, msg.Session, msg.TerminalID, start)
}

func (d *Daemon) startChat(ctx context.Context, msg protocol.ChatStartMessage) (struct{}, error) {
	start := machineLaunch{launch: msg.Launch, agent: msg.Agent, hostName: msg.HostName, copy: msg.Copy}
	return struct{}{}, d.startOnMachine(ctx, msg.Session, "", start)
}

func (d *Daemon) withReadyCheckout(ctx context.Context, cwd string, use func(checkout.Ready) error) error {
	lease, err := d.checkoutCoord.acquireShared(ctx, d.sharedCheckoutKey(ctx, cwd))
	if err != nil {
		return err
	}
	defer lease.release()
	if err := d.requireFinishedCheckout(cwd); err != nil {
		return err
	}
	return checkout.WithReady(cwd, use)
}

func (d *Daemon) startOnMachine(ctx context.Context, session protocol.Session, terminal harness.TerminalID, start machineLaunch) error {
	pausepoint.At(pausepoint.TerminalStarting)
	opts, err := d.decodeLaunch(start.launch)
	if err != nil {
		return err
	}
	agent, err := decodeAgentLaunch(start.agent)
	if err != nil {
		return err
	}
	if terminal == "" {
		lease, err := d.checkoutCoord.acquireShared(ctx, d.sharedCheckoutKey(ctx, opts.CWD))
		if err != nil {
			d.abortLaunch(session.ID)
			return err
		}
		defer lease.release()
		if opts.CWD != "" {
			if err := d.requireFinishedCheckout(opts.CWD); err != nil {
				d.abortLaunch(session.ID)
				return err
			}
		}
		return d.startReadyOnMachine(ctx, session, terminal, start, opts, agent, checkout.ChatDirectory(opts.CWD))
	}
	started := false
	err = d.withReadyCheckout(ctx, opts.CWD, func(dir checkout.Ready) error {
		started = true
		return d.startReadyOnMachine(ctx, session, terminal, start, opts, agent, dir)
	})
	if !started {
		d.abortLaunch(session.ID)
	}
	return err
}

func (d *Daemon) startReadyOnMachine(ctx context.Context, session protocol.Session, terminal harness.TerminalID, start machineLaunch, opts ptybackend.SpawnOptions, agent *AgentLaunch, dir checkout.Ready) (launchErr error) {
	var err error
	if opts.CWD, err = dir.Path(); err != nil {
		return err
	}
	opts.LoginShellEnv, err = d.launchEnv(ctx)
	if err != nil {
		return err
	}
	startedAt := d.clock.Wall()
	boundBefore := false
	if terminal != "" {
		_, boundBefore = d.shownIn(terminal)
	}
	if len(start.copy) > 0 {
		home := d.homeBridge()
		if home == nil {
			return errors.New("home bridge is not connected")
		}
		launching := session.ID
		if agent != nil && agent.AddedTerminal {
			launching = ""
		}
		if err := d.applyOutpostCopyForLaunch(home.Context(), home.Peer().HomeID, start.copy, launching); err != nil {
			return err
		}
		if agent == nil || !agent.AddedTerminal {
			d.forgetMonitor(session.ID)
		}
	}
	pausepoint.At(pausepoint.TerminalCopyApplied)
	opts.HostName = protocol.Deref(start.hostName)
	if terminal != "" {
		d.expectTerminal(terminal, session.ID)
		defer func() {
			if launchErr == nil {
				return
			}
			d.terminals().unexpect(terminal)
			if len(start.copy) > 0 && !boundBefore {
				if _, _, err := d.store.RemoveTerminalTile(protocol.TerminalID(terminal)); err != nil {
					d.logf("unbind terminal %s after its launch failed: %v", terminal, err)
				}
			}
			d.kickMonitorTerminals()
		}()
	}
	if agent != nil && agent.PreviousLifetime == harness.InServer && agent.Lifetime != harness.InServer {
		defer d.life.Go("linkReleasedAfterLaunch", func() { d.released(opts.Agent, agent.Profile) })
	}
	opts.ID = terminal
	identity := gitTask{Kind: gitTaskSessionIdentity, Lane: gitInteractive}
	branchInfo, _ := d.readBranchInfo(ctx, identity, session.Directory)
	if branchInfo != nil && branchInfo.Repository != "" {
		branchInfo.Origin = d.repositoryOrigin(identity, branchInfo.Repository)
	}
	applyBranchInfo(&session, branchInfo)
	d.seedAgentMonitor(&session, opts, agent)
	if err := d.prepareMachineAgent(ctx, session.ID, dir, &opts, agent, false); err != nil {
		return err
	}
	pausepoint.At(pausepoint.AgentLaunchActivating)
	run, _, err := d.sessionMonitor(session.ID).ActivateLaunch()
	if err != nil {
		d.abortLaunch(session.ID)
		if terminal == "" && agent != nil && (agent.FreshCost || d.store.Get(session.ID) == nil) {
			d.adapterOf(opts.Agent, agent.Kind).End(d.life.Context(), harness.Ending{Session: session.ID, Profile: agent.Profile})
		}
		return err
	}
	switch {
	case terminal == "":
	case agent != nil && agent.AddedTerminal:
		err = d.startTerminalRuntime(ctx, opts)
	default:
		err = d.spawnSessionRuntime(ctx, session.ID, opts)
	}
	if err != nil {
		d.sessionMonitor(session.ID).ForgetInitialPrompt()
		if run.ID != "" {
			d.endAgentDriverRun(session.ID)
		}
		d.abortLaunch(session.ID)
		return err
	}
	d.agentStarted(session.ID, agent)
	if terminal == "" {
		d.sessionMonitor(session.ID).FinishLaunch(run.ID)
	}
	if len(start.copy) > 0 {
		d.clearExitScreenBefore(session.ID, startedAt)
	}
	return nil
}

func (d *Daemon) spawnSessionRuntime(ctx context.Context, sessionID protocol.SessionID, opts ptybackend.SpawnOptions) error {
	err := d.startTerminalRuntime(ctx, opts)
	if err == nil {
		d.sessionMonitor(sessionID).ResetInput()
	}
	return err
}

func (d *Daemon) startTerminalRuntime(ctx context.Context, opts ptybackend.SpawnOptions) error {
	opts = withLifecycleID(opts)
	opts.DaemonEnv = d.runEnv(opts.LifecycleID)
	return d.spawnTerminal(ctx, opts)
}

func (d *Daemon) restartTerminal(ctx context.Context, msg protocol.TerminalRestartMessage) (struct{}, error) {
	opts, err := d.decodeLaunch(msg.Launch)
	if err != nil {
		return struct{}{}, err
	}
	agent, err := decodeAgentLaunch(msg.Agent)
	if err != nil {
		return struct{}{}, err
	}
	started := false
	err = d.withReadyCheckout(ctx, opts.CWD, func(dir checkout.Ready) error {
		started = true
		if err := d.prepareMachineAgent(ctx, msg.SessionID, dir, &opts, agent, true); err != nil {
			return err
		}
		_, err := d.restartPreparedTerminal(ctx, msg, opts, nil)
		return err
	})
	if !started {
		return d.restartPreparedTerminal(ctx, msg, opts, err)
	}
	return struct{}{}, err
}

func (d *Daemon) restartPreparedTerminal(ctx context.Context, msg protocol.TerminalRestartMessage, opts ptybackend.SpawnOptions, unready error) (struct{}, error) {
	terminal, sessionID := msg.TerminalID, msg.SessionID
	activated := false
	defer func() {
		if !activated {
			d.abortLaunch(sessionID)
		}
	}()
	loginEnv, err := d.launchEnv(ctx)
	if err != nil {
		return struct{}{}, err
	}
	opts.LoginShellEnv = loginEnv
	opts.HostName = protocol.Deref(msg.HostName)
	if err := d.requireLaunchableHost(ctx); err != nil {
		return struct{}{}, err
	}
	d.sessionMonitor(sessionID).FenceInput()
	unlockEnds := d.replaceRuntime(sessionID, terminal)
	opts = withLifecycleID(opts)
	pausepoint.At(pausepoint.TerminalRuntimeEnding)
	if killErr := d.ptyBackend.Kill(ctx, terminal, syscall.SIGTERM); killErr != nil {
		d.logf("reload: kill returned error for %s (continuing): %v", sessionID, killErr)
	}
	if removeErr := d.ptyBackend.Remove(ctx, terminal); removeErr != nil {
		d.logf("reload: remove returned error for %s (continuing): %v", sessionID, removeErr)
	}
	d.terminalEvent(terminal, harness.Restarting{})
	d.monitors().registry.DropPendingConversations(terminal)
	d.syncMonitorConversation(sessionID)
	opts.DaemonEnv = d.runEnv(opts.LifecycleID)
	d.sessionMonitor(sessionID).HarnessStarting(opts.Agent)
	spawnErr := unready
	if spawnErr == nil {
		spawnErr = d.spawnTerminal(ctx, opts)
	}
	if spawnErr != nil {
		unlockEnds()
		d.logf("reload: respawn failed for %s: %v; finalizing as exited", sessionID, spawnErr)
		d.noteRelaunchFailed(sessionID, spawnErr)
		d.life.Go("handleFailedTerminalRestart", func() {
			d.handlePTYExit(ptybackend.ExitInfo{ID: terminal, ExitCode: 1, LifecycleID: opts.LifecycleID})
		})
		return struct{}{}, fmt.Errorf("respawn failed for %s: %w", sessionID, spawnErr)
	}
	run, previous, err := d.sessionMonitor(sessionID).ActivateLaunch()
	if err != nil {
		d.markReplaced(terminal, opts.LifecycleID)
		_ = d.ptyBackend.Kill(ctx, terminal, syscall.SIGTERM)
		_ = d.ptyBackend.Remove(ctx, terminal)
		unlockEnds()
		d.endRun(sessionID, harness.RunReloadFailed, nil, "")
		d.life.Go("handleFailedLaunchActivation", func() {
			d.handlePTYExit(ptybackend.ExitInfo{ID: terminal, ExitCode: 1, LifecycleID: opts.LifecycleID})
		})
		return struct{}{}, fmt.Errorf("activate the reloaded run for %s: %w", sessionID, err)
	}
	activated = true
	if run.ID != "" && previous.ID != "" && previous.ID != run.ID {
		d.runEnded(d.sessionAdapter(sessionID), harness.RunEnd{Session: sessionID, Terminal: d.primaryTerminal(sessionID), Owner: previous.Owner, Run: previous.ID, Reason: harness.RunReloaded})
	}
	unlockEnds()
	d.sessionMonitor(sessionID).ResetInput()
	d.sessionMonitor(sessionID).RecordReviewer(opts.ApprovalRoute.ReviewerInLoop())
	return struct{}{}, nil
}

func (d *Daemon) readTerminalLaunch(ctx context.Context, msg protocol.TerminalLaunchMessage) (protocol.TerminalLaunchResult, error) {
	var result protocol.TerminalLaunchResult
	if run, running := d.runtimeLifecycle(msg.TerminalID); running {
		result.LifecycleID = protocol.Ptr(run)
	}
	if infoProvider, ok := d.ptyBackend.(ptybackend.SessionInfoProvider); ok {
		if info, err := infoProvider.SessionInfo(ctx, msg.TerminalID); err == nil {
			if info.Cols > 0 {
				result.Cols = protocol.Ptr(int(info.Cols))
			}
			if info.Rows > 0 {
				result.Rows = protocol.Ptr(int(info.Rows))
			}
		}
	}
	provider, ok := d.ptyBackend.(ptybackend.SessionLaunchParamsProvider)
	if !ok {
		result.Unrecordable = protocol.Ptr(true)
		return result, nil
	}
	params, err := provider.SessionLaunchParams(ctx, msg.TerminalID)
	switch {
	case errors.Is(err, pty.ErrSessionNotFound) || errors.Is(err, os.ErrNotExist):
		result.Unrecorded = protocol.Ptr(fmt.Sprintf("read launch params: %v", err))
	case err != nil:
		result.ReadError = protocol.Ptr(fmt.Sprintf("read launch params: %v", err))
	case !params.Recorded:
		result.Unrecorded = protocol.Ptr("launch params not recorded (pre-reload worker)")
	default:
		encoded, err := json.Marshal(params)
		if err != nil {
			return result, fmt.Errorf("encode launch params: %w", err)
		}
		result.Params = protocol.Ptr(string(encoded))
	}
	return result, nil
}

func (d *Daemon) writeTerminal(ctx context.Context, msg protocol.TerminalWriteMessage) (struct{}, error) {
	if sessionmonitor.IsComposerKeystroke(msg.Source, []byte(msg.Data)) {
		if sessionID, shown := d.shownIn(msg.TerminalID); shown {
			d.sessionMonitor(sessionID).HoldAutoSettle()
		}
	}
	return struct{}{}, d.writeTerminalPTY(ctx, msg.TerminalID, []byte(msg.Data), msg.Source)
}

func (d *Daemon) terminalText() (ptybackend.TerminalTextProvider, error) {
	provider, ok := d.ptyBackend.(ptybackend.TerminalTextProvider)
	if !ok {
		return nil, fmt.Errorf("terminal backend does not support read_text and wait_block")
	}
	return provider, nil
}

func (d *Daemon) readTerminalText(ctx context.Context, msg protocol.TerminalReadTextMessage) (protocol.TerminalText, error) {
	provider, err := d.terminalText()
	if err != nil {
		return protocol.TerminalText{}, err
	}
	info, err := provider.ReadText(ctx, msg.TerminalID, string(msg.Mode), msg.Lines)
	if err != nil {
		return protocol.TerminalText{}, err
	}
	return protocol.TerminalText{Text: info.Text, Block: protocolTerminalBlock(info.Block), AtPrompt: info.AtPrompt, IntegrationSeen: info.IntegrationSeen, LastBlockID: strconv.FormatUint(info.LastBlockID, 10), PromptBlockID: strconv.FormatUint(info.PromptBlockID, 10), LastLineID: protocol.Ptr(int(info.LastLineID)), Prompts: protocol.Ptr(int(info.Prompts))}, nil
}

func (d *Daemon) waitTerminalBlock(ctx context.Context, msg protocol.TerminalWaitBlockMessage) (protocol.TerminalWaitResult, error) {
	provider, err := d.terminalText()
	if err != nil {
		return protocol.TerminalWaitResult{}, err
	}
	params := pty.WaitBlockParams{Until: string(msg.Until), FirstPrompt: protocol.Deref(msg.FirstPrompt), AfterLineID: uint64(protocol.Deref(msg.AfterLineID)), PastPrompts: uint64(protocol.Deref(msg.PastPrompts)), TailLines: protocol.Deref(msg.TailLines)}
	if params.AfterBlockID, err = parseBlockID("after_block_id", msg.AfterBlockID); err != nil {
		return protocol.TerminalWaitResult{}, err
	}
	if params.PastPromptBlockID, err = parseBlockID("past_prompt_block_id", msg.PastPromptBlockID); err != nil {
		return protocol.TerminalWaitResult{}, err
	}
	result, err := provider.WaitBlock(ctx, msg.TerminalID, params)
	if err != nil {
		return protocol.TerminalWaitResult{}, err
	}
	return protocol.TerminalWaitResult{Block: protocolTerminalBlock(result.Block), Line: protocolTerminalLine(result.Line), Refused: protocol.Ptr(result.Refused), Exited: protocol.Ptr(result.Exited), ExitCode: result.ExitCode}, nil
}

func protocolTerminalLine(line *pty.TextLine) *protocol.TerminalLine {
	if line == nil {
		return nil
	}
	var code *int
	if line.ExitCode != nil {
		code = protocol.Ptr(int(*line.ExitCode))
	}
	return &protocol.TerminalLine{ID: int(line.ID), ExitCode: code, DurationMs: int(line.DurationMs), Output: line.Output}
}

func parseBlockID(field string, given *string) (*uint64, error) {
	if given == nil {
		return nil, nil
	}
	id, err := strconv.ParseUint(*given, 10, 64)
	if err != nil {
		return nil, fmt.Errorf("block rule: %s must be an unsigned integer", field)
	}
	return &id, nil
}

func (d *Daemon) killTerminal(ctx context.Context, msg protocol.TerminalKillMessage) (struct{}, error) {
	terminal, stop := msg.TerminalID, protocol.Deref(msg.Stop)
	ending := protocol.Deref(msg.EndingSessionID)
	stoppedSession, _ := d.shownIn(terminal)
	driver := d.sessionMonitor(stoppedSession).RunRecord()
	if stop {
		d.markTerminalExitIntent(terminal, terminalExitStop)
	}
	if ending != "" {
		d.terminals().noteEnding(terminal, ending, time.Now())
	}
	err := d.ptyBackend.Kill(ctx, terminal, parseSignal(msg.Signal))
	if ending != "" && (errors.Is(err, pty.ErrSessionNotFound) || errors.Is(err, os.ErrNotExist)) {
		err = nil
	}
	if err != nil && stop {
		d.clearTerminalExitIntent(terminal, terminalExitStop)
	}
	if err != nil && ending != "" {
		d.terminals().takeEnding(terminal)
	}
	if errors.Is(err, pty.ErrSessionNotFound) && stop && d.sessionMonitor(stoppedSession).RetireRun(driver.ID) {
		d.runEnded(d.sessionAdapter(stoppedSession), harness.RunEnd{Session: stoppedSession, Terminal: terminal, Owner: driver.Owner, Run: driver.ID, Reason: harness.RunKilled, Signal: msg.Signal})
	}
	return struct{}{}, err
}

func (d *Daemon) removeTerminal(ctx context.Context, msg protocol.TerminalRemoveMessage) (struct{}, error) {
	d.monitors().registry.DropPendingConversations(msg.TerminalID)
	err := d.ptyBackend.Remove(ctx, msg.TerminalID)
	if errors.Is(err, pty.ErrSessionNotFound) || errors.Is(err, os.ErrNotExist) {
		err = nil
	}
	return struct{}{}, err
}

func (d *Daemon) removeExitedRuntime(ctx context.Context, terminal harness.TerminalID, lifecycleID string) error {
	err := d.ptyBackend.RemoveRuntime(ctx, terminal, lifecycleID)
	if _, running := d.runtimeLifecycle(terminal); !running {
		d.monitors().registry.DropPendingConversations(terminal)
	}
	if errors.Is(err, pty.ErrSessionNotFound) || errors.Is(err, os.ErrNotExist) {
		err = nil
	}
	return err
}

func (d *Daemon) themeTerminals(ctx context.Context, msg protocol.TerminalThemeMessage) (struct{}, error) {
	theme := pty.TerminalTheme{Foreground: msg.Foreground, Background: msg.Background, Cursor: msg.Cursor}
	copy(theme.ANSIPalette[:], msg.AnsiPalette)
	d.setCurrentTerminalTheme(theme)
	for _, terminal := range d.ptyBackend.TerminalIDs(ctx) {
		if err := d.ptyBackend.SetTheme(ctx, terminal, theme); err != nil {
			d.logf("set_terminal_theme: SetTheme failed for %s: %v", terminal, err)
		}
	}
	return struct{}{}, nil
}

func (d *Daemon) loginShell(ctx context.Context, _ protocol.TerminalShellMessage) (protocol.TerminalShellResult, error) {
	shell := pty.GetUserLoginShell()
	loginEnv := d.loginEnv.Latest(ctx)
	if err := ctx.Err(); err != nil {
		return protocol.TerminalShellResult{}, fmt.Errorf("stopped waiting for the login environment: %w", err)
	}
	env := pty.MergeEnvironment(os.Environ(), loginEnv)
	home, _ := os.UserHomeDir()
	return protocol.TerminalShellResult{Shell: shell, IntegrationExpected: pty.ShellIntegrationExpected(shell, env), Home: home}, nil
}

func (d *Daemon) screenSnapshot(ctx context.Context, msg protocol.GetScreenSnapshotMessage) (protocol.GetScreenSnapshotResultMessage, error) {
	provider, ok := d.ptyBackend.(ptybackend.ScreenSnapshotProvider)
	if !ok {
		return protocol.GetScreenSnapshotResultMessage{}, errors.New("screen snapshot not supported")
	}
	info, err := provider.ScreenSnapshot(ctx, msg.ID)
	if err != nil {
		return protocol.GetScreenSnapshotResultMessage{}, err
	}
	result := protocol.GetScreenSnapshotResultMessage{
		Event:   protocol.EventGetScreenSnapshotResult,
		ID:      msg.ID,
		Success: true,
		LastSeq: protocol.Ptr(int(info.LastSeq)),
		Cols:    protocol.Ptr(int(info.Cols)),
		Rows:    protocol.Ptr(int(info.Rows)),
		Running: protocol.Ptr(info.Running),
	}
	snapshotBytes := 0
	screenCols := 0
	screenRows := 0
	if info.Screen != nil {
		snapshotBytes = len(info.Screen.Payload)
		screenCols = int(info.Screen.Cols)
		screenRows = int(info.Screen.Rows)
		result.ScreenSnapshot = protocol.Ptr(base64.StdEncoding.EncodeToString(info.Screen.Payload))
		result.ScreenRows = protocol.Ptr(screenRows)
		result.ScreenCols = protocol.Ptr(screenCols)
	}
	d.logf(
		"PTY screen snapshot: id=%s running=%v last_seq=%d snapshot_bytes=%d screen=%dx%d have_screen=%v",
		msg.ID, info.Running, info.LastSeq, snapshotBytes,
		screenCols, screenRows, info.Screen != nil,
	)
	return result, nil
}

func (d *Daemon) kittyImage(ctx context.Context, msg protocol.GetKittyImageMessage) (pty.KittyImage, error) {
	provider, ok := d.ptyBackend.(ptybackend.KittyImageProvider)
	if !ok {
		return pty.KittyImage{}, errors.New("pty backend serves no kitty images")
	}
	return provider.KittyImage(ctx, msg.ID, uint32(msg.ImageID))
}

func (d *Daemon) resizeTerminal(ctx context.Context, msg protocol.PtyResizeMessage) (struct{}, error) {
	xpixel, ypixel := protocol.Deref(msg.Xpixel), protocol.Deref(msg.Ypixel)
	if xpixel < 0 || ypixel < 0 || xpixel > maxPTYPixelValue || ypixel > maxPTYPixelValue {
		d.logf("pty_resize: id=%s ignoring pixel geometry xpixel=%d ypixel=%d (expected 0..%d)", msg.ID, xpixel, ypixel, maxPTYPixelValue)
		xpixel, ypixel = 0, 0
	}
	if xpixel == 0 || ypixel == 0 {
		xpixel, ypixel = 0, 0
	}
	d.logf("pty_resize: id=%s cols=%d rows=%d xpixel=%d ypixel=%d", msg.ID, msg.Cols, msg.Rows, xpixel, ypixel)
	result, err := d.ptyBackend.Resize(ctx, msg.ID, uint16(msg.Cols), uint16(msg.Rows), uint16(xpixel), uint16(ypixel))
	if err != nil {
		return struct{}{}, err
	}
	if !result.StreamOrdered {
		d.publishFact(FactSessionPTYResized, string(msg.ID), ptyGeometry{
			Cols: msg.Cols, Rows: msg.Rows, XPixel: xpixel, YPixel: ypixel,
		})
	}
	return struct{}{}, nil
}

func (d *Daemon) notePointerActivity(_ context.Context, msg protocol.TerminalPointerActivityMessage) (struct{}, error) {
	sessionID, shown := d.shownIn(msg.ID)
	if shown && d.sessionMonitor(sessionID).NoteActivity() {
		d.sessionMonitor(sessionID).HoldAutoSettle()
	}
	return struct{}{}, nil
}
