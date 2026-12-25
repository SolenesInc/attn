package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/url"
	"os"
	"os/exec"
	"strings"
	"syscall"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtinfacts"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/machinename"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/sessionstate"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

type adapterHost struct {
	d     *Daemon
	owner string
}

func (d *Daemon) host(owner string) harness.Host { return adapterHost{d: d, owner: owner} }

func (h adapterHost) Life() harness.Life                { return &h.d.life }
func (h adapterHost) Logf(format string, args ...any)   { h.d.logf(format, args...) }
func (h adapterHost) Events() harness.Events            { return h.d.events() }
func (h adapterHost) Setting(s *setting.Setting) string { return h.d.setting(s) }
func (h adapterHost) Secret(ctx context.Context, s *setting.Setting) (string, error) {
	return h.d.secret(ctx, s)
}
func (h adapterHost) LoginEnv() []string                       { return h.d.latestLoginEnv() }
func (h adapterHost) SpawnRoutingEnv() []string                { return h.d.spawnRoutingEnv() }
func (h adapterHost) Sessions() harness.HostSessions           { return hostSessions(h) }
func (h adapterHost) Files() harness.FileConversations         { return fileConversations{h.d} }
func (h adapterHost) Terminals() harness.HostTerminals         { return hostTerminals(h) }
func (h adapterHost) Records() harness.ServerRecords           { return hostRecords(h) }
func (h adapterHost) Clock() harness.Clock                     { return hostClock(h) }
func (h adapterHost) Notifications() harness.HostNotifications { return hostNotifications(h) }
func (h adapterHost) Profiles() harness.HostProfiles           { return hostProfiles(h) }

func (h adapterHost) ApprovalRules() harness.HostApprovalRules {
	return hostApprovalRules(h)
}
func (h adapterHost) DataDir() string      { return h.d.dataRoot }
func (h adapterHost) DaemonSocket() string { return h.d.socketPath }

func (h adapterHost) InvalidateModels(id harness.ID, kind harness.Kind, profile string) {
	h.d.invalidateHarnessModelsFor(id, kind, profile, true)
}

func (h adapterHost) ListenAgentSocket(path string) (net.Listener, error) {
	return h.d.listenAgentSocket(path)
}

func (h adapterHost) Headless(task string, id harness.ID, session protocol.SessionID) (harness.OneShot, error) {
	return h.d.headless(headless.Task(task), id, session)
}

func (h adapterHost) Executable(id harness.ID, kind harness.Kind, exe harness.Executable, configured string) (string, error) {
	return h.d.machineExecutableOf(id, kind, exe, configured)
}

func (h adapterHost) RunBinary(ctx context.Context, binary string, args ...string) ([]byte, error) {
	loginEnv := h.d.loginEnv.Latest(ctx)
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	cmd := exec.CommandContext(ctx, binary, args...)
	cmd.Env = pty.MergeEnvironment(os.Environ(), loginEnv)
	var stderr strings.Builder
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		return out, fmt.Errorf("%s %s: %w: %s", binary, strings.Join(args, " "), err, strings.TrimSpace(stderr.String()))
	}
	return out, nil
}

func (h adapterHost) RegisterCron(kind string, interval time.Duration, runOnStart bool, fn func(context.Context) error) func() {
	h.d.registerHarnessCron(harnessCron{
		kind:       kind,
		interval:   interval,
		runOnStart: runOnStart,
		handler: func(ctx context.Context, _ *jobs.Job) (any, error) {
			return nil, fn(ctx)
		},
	})
	return func() {
		queue := h.d.jobQueueRef()
		if queue == nil {
			return
		}
		if _, err := queue.Enqueue(kind, jobs.EnqueueOptions{UniqueKey: jobs.CronKey, RunNow: true}); err != nil {
			h.d.logf("cron %s: enqueue: %v", kind, err)
		}
	}
}

func (h adapterHost) RegisterClientCommand(cmd string, blocksDuringRecovery bool, fn func(profile string, msg any) any) {
	recovery := servedInRecovery
	if blocksDuringRecovery {
		recovery = refusedInRecovery
	}
	onApp(h.d.registry, cmd, besideClient, recovery, func(client *wsClient, msg any) {
		if reply := fn(client.selectedProfile(), msg); reply != nil {
			h.d.sendToClient(client, reply)
		}
	})
}

