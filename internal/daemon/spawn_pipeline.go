package daemon

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

type internalSpawnPolicy struct {
	command               *store.TerminalCommand
	installWorkflowSkill  bool
	requireWorkflowSkill  bool
	parentSessionID       protocol.SessionID
	launchPlacement       *launchPlacement
	unattendedLaunch      launchcontract.UnattendedLaunchSpec
	approvalRoute         launchcontract.ApprovalRoute
	preserveApprovalRoute bool
	userStarted           bool
	fromLedger            bool
	startsLaunching       bool
	onlyIfHidden          bool
	resumesLaunch         bool
	launchCtx             context.Context
	endLaunch             func()
	beforeTerminal        func() error
	start                 *checkout.Admission
	requester             *wsClient
	opener                terminalClient
	bot                   *bot.Bot
	offDesktop            bool
}

type spawnRequest struct {
	msg             *protocol.SpawnSessionMessage
	policy          internalSpawnPolicy
	agent           string
	pluginDriver    harness.PluginDriver
	hasPluginDriver bool
	isShell         bool
	initialPrompt   string
	profile         profiles.Profile
	placement       *launchPlacement
	placed          placementOutcome
	existingSession *protocol.Session
	cwd             string
	resolvedCwd     string
	spawnStartedAt  time.Time
	resumeSessionID string
	parentSessionID protocol.SessionID
	lifetime        harness.Lifetime
	terminal        harness.TerminalID
	kind            protocol.SessionKind
	addsTerminal    bool
	startsNew       bool
	launch          *spawnLaunch
	worktree        *launchWorktree
	worktreeLease   *checkoutLease
	repository      *foundRepository
	protection      foregroundCleanupProtection
	askCommand      *askCommandOpen
}

func (req *spawnRequest) releaseWorktreeLease() {
	if req == nil || req.worktreeLease == nil {
		return
	}
	req.worktreeLease.release()
	req.worktreeLease = nil
}

type spawnPlan struct {
	spawnOpts     ptybackend.SpawnOptions
	launchSession *protocol.Session
	planned       harness.Planned
	agent         *AgentLaunch
}

type spawnRejection struct {
	commandError string
	err          error
}

func (r *spawnRejection) reason() error {
	if r == nil {
		return nil
	}
	if r.err != nil {
		return r.err
	}
	if r.commandError != "" {
		return errors.New(r.commandError)
	}
	return errors.New("spawn rejected")
}

type spawnOutcome struct {
	alreadyLive bool
	err         error
}

func (plan *spawnPlan) rollback(d *Daemon, sessionID protocol.SessionID) {
	if plan.agent != nil && plan.spawnOpts.ID != "" {
		d.launchCommitted(plan.spawnOpts.ID, false, plan.agent.Profile, plan.agent.runOf(plan.spawnOpts))
	}
	if d.store.Get(sessionID) == nil {
		d.forgetMonitor(sessionID)
	}
	if plan.spawnOpts.ID != "" {
		d.terminals().unexpect(plan.spawnOpts.ID)
		d.kickMonitorTerminals()
	}
}

func (d *Daemon) validateSpawnPrelock(msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) (*spawnRequest, *spawnRejection) {
	d.takeNewChatDefault(msg)
	requestedAgent := strings.TrimSpace(strings.ToLower(msg.Agent))
	pluginDriver, hasPluginDriver := d.ensurePluginRegistry().driver(requestedAgent)
	agent := harnessID(msg.Agent)
	if agent == "" {
		return nil, &spawnRejection{err: fmt.Errorf("spawn_session names no agent: name %s", d.harnessChoices())}
	}
	startsSession := policy.fromLedger || policy.resumesLaunch || d.store.Get(msg.ID) == nil
	if hasPluginDriver {
		agent = pluginDriver.Agent
	}
	isShell := agent == protocol.AgentShellValue
	kind, err := d.spawnKind(msg, isShell)
	if err != nil {
		return nil, &spawnRejection{err: err}
	}
	if hasPluginDriver && kind != harness.Terminal {
		return nil, &spawnRejection{err: fmt.Errorf("agent %q does not run in a %s session", requestedAgent, kind)}
	}
	startsNew := startsSession && !policy.resumesLaunch && protocol.Deref(msg.ResumeSessionID) == ""
	if !hasPluginDriver && requestedAgent != "" && !isShell {
		if _, err := d.adapter(requestedAgent, kind); startsSession && d.knowsHarness(requestedAgent) && err != nil {
			return nil, &spawnRejection{err: err}
		}
		if !d.knowsHarness(requestedAgent) || startsNew && !d.offered(requestedAgent, kind) {
			return nil, &spawnRejection{err: fmt.Errorf("agent %q is not available", requestedAgent)}
		}
	}
	askCommand, err := d.prepareAskCommand(msg)
	if err != nil {
		return nil, &spawnRejection{err: err}
	}
	if host := protocol.Deref(msg.Host); host != "" {
		place, err := d.readMachine(host)
		if err != nil {
			return nil, &spawnRejection{err: err}
		}
		msg.Host = d.wireHost(place.ID())
	}
	if host := protocol.Deref(msg.Host); host != "" {
		if (policy.launchPlacement != nil && policy.launchPlacement.kind == "crew") || d.crewMemberBoundTo(msg.ID) != "" {
			return nil, &spawnRejection{err: fmt.Errorf("outpost limit: the chief and crew run only at the home, not on %s", host)}
		}
		if !d.home.Active() {
			if idle := d.home.IdleReason(); idle != "" {
				return nil, &spawnRejection{err: protocol.Refuse(protocol.RefusalWrongState, "%s", idle)}
			}
			return nil, &spawnRejection{err: fmt.Errorf("this machine is an outpost; start a terminal on %s from its home", host)}
		}
	}
	if err := checkLaunchWorktree(msg, startsSession && !policy.fromLedger); err != nil {
		return nil, &spawnRejection{err: err}
	}
	initialPrompt := protocol.Deref(msg.InitialPrompt)
	if isShell && strings.TrimSpace(initialPrompt) != "" {
		return nil, &spawnRejection{err: errors.New("shell sessions do not accept an initial prompt")}
	}
	if !isShell && (protocol.Deref(msg.Typed) != "" || protocol.Deref(msg.Command) != "") {
		return nil, &spawnRejection{err: fmt.Errorf("only shells take typed text, not %s", agent)}
	}
	if protocol.Deref(msg.Command) != "" {
		if err := d.requireCommandMarks(protocol.Deref(msg.Host)); err != nil {
			return nil, &spawnRejection{err: err}
		}
	}
	if asked := (harness.Request{InitialPrompt: strings.TrimSpace(initialPrompt) != "", Model: !isShell && strings.TrimSpace(protocol.Deref(msg.Model)) != "", Effort: !isShell && strings.TrimSpace(protocol.Deref(msg.Effort)) != ""}); asked != (harness.Request{}) {
		h, err := d.harness(agent)
		if err == nil {
			err = h.Accept(d.factsOrNone(agent, kind), asked)
		}
		if err != nil {
			return nil, &spawnRejection{err: err}
		}
	}
	if conversation := protocol.Deref(msg.ResumeSessionID); conversation != "" && hasPluginDriver && !pluginDriver.Capabilities["resume"] {
		return nil, &spawnRejection{err: fmt.Errorf("agent %q cannot pick up conversation %s: its driver does not support resume", agent, conversation)}
	}
	profile, err := d.liveLaunchProfile(msg.ProfileID)
	if err != nil {
		return nil, &spawnRejection{err: err}
	}
	if policy.onlyIfHidden && d.store.Get(msg.ID) == nil {
		return nil, &spawnRejection{err: fmt.Errorf("show session %s: %w", msg.ID, store.ErrSessionClosed)}
	}
	addsTerminal := d.addsTerminal(msg, policy)
	placement := requestedLaunchPlacement(msg.Placement)
	if !policy.offDesktop && (policy.launchPlacement != nil || placement == nil) {
		placed := false
		if !addsTerminal {
			if _, placed, err = d.store.SessionPlacement(msg.ID); err != nil {
				return nil, &spawnRejection{err: err}
			}
		}
		if !placed {
			placement = policy.launchPlacement
			if placement == nil {
				placement = &launchPlacement{direction: layouttree.DirectionVertical}
			}
		}
	}
	if placement != nil {
		placement.focus = policy.userStarted
		placement.addsTerminal = addsTerminal
	}
	switch {
	case placement != nil && msg.Placement != nil && msg.Placement.ChatSignIn != nil:
		err = checkChatSignInPlacement(placement, isShell)
	case placement != nil && placement.moveCheck != "":
		err = checkMoveCheckPlacement(placement, isShell, protocol.Deref(msg.Host))
	case placement != nil && placement.askID != "":
		err = d.checkAskPlacement(profile, placement, isShell)
	default:
		err = d.checkLaunchPlacement(profile, placement)
	}
	if err != nil {
		return nil, &spawnRejection{err: err}
	}
	return &spawnRequest{msg: msg, policy: policy, agent: agent, pluginDriver: pluginDriver, hasPluginDriver: hasPluginDriver, isShell: isShell, kind: kind, initialPrompt: initialPrompt, profile: profile, placement: placement, addsTerminal: addsTerminal, startsNew: startsNew, askCommand: askCommand}, nil
}