func (h adapterHost) RegisterSocketCommand(cmd string, fn func(ctx context.Context, msg any) protocol.Response) {
	onSocketCall(h.d.registry, cmd, servedInRecovery, func(call socketCall, msg any) {
		_ = json.NewEncoder(call.conn).Encode(fn(call.ctx, inCallerProfile(msg, call.profile)))
	}).answer = fn
}

func inCallerProfile(msg any, profile string) any {
	if profile == "" {
		return msg
	}
	switch m := msg.(type) {
	case *protocol.CodexStatusMessage:
		if strings.TrimSpace(protocol.Deref(m.Profile)) == "" {
			copied := *m
			copied.Profile = protocol.Ptr(profile)
			return &copied
		}
	case *protocol.CodexMachinesMessage:
		if strings.TrimSpace(protocol.Deref(m.Profile)) == "" {
			copied := *m
			copied.Profile = protocol.Ptr(profile)
			return &copied
		}
	case *protocol.RestartSharedCodexMessage:
		if strings.TrimSpace(m.ProfileID) == "" {
			copied := *m
			copied.ProfileID = profile
			return &copied
		}
	}
	return msg
}

func (h adapterHost) RegisterCatalogCommand(name string, handler command.Handler) {
	if h.d.catalogCommands == nil {
		h.d.catalogCommands = make(map[string]command.Handler)
	}
	h.d.catalogCommands[name] = handler
}

func (h adapterHost) RegisterProfileSnapshot(s harness.ProfileSnapshot) func(profiles ...string) {
	h.d.profileSnapshots = append(h.d.profileSnapshots, s)
	return func(profiles ...string) {
		if len(profiles) == 0 {
			all, err := h.d.store.ListProfiles(false)
			if err != nil {
				h.d.logf("profile snapshot %s: %v", s.Snapshot, err)
				return
			}
			for _, profile := range all {
				profiles = append(profiles, profile.ID)
			}
		}
		facts := make([]bus.Event, len(profiles))
		for i, profile := range profiles {
			facts[i] = bus.Event{Name: s.Fact, Subject: profile}
		}
		h.d.publishFacts(facts)
	}
}

type hostClock adapterHost

func (c hostClock) Now() time.Time  { return c.d.clock.Now() }
func (c hostClock) Wall() time.Time { return c.d.clock.Wall() }

func (c hostClock) NewTimer(name stepclock.Name, d time.Duration) stepclock.Timer {
	return c.d.clock.NewTimer(name, d)
}

func (c hostClock) WithTimeout(ctx context.Context, name stepclock.Name, d time.Duration) (context.Context, context.CancelFunc) {
	return c.d.clock.WithTimeout(ctx, name, d)
}

func (c hostClock) AfterFunc(name stepclock.Name, d time.Duration, f func()) stepclock.Timer {
	return c.d.clock.AfterFunc(name, d, f)
}

func (h adapterHost) ServerTools(subject string) (harness.AgentTools, bool) {
	return h.offeredTools(h.d.agentToolsFor(agentCredential{kind: credentialServer, name: subject}))
}

func (h adapterHost) TerminalTools(t harness.TerminalID) (harness.AgentTools, bool) {
	return h.offeredTools(h.d.agentTools(t))
}

func (h adapterHost) ChatTools(s harness.SessionID, shows string) (harness.AgentTools, bool) {
	tools, offered := h.offeredTools(h.d.agentToolsFor(agentCredential{kind: credentialChat, name: string(s)}))
	if offered && shows != "" {
		tools.URL += "?" + url.Values{"shows": {shows}}.Encode()
	}
	return tools, offered
}

func (h adapterHost) offeredTools(tools *harness.AgentTools) (harness.AgentTools, bool) {
	if tools == nil {
		return harness.AgentTools{}, false
	}
	catalog := agentToolsCatalog()
	return harness.AgentTools{URL: tools.URL, Credential: tools.Credential, Name: catalog.Name, Description: catalog.Description, Instructions: h.d.agentInstructions()}, true
}

func (h adapterHost) PluginMCPServers() []harness.MCPServer {
	return h.d.enabledPluginMCPServers()
}

func (h adapterHost) ExecutableHealth(id harness.ID, kind harness.Kind, exe harness.Executable, offered bool) harness.Health {
	return h.d.executableHealth(id, kind, exe, offered)
}

type hostSessions adapterHost

func (h hostSessions) BeginLaunch(id harness.SessionID, owner, run, route string) {
	h.d.sessionMonitor(id).BeginLaunch(owner, run, route)
}