func (d *Daemon) spawnKind(msg *protocol.SpawnSessionMessage, isShell bool) (protocol.SessionKind, error) {
	asked := protocol.Deref(msg.Kind)
	session := d.store.Get(msg.ID)
	switch {
	case isShell && asked == protocol.SessionKindChat:
		return "", errors.New("a shell runs only in a terminal session")
	case session != nil && asked != "" && asked != session.Kind:
		return "", fmt.Errorf("session %s is a %s session; a launch cannot make it a %s session", msg.ID, session.Kind, asked)
	case session != nil:
		return session.Kind, nil
	case asked != "":
		return asked, nil
	}
	return protocol.SessionKindTerminal, nil
}

func checkLaunchWorktree(msg *protocol.SpawnSessionMessage, startsNewSession bool) error {
	worktree := msg.Worktree
	switch {
	case worktree == nil:
		return nil
	case !startsNewSession:
		return fmt.Errorf("session %s already exists; a worktree starts only a new session", msg.ID)
	case strings.TrimSpace(worktree.Branch) == "":
		return errors.New("the worktree names no branch")
	case protocol.Deref(worktree.Existing) && protocol.Deref(worktree.StartingFrom) != "":
		return errors.New("a worktree that checks out an existing branch takes no starting_from")
	case protocol.Deref(worktree.CloneURL) != "" && protocol.Deref(msg.Host) != "":
		return errors.New("clone_url clones only at the home, not on an outpost")
	}
	return nil
}

func (d *Daemon) addsTerminal(msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) bool {
	conversation := d.serverConversation(msg.ID)
	return !policy.fromLedger && d.store.Get(msg.ID) != nil && conversation != "" && protocol.Deref(msg.ResumeSessionID) == conversation
}

func (d *Daemon) checkExistingSessionMembership(req *spawnRequest) *spawnRejection {
	existing := req.existingSession
	if existing == nil {
		return nil
	}
	if existing.ProfileID != "" && existing.ProfileID != req.profile.ID {
		return &spawnRejection{err: fmt.Errorf("session %s belongs to profile %s, not %s; profile ownership cannot change", existing.ID, existing.ProfileID, req.profile.ID)}
	}
	if req.placement == nil || req.addsTerminal {
		return nil
	}
	placement, placed, err := d.store.SessionPlacement(existing.ID)
	if err != nil {
		return &spawnRejection{err: fmt.Errorf("read the placement of session %s: %w", existing.ID, err)}
	}
	if placed {
		return &spawnRejection{err: fmt.Errorf("session %s is already placed in pane %s of desktop %s", existing.ID, placement.PaneID, placement.DesktopID)}
	}
	return nil
}

func (d *Daemon) normalizeSpawnRequest(req *spawnRequest) *spawnRejection {
	req.spawnStartedAt = d.clock.Wall()
	req.existingSession = d.store.Get(req.msg.ID)
	if req.addsTerminal {
		if req.existingSession == nil {
			return &spawnRejection{err: fmt.Errorf("session %s: %w", req.msg.ID, store.ErrSessionClosed)}
		}
		closing, err := d.store.SessionCloseIntentionalChecked(req.msg.ID)
		if err != nil {
			return &spawnRejection{err: fmt.Errorf("check teardown of session %s: %w", req.msg.ID, err)}
		}
		if closing {
			return &spawnRejection{err: fmt.Errorf("session %s is closing", req.msg.ID)}
		}
	}
	if req.existingSession != nil {
		req.msg.Host = req.existingSession.Host
	}
	req.cwd = req.msg.Cwd
	if namesHome(req.cwd) && protocol.Deref(req.msg.Host) == "" {
		machine, err := Call[protocol.TerminalShellResult](context.Background(), d.router(), protocol.TerminalShellMessage{Cmd: protocol.CmdTerminalShell})
		if err != nil {
			return &spawnRejection{err: err}
		}
		req.cwd = expandHome(req.cwd, machine.Home)
	}
	if start := req.policy.start; start != nil {
		directory, err := d.admittedDirectory(*start, req.msg.ID, req.msg.Host)
		if err != nil {
			return &spawnRejection{err: fmt.Errorf("start session %s: %w", req.msg.ID, err)}
		}
		req.cwd = directory
	}
	if req.msg.Cols <= 0 || req.msg.Rows <= 0 || req.msg.Cols > maxPTYDimValue || req.msg.Rows > maxPTYDimValue {
		return &spawnRejection{err: fmt.Errorf("invalid terminal size cols=%d rows=%d (expected 1..%d)", req.msg.Cols, req.msg.Rows, maxPTYDimValue)}
	}
	req.resumeSessionID = protocol.Deref(req.msg.ResumeSessionID)
	if rejection := d.checkExistingSessionMembership(req); rejection != nil {
		return rejection
	}
	req.parentSessionID = protocol.SessionID(d.resolveSpawnParent(string(protocol.Deref(req.msg.SpawnedFrom)), req.profile, req.placement, req.isShell))
	if req.policy.parentSessionID != "" && req.isShell {
		req.parentSessionID = req.policy.parentSessionID
	}
	if req.parentSessionID == "" && req.existingSession != nil {
		req.parentSessionID = protocol.TrimID(protocol.Deref(req.existingSession.ParentSessionID))
	}
	if req.policy.resumesLaunch {
		req.existingSession = nil
	}
	return nil
}

func (d *Daemon) resolveSpawnIntent(ctx context.Context, req *spawnRequest) (*spawnPlan, *spawnRejection) {
	msg := req.msg
	var facts harness.AdapterFacts
	if !req.isShell {
		a, err := d.adapter(req.agent, req.kind)
		if err != nil {
			return nil, &spawnRejection{err: err}
		}
		facts = a.Facts()
	}
	if facts.Options.Picker && protocol.Deref(msg.ResumePicker) && req.resumeSessionID != "" {
		readiness, err := d.placedConversationReadiness(msg.ID, protocol.Deref(msg.Host), req.agent, req.kind, req.profile.ID, req.resumeSessionID, true)
		if err != nil {
			return nil, &spawnRejection{err: err}
		}
		if !readiness.Ready {
			d.logf("spawn: explicit resume target %s for session %s is not resumable; using resume picker", req.resumeSessionID, msg.ID)
			req.resumeSessionID = ""
		}
	}
	if req.existingSession != nil && !req.isShell {
		req.resumeSessionID = d.resumeTarget(req.agent, msg.ID, req.resumeSessionID)
		if err := d.heldInOtherKind(msg.ID, req.kind, req.resumeSessionID); err != nil {
			return nil, &spawnRejection{err: err}
		}
	}
	if req.existingSession != nil && !req.hasPluginDriver && !req.isShell {
		readiness, err := d.placedConversationReadiness(msg.ID, protocol.Deref(msg.Host), req.agent, req.kind, req.profile.ID, req.resumeSessionID, false)
		if err != nil {
			return nil, &spawnRejection{err: err}
		}
		if d.launchedHere(msg.ID, req.resumeSessionID) && !readiness.Known {
			d.logf("spawn: self-resume target %s has no transcript yet; fresh-spawning instead", req.resumeSessionID)
			req.resumeSessionID = ""
		}
	}
	if !req.hasPluginDriver && req.resumeSessionID != "" {
		readiness, err := d.placedConversationReadiness(msg.ID, protocol.Deref(msg.Host), req.agent, req.kind, req.profile.ID, req.resumeSessionID, true)
		if err != nil {
			return nil, &spawnRejection{err: err}
		}
		if !readiness.Ready {
			return nil, &spawnRejection{err: fmt.Errorf("conversation %s could not be prepared for resume; check the daemon log", req.resumeSessionID)}
		}
	}
	configuredExecutable := strings.TrimSpace(protocol.Deref(msg.Executable))
	plan := &spawnPlan{}
	autoApprove := facts.Options.AutoApprove && d.on(setting.AutoApproveEnabled)
	plan.spawnOpts = ptybackend.SpawnOptions{CWD: req.cwd, Agent: req.agent, Label: d.spawnShownLabel(req), Cols: uint16(msg.Cols), Rows: uint16(msg.Rows), ResumeSessionID: req.resumeSessionID, ResumePicker: protocol.Deref(msg.ResumePicker), YoloMode: protocol.Deref(msg.YoloMode), Theme: d.currentTerminalTheme(), Executable: strings.TrimSpace(configuredExecutable), AutoApprove: autoApprove, Model: strings.TrimSpace(protocol.Deref(msg.Model)), Effort: strings.TrimSpace(protocol.Deref(msg.Effort))}
	if req.policy.command != nil {
		plan.spawnOpts.AgentArgv = append([]string(nil), req.policy.command.Argv...)
	}
	if req.askCommand != nil {
		plan.spawnOpts.Shell = req.askCommand.shell
	}
	if !req.chat() {
		plan.spawnOpts.Model = cmp.Or(plan.spawnOpts.Model, d.defaultTerminalModel(req.agent))
		plan.spawnOpts.Effort = cmp.Or(plan.spawnOpts.Effort, d.defaultTerminalEffort(req.agent))
	}
	if err := ctx.Err(); err != nil {
		plan.rollback(d, msg.ID)
		return nil, &spawnRejection{err: fmt.Errorf("resolve launch model: %w", err)}
	}
	if !req.isShell {
		if err := d.harnessOf(req.agent).Accept(facts, harness.Request{Model: plan.spawnOpts.Model != "", Effort: plan.spawnOpts.Effort != "", Yolo: plan.spawnOpts.YoloMode}); err != nil {
			plan.rollback(d, msg.ID)
			return nil, &spawnRejection{err: err}
		}
	}
	if launch := req.policy.unattendedLaunch; !launch.IsZero() {
		if err := launch.Validate(); err != nil {
			plan.rollback(d, msg.ID)
			return nil, &spawnRejection{err: err}
		}
		if !strings.EqualFold(req.agent, launch.Agent) {
			plan.rollback(d, msg.ID)
			return nil, &spawnRejection{err: fmt.Errorf("unattended launch agent %q does not match spawn agent %q", launch.Agent, req.agent)}
		}
		if strings.TrimSpace(protocol.Deref(msg.Model)) != strings.TrimSpace(launch.Model) || strings.TrimSpace(protocol.Deref(msg.Effort)) != strings.TrimSpace(launch.Effort) || strings.TrimSpace(configuredExecutable) != strings.TrimSpace(launch.Executable) {
			plan.rollback(d, msg.ID)
			return nil, &spawnRejection{err: errors.New("spawn message disagrees with unattended launch contract")}
		}
		plan.spawnOpts.AutoApprove, plan.spawnOpts.Model, plan.spawnOpts.Effort, plan.spawnOpts.Executable, plan.spawnOpts.UnattendedLaunch = false, "", "", "", launch
	}
	if req.policy.preserveApprovalRoute {
		route, known, err := recordedApprovalRoute(req.policy.approvalRoute, plan.spawnOpts.YoloMode, plan.spawnOpts.UnattendedLaunch)
		if err != nil {
			plan.rollback(d, msg.ID)
			return nil, &spawnRejection{err: err}
		}
		if !known {
			route = launchcontract.ApprovalRouteUser
		}
		if err := applyApprovalRoute(&plan.spawnOpts, route); err != nil {
			plan.rollback(d, msg.ID)
			return nil, &spawnRejection{err: err}
		}
	} else {
		plan.spawnOpts.ApprovalRoute = launchcontract.ResolveApprovalRoute(plan.spawnOpts.YoloMode, plan.spawnOpts.AutoApprove, plan.spawnOpts.UnattendedLaunch)
	}
	plan.spawnOpts.ContextWindowCap = d.launchContextWindowCap(msg.ID, req.agent)
	if req.terminal == "" && !req.chat() {
		req.terminal = d.launchTerminal(req)
	}
	planned, err := d.planLaunch(req, plan)
	if err != nil {
		plan.rollback(d, msg.ID)
		return nil, &spawnRejection{err: err}
	}
	req.lifetime = planned.Lifetime
	plan.planned = planned

	return plan, nil
}