func (h hostSessions) RestoreRun(id harness.SessionID, run string) {
	h.d.sessionMonitor(id).RestoreRun(sessionmonitor.RunRecord{ID: run})
}

func (h hostSessions) Get(id harness.SessionID) *protocol.Session {
	session := h.d.store.Get(id)
	if session != nil {
		if b, ok := h.d.botOfSession(session.ID); ok {
			session.Bot = protocol.Ptr(b.ID)
		}
		if chat, ok := h.d.routineChatOfSession(session.ID); ok {
			session.Routine = protocol.Ptr(chat.Routine)
		}
	}
	return session
}
func (h hostSessions) List() []*protocol.Session { return h.d.store.List("") }
func (h hostSessions) Holder(profile, conversation string) harness.SessionID {
	return h.d.store.OpenSessionHolding(profile, conversation)
}
func (h hostSessions) StoredConversation(id harness.SessionID) (string, string) {
	c := h.d.store.GetSessionConversation(id)
	return c.NativeID, c.TranscriptPath
}
func (h hostSessions) ConversationOwner(session harness.SessionID, conversation string) harness.SessionID {
	return h.d.store.ConversationOwner(session, conversation)
}
func (h hostSessions) Resolve(ref, profile string) (harness.SessionID, error) {
	match, err := h.d.resolveTargetSession(ref, profile)
	if err != nil {
		return "", sessionRefusal(ref, err, command.Refuse(command.CodeSessionNotFound, "The target session was not found"))
	}
	return match.ID(), nil
}
func (h hostSessions) Lifetime(id harness.SessionID) (harness.ID, harness.Kind, harness.Lifetime) {
	agent, kind, lifetime := h.d.store.SessionLifetime(id)
	return harness.ID(agent), kind, lifetime
}
func (h hostSessions) Conversation(id harness.SessionID) string { return h.d.serverConversation(id) }
func (h hostSessions) Hidden(id harness.SessionID) bool         { return h.d.hidden(id) }
func (h hostSessions) MirrorLabel(id harness.SessionID)         { h.d.mirrorLabel(id) }
func (h hostSessions) LaunchInfo(id harness.SessionID, agent harness.ID) harness.SessionLaunchInfo {
	route, _ := h.d.intendedApprovalRoute(id)
	intent, _ := h.d.store.LaunchIntent(id)
	member, bound := h.d.crewMemberForSession(id)
	return harness.SessionLaunchInfo{
		ContextCap:    h.d.launchContextWindowCap(id, string(agent)),
		ApprovalRoute: route,
		CrewBound:     bound,
		AwarenessDirs: member.AwarenessDirs,
		Unprompted:    route == launchcontract.ApprovalRouteBypass || !intent.UnattendedLaunch.IsZero(),
	}
}
func (h hostSessions) BotNotes(ctx context.Context, id harness.SessionID, told harness.BotTold) ([]string, harness.BotTold) {
	return h.d.botNotes(ctx, id, told)
}
func (h hostSessions) BotChatShows(id harness.SessionID) string { return h.d.botChatShows(id) }

func (h hostSessions) InstructionsVersion(id harness.SessionID, shows string) int {
	return h.d.instructionsVersion(id, shows)
}

func (h hostSessions) RefuseStart(id harness.SessionID) error {
	if _, bot := h.d.botRunning(id); !bot {
		return nil
	}
	_, err := h.d.agentKey()
	return err
}

func (h hostSessions) Instructions(id harness.SessionID, agentTools bool, launchMap, shows string) (string, int) {
	launch, _, version, err := h.d.prepareLaunchContextWithVersion(id, false, agentTools, shows)
	if err != nil {
		h.d.logf("no attn instructions for session %s: %v", id, err)
		return launchMap, h.d.instructionsVersion(id, shows)
	}
	launch.AgentTools, launch.IntentMap = agentTools, launchMap
	return launch.Instructions(), version
}
func (h hostSessions) Reload(id harness.SessionID, cols, rows int) error {
	return h.d.reloadSession(id, cols, rows)
}
func (h hostSessions) LaunchUnconfirmed(id harness.SessionID, reason string) {
	h.d.resolveLaunchWatch(id, launchOutcome{unconfirmed: reason})
}
func (h hostSessions) EnsureTranscriptWatcher(id harness.SessionID, path string) {
	if monitor := h.d.sessionMonitor(id); monitor != nil {
		monitor.EnsureTranscriptWatcher(path)
	}
}
func (h hostSessions) StopHookReported(t harness.TerminalID, transcriptPath string, running []protocol.BackgroundTask, scheduled int) {
	h.d.stopHookReported(&protocol.StopMessage{ID: t, TranscriptPath: transcriptPath, BackgroundTasks: running, ScheduledWork: protocol.Ptr(scheduled)})
}
func (h hostSessions) FinishUsage(id harness.SessionID) {
	h.d.sessionMonitor(id).FinishUsage()
}
func (h hostSessions) Remote(id harness.SessionID) bool { return h.d.sessionHost(id) != "" }
func (h hostSessions) PrimaryTerminal(id harness.SessionID) harness.TerminalID {
	return h.d.primaryTerminal(id)
}
func (h hostSessions) Showing(t harness.TerminalID) (harness.SessionID, bool) { return h.d.shownIn(t) }
func (h hostSessions) ChannelUp(id harness.SessionID) bool                    { return h.d.channelReach(id).Up }