func (d *Daemon) executeSpawn(ctx context.Context, req *spawnRequest, plan *spawnPlan) *spawnOutcome {
	if req.addsTerminal {
		return d.executeAddedTerminal(ctx, req, plan)
	}
	msg := req.msg
	running, err := d.spawnAlreadyRunning(ctx, req)
	if err != nil {
		plan.rollback(d, msg.ID)
		return &spawnOutcome{err: err}
	}
	if running {
		plan.rollback(d, msg.ID)
		if req.launch.recorded && (ctx.Err() != nil || d.sessionLifecycles.launchClosing(msg.ID)) {
			err := ctx.Err()
			if err == nil {
				err = context.Canceled
			}
			return &spawnOutcome{err: err}
		}
		d.finishStartedLaunch(msg.ID)
		return &spawnOutcome{alreadyLive: true}
	}
	terminal := req.terminal
	plan.spawnOpts.ID = terminal
	plan.launchSession = d.spawnSessionRecord(req)
	session := plan.launchSession
	if err := d.addSpawnedSession(req, session); err != nil {
		plan.rollback(d, msg.ID)
		return &spawnOutcome{err: fmt.Errorf("persist session launch intent: %w", err)}
	}
	intent := launchIntentFromSpawnOptions(plan.spawnOpts)
	intent.Asks = d.launchedWithAsks(session.ID)
	intent.AgentTools = d.carriesAgentTools(req.agent, req.kind)
	d.launchVentIntent(session.ID).applyTo(&intent)
	intent.Command = req.policy.command
	if err := d.store.SetLaunchIntent(session.ID, intent); err != nil {
		plan.rollback(d, msg.ID)
		if req.discardsSessionOnFailure() {
			d.discardSpawnSession(msg.ID)
		}
		return &spawnOutcome{err: fmt.Errorf("persist terminal launch intent: %w", err)}
	}
	d.store.SetSessionLaunchedAt(session.ID, req.spawnStartedAt)
	pausepoint.At(pausepoint.SessionLinkSetting)
	previousLifetime := d.lifetime(session.ID)
	if err := d.store.SetSessionLifetime(session.ID, req.lifetime); err != nil {
		d.logf("spawn: %v", err)
	}
	d.recordLaunchConversation(session.ID, plan.planned, "spawn")
	if req.existingSession == nil && req.resumeSessionID == "" && !protocol.Deref(msg.ResumePicker) && d.activityEnabled() && d.sessionGeneratesActivity(session) {
		d.store.SetSessionActivityCursor(session.ID, activityStartCursor)
	}
	if !req.isShell {
		var err error
		plan.agent, err = d.buildAgentSpawnLaunch(req, plan)
		if err != nil {
			d.abandonSpawn(req, plan, previousLifetime)
			return &spawnOutcome{err: err}
		}
		plan.agent.PreviousLifetime = previousLifetime
	}
	start := d.startSessionTerminal
	if req.chat() {
		start = d.startSessionChat
	}
	if before := req.policy.beforeTerminal; before != nil {
		err = before()
	}
	if err == nil {
		err = start(ctx, session, terminal, plan.spawnOpts, plan.agent)
	}
	if err != nil {
		d.abandonSpawn(req, plan, previousLifetime)
		return &spawnOutcome{err: err}
	}
	pausepoint.At(pausepoint.LaunchTerminalStarted)
	if req.launch.recorded && (ctx.Err() != nil || d.sessionLifecycles.launchClosing(msg.ID)) {
		_ = d.cleanupSpawnedRuntime(req, plan)
		d.abandonSpawn(req, plan, previousLifetime)
		err := ctx.Err()
		if err == nil {
			err = context.Canceled
		}
		return &spawnOutcome{err: err}
	}
	d.endLaunch(msg.ID, busFact(FactSessionLaunchChanged, string(msg.ID)))
	if req.isShell {
		d.clearExitScreenBefore(msg.ID, req.spawnStartedAt)
	} else {
		pausepoint.At(pausepoint.AgentTerminalStarted)
	}
	return &spawnOutcome{}
}