func (h hostSessions) Evidence(id harness.SessionID) (harness.SessionEvidence, bool) {
	monitor := h.d.sessionMonitor(id)
	evidence, ok := monitor.Evidence()
	if !ok {
		return harness.SessionEvidence{}, false
	}
	status := evidence.ProgramStatus
	return harness.SessionEvidence{
		TurnOpen:              evidence.TurnOpen,
		ToolOpen:              evidence.ToolOpen,
		Compacting:            evidence.Compacting,
		TurnEnded:             h.d.turnHasEnded(id),
		ObservedCompletion:    monitor.ObservedServerCompletion(),
		TerminalClaimsWorking: status != nil && status.Source == sessionstate.SourceProgramStatus && status.Claim == sessionstate.ClaimBusy,
		FollowsServer:         status != nil && status.Source == sessionstate.SourceAppServer,
	}, true
}

func (h hostSessions) TraceServerStatus(id harness.SessionID, turn harness.Turn, at time.Time) {
	status := pty.ProgramIdle
	switch turn {
	case harness.TurnRunning:
		status = pty.ProgramWorking
	case harness.TurnApproval:
		status = pty.ProgramBlockedPermission
	case harness.TurnQuestion:
		status = pty.ProgramBlockedQuestion
	}
	h.d.traceStateEvidence(id, sessionmonitor.Origin{Source: string(sessionstate.SourceAppServer), ObservedAt: at}, status)
}

type hostTerminals adapterHost

func (h hostTerminals) Live(ctx context.Context) map[harness.TerminalID]struct{} {
	return h.d.liveTerminals(ctx)
}

func (h hostTerminals) LocalLive(ctx context.Context) map[harness.TerminalID]struct{} {
	return h.d.localLiveTerminals(ctx)
}

func (h hostTerminals) Start(ctx context.Context, spec harness.TerminalSpec) error {
	loginEnv, err := h.d.launchEnv(ctx)
	if err != nil {
		return err
	}
	agent := spec.Agent
	if agent == "" {
		agent = string(spec.ID)
	}
	env := []string{"ATTN_TERMINAL_ID=", "ATTN_SESSION_ID=", "ATTN_AGENT="}
	for _, key := range harness.CallerEnvKeys(builtinfacts.CallerEnvs()...) {
		env = append(env, key+"=")
	}
	env = append(env, spec.Env...)
	return checkout.WithReady(spec.Dir, func(dir checkout.Ready) error {
		cwd, err := dir.Path()
		if err != nil {
			return err
		}
		return h.d.startAdapterTerminal(ctx, h.owner, ptybackend.SpawnOptions{
			ID: spec.ID, Agent: agent, Label: spec.Label, CWD: cwd, Cols: 80, Rows: 24,
			Executable:    spec.Executable,
			AgentArgv:     spec.Argv,
			AgentEnv:      env,
			LoginShellEnv: loginEnv,
			DaemonEnv:     h.d.spawnRoutingEnv(),
		})
	})
}

func (h hostTerminals) RequireStartable(ctx context.Context) error {
	return h.d.requireLaunchableHost(ctx)
}

func (h hostTerminals) Adopt(ctx context.Context, t harness.TerminalID) {
	h.d.adoptAdapterTerminal(ctx, h.owner, t)
}

func (h hostTerminals) Owned(t harness.TerminalID) bool {
	owner, _ := h.d.adapterTerminalOwner(t)
	return owner == h.owner
}

func (h hostTerminals) Info(ctx context.Context, t harness.TerminalID) (harness.TerminalInfo, bool, error) {
	provider, ok := h.d.ptyBackend.(ptybackend.SessionInfoProvider)
	if !ok {
		return harness.TerminalInfo{}, false, nil
	}
	info, err := provider.SessionInfo(ctx, t)
	if err != nil {
		if errors.Is(err, pty.ErrSessionNotFound) {
			return harness.TerminalInfo{}, true, os.ErrNotExist
		}
		return harness.TerminalInfo{}, true, err
	}
	out := harness.TerminalInfo{Running: info.Running, PID: info.PID, Cols: info.Cols, Rows: info.Rows}
	if paramsProvider, ok := h.d.ptyBackend.(ptybackend.SessionLaunchParamsProvider); ok {
		if params, err := paramsProvider.SessionLaunchParams(ctx, t); err == nil {
			out.Executable = params.Executable
		}
	}
	return out, true, nil
}

func (h hostTerminals) Kill(ctx context.Context, t harness.TerminalID, sig syscall.Signal) error {
	err := h.d.ptyBackend.Kill(ctx, t, sig)
	if errors.Is(err, pty.ErrSessionNotFound) {
		return os.ErrNotExist
	}
	return err
}

func (h hostTerminals) Remove(ctx context.Context, t harness.TerminalID) error {
	h.d.forgetAdapterTerminal(t)
	if err := h.d.removeTerminalRuntime(ctx, t); err != nil && !errors.Is(err, pty.ErrSessionNotFound) && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	return nil
}

func (h hostTerminals) RemoveExited(ctx context.Context, t harness.TerminalID, exited harness.Exited) error {
	return h.d.removeExitedRuntime(ctx, t, exited.Lifecycle)
}

func (h adapterHost) Machines() ([]machinename.Machine, error) {
	return h.d.machineNames()
}

func (h adapterHost) CallMachine(ctx context.Context, msg protocol.Placed) (protocol.Response, error) {
	return Call[protocol.Response](ctx, h.d.router(), msg)
}

func (h adapterHost) RunInShellTile(ctx context.Context, host, profile, desktop, label, command string) (bool, error) {
	d := h.d
	shell, err := Call[protocol.TerminalShellResult](ctx, d.router(), protocol.TerminalShellMessage{Cmd: protocol.CmdTerminalShell, Host: host})
	if err != nil {
		return false, err
	}
	if !shell.IntegrationExpected {
		return false, harness.NoShellMarksError{Shell: shell.Shell}
	}
	id := protocol.SessionID(uuid.NewString())
	spawn := &protocol.SpawnSessionMessage{Cmd: protocol.CmdSpawnSession, ID: id, ProfileID: profile, Agent: protocol.AgentShellValue, Host: d.wireHost(host), Cwd: shell.Home, Cols: 80, Rows: 24, Label: protocol.Ptr(label)}
	policy := internalSpawnPolicy{launchPlacement: &launchPlacement{desktopID: desktop, direction: layouttree.DirectionVertical}, userStarted: true}
	if rejection := d.runSpawnPipeline(spawn, policy); rejection != nil {
		return false, fmt.Errorf("open a terminal tile for %s: %w", label, rejection.reason())
	}
	terminal := d.primaryTerminal(id)
	last, err := d.typeFirstCommand(ctx, terminal, id, command, nil)
	if err != nil {
		return true, err
	}
	finished, err := Call[protocol.TerminalWaitResult](ctx, d.router(), protocol.TerminalWaitBlockMessage{
		Cmd: protocol.CmdTerminalWaitBlock, TerminalID: terminal, Until: protocol.TerminalWaitUntilPrompt, AfterBlockID: &last,
	})
	if err != nil {
		return true, fmt.Errorf("wait for %s: %w", label, err)
	}
	if protocol.Deref(finished.Exited) {
		return true, fmt.Errorf("the tile closed before %s finished", label)
	}
	if finished.Block != nil && protocol.Deref(finished.Block.ExitCode) != 0 {
		return true, harness.ShellExitError{Code: int(*finished.Block.ExitCode)}
	}
	return true, nil
}

type hostNotifications adapterHost