func (d *Daemon) spawnAlreadyRunning(ctx context.Context, req *spawnRequest) (bool, error) {
	switch {
	case req.policy.fromLedger || req.chat():
		return false, nil
	case req.policy.resumesLaunch:
		return d.launchedTerminalRunning(ctx, req.msg.ID, req.terminal)
	default:
		return req.existingSession != nil && d.sessionLive(context.Background(), req.msg.ID), nil
	}
}

func (d *Daemon) abandonSpawn(req *spawnRequest, plan *spawnPlan, previousLifetime harness.Lifetime) {
	if req.discardsSessionOnFailure() {
		plan.rollback(d, req.msg.ID)
		d.discardSpawnSession(req.msg.ID)
		return
	}
	if req.lifetime != previousLifetime {
		_ = d.store.SetSessionLifetime(req.msg.ID, previousLifetime)
	}
	plan.rollback(d, req.msg.ID)
}

func (d *Daemon) makesBot(req *spawnRequest) bool {
	if req.policy.bot != nil {
		return true
	}
	_, stored := d.botOfSession(req.msg.ID)
	return stored && req.policy.resumesLaunch
}

func (d *Daemon) addSpawnedSession(req *spawnRequest, session *protocol.Session) error {
	if made := req.policy.bot; made != nil {
		return d.store.AddBotChat(session, *made, busFact(FactBotChanged, made.ID))
	}
	return d.store.AddCheckedUnlessTeardown(session, req.chosenLabel())
}

func (req *spawnRequest) chosenLabel() string {
	return protocol.Deref(req.msg.Label)
}

func (d *Daemon) spawnShownLabel(req *spawnRequest) string {
	if session := d.store.Get(req.msg.ID); session != nil {
		return session.Label
	}
	if label := req.chosenLabel(); label != "" || req.isShell {
		return label
	}
	return store.DefaultSessionLabel(req.cwd, req.msg.ID)
}

func (d *Daemon) spawnSessionRecord(req *spawnRequest) *protocol.Session {
	session := buildSpawnSessionRecord(req.msg, req.agent, req.cwd, d.spawnShownLabel(req), req.profile.ID, req.existingSession, req.policy.startsLaunching, req.isShell, !req.isShell && d.factsOrNone(req.agent, req.kind).Signals.LaunchesWorking, req.parentSessionID, nil, d.clock.Wall())
	session.Kind = req.kind
	session.Host = req.msg.Host
	if req.policy.command != nil {
		session.CommandTerminal = protocol.Ptr(true)
	}
	return session
}

func (req *spawnRequest) chat() bool { return req.kind == protocol.SessionKindChat }

func (req *spawnRequest) discardsSessionOnFailure() bool {
	return req.existingSession == nil && !req.launch.recorded
}

type machineLaunch struct {
	launch   string
	agent    *string
	hostName *string
	copy     []protocol.CopyRow
}

func (d *Daemon) machineLaunchOf(session *protocol.Session, terminal harness.TerminalID, opts ptybackend.SpawnOptions, agent *AgentLaunch) (machineLaunch, error) {
	var start machineLaunch
	var err error
	if start.launch, err = encodeLaunch(opts); err != nil {
		return start, err
	}
	if start.agent, err = encodeAgentLaunch(agent); err != nil {
		return start, err
	}
	if host := protocol.Deref(session.Host); host != "" {
		_, name, err := d.outpostConn(host)
		if err != nil {
			return start, err
		}
		start.hostName = protocol.Ptr(name)
		if start.copy, err = d.store.LaunchCopy(session.ID, protocol.TerminalID(terminal)); err != nil {
			return start, err
		}
	}
	return start, nil
}

func (d *Daemon) startSessionTerminal(ctx context.Context, session *protocol.Session, terminal harness.TerminalID, opts ptybackend.SpawnOptions, agent *AgentLaunch) error {
	start, err := d.machineLaunchOf(session, terminal, opts, agent)
	if err != nil {
		return err
	}
	d.expectTerminal(terminal, session.ID)
	msg := protocol.TerminalStartMessage{Cmd: protocol.CmdTerminalStart, Host: protocol.Deref(session.Host), HostName: start.hostName, Copy: start.copy, Session: *session, TerminalID: terminal, Launch: start.launch, Agent: start.agent}
	if _, err := Call[struct{}](ctx, d.router(), msg); err != nil {
		return err
	}
	d.terminals().noteStarted(terminal, d.clock.Wall())
	return nil
}

func (d *Daemon) startSessionChat(ctx context.Context, session *protocol.Session, _ harness.TerminalID, opts ptybackend.SpawnOptions, agent *AgentLaunch) error {
	start, err := d.machineLaunchOf(session, "", opts, agent)
	if err != nil {
		return err
	}
	msg := protocol.ChatStartMessage{Cmd: protocol.CmdChatStart, Host: protocol.Deref(session.Host), HostName: start.hostName, Copy: start.copy, Session: *session, Launch: start.launch, Agent: start.agent}
	_, err = Call[struct{}](ctx, d.router(), msg)
	return err
}

func (d *Daemon) executeAddedTerminal(ctx context.Context, req *spawnRequest, plan *spawnPlan) *spawnOutcome {
	if req.chat() {
		plan.rollback(d, req.msg.ID)
		return &spawnOutcome{err: fmt.Errorf("session %s is a chat, which has no terminal to add", req.msg.ID)}
	}
	plan.spawnOpts.ID = req.terminal
	plan.launchSession = req.existingSession
	var err error
	plan.agent, err = d.buildAgentSpawnLaunch(req, plan)
	if err == nil {
		err = d.startSessionTerminal(ctx, plan.launchSession, plan.spawnOpts.ID, plan.spawnOpts, plan.agent)
	}
	if err != nil {
		plan.rollback(d, req.msg.ID)
	}
	return &spawnOutcome{err: err}
}