func (h hostNotifications) List() ([]harness.Notification, error) {
	if h.d.store == nil {
		return nil, nil
	}
	records, err := h.d.store.ListNotifications("")
	if err != nil {
		return nil, err
	}
	out := make([]harness.Notification, 0, len(records))
	for _, n := range records {
		out = append(out, harness.Notification{
			ID:         n.ID,
			Kind:       n.Kind,
			Severity:   string(n.Severity),
			Title:      n.Title,
			Body:       n.Body,
			Trigger:    n.Trigger,
			Impact:     n.Impact,
			SourceKind: n.SourceKind,
			SourceID:   n.SourceID,
		})
	}
	return out, nil
}

func (h hostNotifications) Ensure(n harness.Notification) error {
	if h.d.store == nil {
		return nil
	}
	actions := make([]store.NotificationAction, 0, len(n.Actions))
	for _, a := range n.Actions {
		actions = append(actions, store.NotificationAction{Kind: a.Kind, Label: a.Label})
	}
	_, created, err := h.d.store.EnsureNotification(store.NotificationRecord{
		ID:         n.ID,
		Kind:       n.Kind,
		Severity:   store.NotificationSeverity(n.Severity),
		Title:      n.Title,
		Body:       n.Body,
		Trigger:    n.Trigger,
		Impact:     n.Impact,
		Actions:    actions,
		SourceKind: n.SourceKind,
		SourceID:   n.SourceID,
	}, h.d.clock.Wall(), FactNotificationCreated)
	if err != nil {
		return err
	}
	if created {
		h.d.announceCommitted()
	}
	return nil
}

func (h hostNotifications) Resolve(id string) error {
	if h.d.store == nil {
		return nil
	}
	resolved, err := h.d.store.ResolveNotification(id, h.d.clock.Wall(), FactNotificationRead)
	if err != nil {
		return err
	}
	if resolved {
		h.d.announceCommitted()
	}
	return nil
}

type hostApprovalRules adapterHost

func (h hostApprovalRules) InScope(s harness.SessionID) ([]protocol.ApprovalRule, error) {
	profile, err := h.profileOf(s)
	if err != nil {
		return nil, err
	}
	return h.d.store.ApprovalRulesInScope(profile, s)
}

func (h hostApprovalRules) Keep(ctx context.Context, s harness.SessionID, scope protocol.ApprovalRuleScope, tool string, patterns []string) ([]protocol.ApprovalRule, error) {
	kept, err := Call[protocol.ApprovalRulesKeepResult](ctx, h.d.router(), protocol.ApprovalRulesKeepMessage{Cmd: protocol.CmdApprovalRulesKeep, SessionID: s, Scope: scope, Tool: tool, Patterns: patterns})
	return kept.Rules, err
}

func (h hostApprovalRules) profileOf(s harness.SessionID) (string, error) {
	session := h.d.store.Get(s)
	if session == nil {
		return "", fmt.Errorf("session %s is not open", s)
	}
	return session.ProfileID, nil
}

type hostProfiles adapterHost

func (h hostProfiles) List() ([]string, error) {
	all, err := h.d.store.ListProfiles(false)
	if err != nil {
		return nil, err
	}
	ids := make([]string, 0, len(all))
	for _, p := range all {
		ids = append(ids, p.ID)
	}
	return ids, nil
}

func (h hostProfiles) Resolve(caller harness.SessionID, requested string) (string, string, error) {
	p, err := h.d.resolveGardenProfile(caller, requested, "")
	if err != nil {
		return "", "", err
	}
	return p.ID, p.Name, nil
}

func (d *Daemon) projectProfileSnapshot(snap harness.ProfileSnapshot) {
	if d.store == nil || d.wsHub == nil {
		return
	}
	d.projectSnapshot(snap.Snapshot, func() {
		d.wsHub.PublishPerProfile(func(profile string) (any, bool) {
			return snap.Changed(profile), true
		})
	})
}

type hostRecords adapterHost

func (h hostRecords) TerminalViews(kind string) ([]harness.TerminalView, error) {
	stored, err := h.d.store.TerminalViews(kind)
	views := make([]harness.TerminalView, 0, len(stored))
	for _, v := range stored {
		views = append(views, harness.TerminalView{Terminal: harness.TerminalID(v.TerminalID), Kind: v.Link, Profile: v.ProfileID})
	}
	return views, err
}

func (h hostRecords) SaveTerminalView(v harness.TerminalView) error {
	return h.d.store.SaveTerminalView(store.TerminalView{TerminalID: string(v.Terminal), Link: v.Kind, ProfileID: v.Profile})
}

func (h hostRecords) DeleteTerminalView(t harness.TerminalID) error {
	return h.d.store.DeleteTerminalView(string(t))
}