func (d *Daemon) launchTerminal(req *spawnRequest) harness.TerminalID {
	if terminal, ok := d.terminals().Primary(req.msg.ID); ok && !req.addsTerminal {
		return terminal
	}
	terminal := harness.TerminalID(uuid.NewString())
	if req.placement != nil {
		req.placement.terminal = terminal
	}
	return terminal
}

func (d *Daemon) expectTerminal(terminal harness.TerminalID, session protocol.SessionID) {
	if _, shown := d.shownIn(terminal); !shown {
		d.terminals().expect(terminal, session, d.copiedSession(session))
		d.kickMonitorTerminals()
	}
}

func (d *Daemon) launchedHere(sessionID protocol.SessionID, resumeID string) bool {

	return slices.Contains(d.terminals().Of(sessionID), harness.TerminalID(resumeID))
}

func (d *Daemon) killSessionRuntime(terminal harness.TerminalID) error {
	if terminal == "" {
		return nil
	}
	return d.killTerminalRuntime(terminal, syscall.SIGTERM)
}

func (d *Daemon) removeSessionRuntime(terminal harness.TerminalID) error {
	if terminal == "" {
		return nil
	}
	return d.removeTerminalRuntime(context.Background(), terminal)
}

func (d *Daemon) stopSpawnedChat(req *spawnRequest) error {
	if !req.chat() {
		return nil
	}
	msg := protocol.AgentLaunchCloseMessage{
		Cmd:       protocol.CmdAgentLaunchClose,
		SessionID: req.msg.ID,
		Phase:     "released",
		Agent:     protocol.Ptr(req.agent),
		Kind:      protocol.Ptr(req.kind),
		Profile:   protocol.Ptr(req.profile.ID),
	}
	if host := protocol.Deref(req.msg.Host); host != "" {
		conn, _, err := d.outpostConn(host)
		if err != nil {
			return err
		}
		return terminalBridgeError(conn.Call(context.Background(), bridgeCall, msg, nil))
	}
	_, err := d.closeAgentMachine(context.Background(), msg)
	return err
}

func (d *Daemon) cleanupSpawnedRuntime(req *spawnRequest, plan *spawnPlan) error {
	if req.chat() {
		return d.stopSpawnedChat(req)
	}
	return errors.Join(d.killSessionRuntime(plan.spawnOpts.ID), d.removeSessionRuntime(plan.spawnOpts.ID))
}

func (d *Daemon) commitSpawn(req *spawnRequest, plan *spawnPlan) *spawnOutcome {
	msg, session := req.msg, plan.launchSession
	current := d.store.Get(session.ID)
	closing, _ := d.store.SessionCloseIntentionalChecked(session.ID)
	if current == nil || closing {
		cleanupErr := d.cleanupSpawnedRuntime(req, plan)
		persistErr := fmt.Errorf("spawned session %s is no longer open", session.ID)
		if cleanupErr != nil {
			persistErr = fmt.Errorf("%w; clean up spawned runtime: %v", persistErr, cleanupErr)
		}
		plan.rollback(d, msg.ID)
		return &spawnOutcome{err: persistErr}
	}
	session = current
	if req.addsTerminal {
		return d.commitAddedTerminal(req, plan, session)
	}
	switch {
	case req.launch.recorded:
		d.markSessionLive(session.ID)
		d.announceCommitted()
	case req.existingSession != nil:
		d.markSessionLive(session.ID)
		d.publishFact(FactSessionReregistered, string(session.ID), nil)
	default:
		d.markSessionLive(session.ID)
		req.placed = d.placeAnnouncing(session, req.placement, req.policy.requester, FactSessionRegistered)
		if req.placed.err != nil {
			cleanupErr := d.cleanupSpawnedRuntime(req, plan)
			plan.rollback(d, msg.ID)
			if req.discardsSessionOnFailure() {
				d.discardSpawnSession(session.ID)
			}
			return &spawnOutcome{err: errors.Join(req.placed.err, cleanupErr)}
		}
	}
	if req.existingSession != nil && plan.spawnOpts.ID != "" {
		d.publishFact(FactSessionRespawned, string(session.ID), ptyRespawn{Terminal: string(plan.spawnOpts.ID)})
		pausepoint.At(pausepoint.SessionRespawned)
	}
	d.recordRecentLocation(session.ProfileID, protocol.Deref(msg.Host), req.cwd)
	return &spawnOutcome{}
}

func (d *Daemon) recordRecentLocation(profileID, host, cwd string) {
	ps := d.store.ForProfile(profileID)
	if place := d.machineFor(host); place.IsLocal() {
		ps.UpsertRecentLocation(place.ID(), cwd, "")
		return
	}
	d.life.Go("recordRemoteRecentLocation", func() {
		folder, repoRoot := d.resolveRemoteRecentLocation(host, cwd)
		ps.UpsertRecentLocation(host, folder, repoRoot)
		pausepoint.At(pausepoint.RemoteRecentRecorded)
	})
}

func (d *Daemon) resolveRemoteRecentLocation(host, cwd string) (folder, repoRoot string) {
	inspection, err := d.inspectRemoteCheckout(context.Background(), host, cwd)
	if err != nil {
		d.logf("recent location %s on %s recorded unresolved: %v", cwd, host, err)
		return cwd, ""
	}
	if inWorktree := inspection.MainRepo != inspection.RepoRoot; inWorktree {
		return inspection.MainRepo, inspection.MainRepo
	}
	return inspection.Cwd, inspection.RepoRoot
}

func (d *Daemon) commitAddedTerminal(req *spawnRequest, plan *spawnPlan, session *protocol.Session) *spawnOutcome {
	req.placed = d.placeAnnouncing(session, req.placement, req.policy.requester, "")
	if req.placed.err != nil {
		cleanupErr := errors.Join(d.killSessionRuntime(plan.spawnOpts.ID), d.removeSessionRuntime(plan.spawnOpts.ID))
		plan.rollback(d, session.ID)
		return &spawnOutcome{err: errors.Join(req.placed.err, cleanupErr)}
	}
	d.publishFact(FactSessionReregistered, string(session.ID), nil)
	return &spawnOutcome{}
}

func (d *Daemon) runSpawnPipeline(msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) *spawnRejection {
	_, rejection := d.runSpawnPipelineReporting(msg, policy)
	return rejection
}

func (d *Daemon) awaitSpawnHarness(msg *protocol.SpawnSessionMessage) {
	if protocol.Deref(msg.Host) == "" {
		d.awaitHarness(msg.Agent)
	}
}

func (d *Daemon) runSpawnPipelineReporting(msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) (placementOutcome, *spawnRejection) {
	var placed placementOutcome
	var rejection *spawnRejection
	_ = d.worktreeMaintenance.ProtectFromAutomaticCleanup(d.life.Context(), func(protection foregroundCleanupProtection) error {
		placed, rejection = d.runSpawnPipelineProtected(protection, msg, policy)
		return nil
	})
	placed.launch.finish()
	return placed, rejection
}

func (d *Daemon) handleSpawnFailure(id protocol.SessionID, policy internalSpawnPolicy, ranSteps bool, rejection *spawnRejection, locked, launchClosing bool) {
	if rejection == nil || d.store.Get(id) == nil {
		return
	}
	if d.isSessionLaunching(id) {
		if policy.resumesLaunch && !ranSteps && !launchClosing {
			if locked {
				d.failLaunchBeforeItsStepsLocked(id, policy.userStarted, rejection.reason())
			} else {
				d.failLaunchBeforeItsSteps(id, policy.userStarted, rejection.reason())
			}
		}
		return
	}
	if !d.sessionHasLiveWorker(id) && !d.serverOwns(id) {
		d.startSessionMonitor(id)
		d.sessionMonitor(id).RecordProcessExit()
	}
	d.publishFact(FactSessionReregistered, string(id), nil)
}

func (d *Daemon) prepareSpawnPrelock(ctx context.Context, msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) (req *spawnRequest, redirectHolder protocol.SessionID, early *placementOutcome, rejection *spawnRejection) {
	repository, rejection := d.routeRepositoryStart(ctx, msg, policy)
	if rejection != nil {
		return nil, "", nil, rejection
	}
	req, rejection = d.validateSpawnPrelock(msg, policy)
	if rejection != nil {
		return nil, "", nil, rejection
	}
	if req.askCommand != nil && req.askCommand.openShell != "" {
		outcome := placementOutcome{session: msg.ID, shown: req.askCommand.openShell}
		return nil, "", &outcome, nil
	}
	req.repository = repository
	if !req.isShell {
		if err := d.heldInOtherKind(msg.ID, req.kind, protocol.Deref(msg.ResumeSessionID)); err != nil {
			return nil, "", nil, &spawnRejection{err: err}
		}
	}
	if a := d.adapterOf(harness.ID(req.agent), req.kind); !req.isShell && a.Facts().Recovery == harness.ByServer {
		ref := harness.ConversationRef{Harness: d.harnessOf(harness.ID(req.agent)).ID, Profile: req.profile.ID, Host: protocol.Deref(msg.Host), ID: protocol.Deref(msg.ResumeSessionID), Lifetime: harness.InServer}
		if err := a.Conversations().Admit(ref); err != nil {
			return nil, "", nil, &spawnRejection{err: err}
		}
	}
	if holder := d.serverHolder(req.profile.ID, protocol.Deref(msg.Host), protocol.Deref(msg.ResumeSessionID)); holder != "" && holder != msg.ID {
		return req, holder, nil, nil
	}
	return req, "", nil, nil
}

const spawnPrepareLimit = 30 * time.Second

const spawnPrepareTimer stepclock.Name = "spawn-prepare"

func (d *Daemon) runSpawnPipelineProtected(protection foregroundCleanupProtection, msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) (placed placementOutcome, rejection *spawnRejection) {
	d.awaitSpawnHarness(msg)
	ctx, cancel := d.clock.WithTimeout(protection.Context(), spawnPrepareTimer, spawnPrepareLimit)
	defer cancel()
	req, redirectHolder, early, rejection := d.prepareSpawnPrelock(ctx, msg, policy)
	if early != nil {
		return *early, nil
	}
	if rejection != nil {
		d.handleSpawnFailure(msg.ID, policy, false, rejection, false, d.sessionLifecycles.launchClosing(msg.ID))
		return placementOutcome{}, rejection
	}
	if redirectHolder != "" {
		return d.showHolderProtected(protection, redirectHolder, msg, policy)
	}
	lease := d.lockSessionLifecycle(msg.ID)
	defer lease.unlock()
	return d.runSpawnRequestLocked(ctx, protection, req)
}

func (d *Daemon) runSpawnPipelineLocked(protection foregroundCleanupProtection, msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) (placed placementOutcome, rejection *spawnRejection) {
	ctx, cancel := d.clock.WithTimeout(protection.Context(), spawnPrepareTimer, spawnPrepareLimit)
	defer cancel()
	req, early, rejection := d.prepareSpawnLocked(ctx, msg, policy)
	if early != nil {
		return *early, nil
	}
	if rejection != nil {
		d.handleSpawnFailure(msg.ID, policy, false, rejection, true, d.sessionLifecycles.launchClosing(msg.ID))
		return placementOutcome{}, rejection
	}
	return d.runSpawnRequestLocked(ctx, protection, req)
}

func (d *Daemon) prepareSpawnLocked(ctx context.Context, msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) (req *spawnRequest, early *placementOutcome, rejection *spawnRejection) {
	req, redirectHolder, early, rejection := d.prepareSpawnPrelock(ctx, msg, policy)
	if redirectHolder != "" {
		return nil, nil, &spawnRejection{err: fmt.Errorf("conversation %s is already open in session %s", protocol.Deref(msg.ResumeSessionID), redirectHolder)}
	}
	return req, early, rejection
}

func (d *Daemon) runSpawnRequestLocked(ctx context.Context, protection foregroundCleanupProtection, req *spawnRequest) (placed placementOutcome, rejection *spawnRejection) {
	msg, policy := req.msg, req.policy
	ranSteps := false
	var finishLaunch func()
	if policy.launchCtx != nil {
		finishLaunch = policy.endLaunch
	}
	defer func() {
		launchClosing := d.sessionLifecycles.launchClosing(msg.ID)
		if finishLaunch != nil {
			finishLaunch()
		}
		d.handleSpawnFailure(msg.ID, policy, ranSteps, rejection, true, launchClosing)
	}()
	if d.sessionTeardownInFlight(msg.ID) {
		return placementOutcome{}, &spawnRejection{err: fmt.Errorf("session %s is closing", msg.ID)}
	}
	if req.policy.onlyIfHidden && !d.hidden(msg.ID) {
		if d.store.Get(msg.ID) == nil {
			return placementOutcome{}, &spawnRejection{err: fmt.Errorf("show session %s: %w", msg.ID, store.ErrSessionClosed)}
		}
		return placementOutcome{session: msg.ID}, nil
	}

	if err := ctx.Err(); err != nil {
		return placementOutcome{}, &spawnRejection{err: fmt.Errorf("prepare session launch: %w", err)}
	}
	if rejection := d.normalizeSpawnRequest(req); rejection != nil {
		return placementOutcome{}, rejection
	}
	req.protection = protection
	launchCtx := policy.launchCtx
	if launchCtx == nil {
		phase := d.sessionPhase(ctx, msg.ID)
		var endLaunchRun func()
		var startErr error
		if !policy.fromLedger && req.existingSession != nil && (phase == sessionPhaseLive || phase == sessionPhaseHidden) {
			launchCtx, endLaunchRun, startErr = d.sessionLifecycles.beginAttachedRun(d.life.Context(), msg.ID)
		} else {
			launchCtx, endLaunchRun, startErr = d.sessionLifecycles.beginLaunch(d.life.Context(), msg.ID)
		}
		if startErr != nil {
			return placementOutcome{}, &spawnRejection{err: startErr}
		}
		finishLaunch = func() {
			endLaunchRun()
			d.settleLaunchPhaseAfterRun(msg.ID)
		}
	}
	if err := launchCtx.Err(); err != nil {
		return placementOutcome{}, &spawnRejection{err: err}
	}
	if rejection := d.beginLaunch(req); rejection != nil {
		return placementOutcome{}, rejection
	}
	ranSteps = true
	return d.runLaunch(launchCtx, req)
}

func (d *Daemon) startLaunchTerminal(ctx context.Context, req *spawnRequest) (placementOutcome, *spawnRejection) {
	msg := req.msg
	if req.existingSession != nil && !req.addsTerminal {
		req.placed = d.placeAnnouncing(req.existingSession, req.placement, req.policy.requester, "")
		if req.placed.err != nil {
			return req.placed, &spawnRejection{err: req.placed.err}
		}
		req.placement = nil
	}
	plan, rejection := d.resolveSpawnIntent(ctx, req)
	if rejection != nil {
		return placementOutcome{}, rejection
	}
	if outcome := d.executeSpawn(ctx, req, plan); outcome.err != nil {
		return placementOutcome{}, &spawnRejection{err: outcome.err}
	} else if outcome.alreadyLive {
		return placementOutcome{session: msg.ID}, nil
	}
	if req.askCommand != nil && req.policy.opener != nil {
		d.ptySizes.request(req.policy.opener, protocol.PtyResizeMessage{Cmd: protocol.CmdPtyResize, ID: req.terminal, Cols: msg.Cols, Rows: msg.Rows})
	}
	if outcome := d.commitSpawn(req, plan); outcome.err != nil {
		return placementOutcome{}, &spawnRejection{err: outcome.err}
	}
	if req.askCommand != nil {
		d.runAskCommand(msg.ID, *req.askCommand)
	} else if command := protocol.Deref(msg.Command); command != "" {
		d.typeCommandAtFirstPrompt(msg.ID, command)
	} else if typed := protocol.Deref(msg.Typed); typed != "" {
		d.typeAtFirstPrompt(msg.ID, typed)
	}
	req.placed.session = msg.ID
	if plan.agent != nil && plan.spawnOpts.ID != "" {
		req.placed.launch = func() {
			d.launchCommitted(plan.spawnOpts.ID, true, plan.agent.Profile, plan.agent.runOf(plan.spawnOpts))
		}
	}
	return req.placed, nil
}

func (d *Daemon) showHolderProtected(protection foregroundCleanupProtection, holder protocol.SessionID, msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) (placementOutcome, *spawnRejection) {
	spawn, shown, err := d.spawnShowing(holder, msg.Cols, msg.Rows)
	if err != nil {
		return placementOutcome{}, &spawnRejection{err: err}
	}
	if placement := requestedLaunchPlacement(msg.Placement); placement != nil {
		shown.launchPlacement = placement
	}
	shown.userStarted, shown.requester = policy.userStarted, policy.requester
	return d.runSpawnPipelineProtected(protection, spawn, shown)
}

func (d *Daemon) buildAgentSpawnLaunch(req *spawnRequest, plan *spawnPlan) (*AgentLaunch, error) {
	msg := req.msg
	launch, err := d.agentLaunchContext(msg.ID, req.agent, req.kind)
	if err != nil {
		return nil, err
	}
	launch.InitialPrompt, launch.Lifetime, launch.Profile = req.initialPrompt, req.lifetime, req.profile.ID
	launch.Monitor, launch.StartedAt = d.monitorLaunch(msg.ID), req.spawnStartedAt
	launch.InstallWorkflowSkill, launch.RequireWorkflowSkill = req.policy.installWorkflowSkill, req.policy.requireWorkflowSkill
	launch.InstallAttnStack = req.policy.installWorkflowSkill && d.on(setting.AttnStackEnabled)
	launch.AddedTerminal = req.addsTerminal
	launch.FreshCost = req.existingSession == nil && req.resumeSessionID == ""
	launch.WorkedFolders = d.workedFolders(req.profile.ID)
	launch.KeepsFailedStart = d.makesBot(req)
	plan.spawnOpts = withLifecycleID(plan.spawnOpts)
	return launch, nil
}

func (d *Daemon) discardSpawnSession(id protocol.SessionID) {
	session, lifetime := d.store.Get(id), d.lifetime(id)
	d.store.Remove(id)
	d.forgetMonitor(id)
	d.markSessionClosed(id)
	if session != nil && lifetime == harness.InServer {
		d.life.Go("linkReleasedAfterSpawnDiscard", func() { d.released(session.Agent, session.ProfileID) })
	}
}
