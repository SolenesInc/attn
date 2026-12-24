package daemon

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
)

func crewRunsOwn(member crew.Member, agent string, kind harness.Kind) bool {
	return strings.EqualFold(strings.TrimSpace(agent), member.Harness()) && kind == member.SessionKind()
}

func (d *Daemon) crewStartModel(member crew.Member, agent string, kind harness.Kind) *string {
	ownHarness := crewRunsOwn(member, agent, kind)
	chosen := strings.TrimSpace(member.Model)
	if ownHarness && chosen != "" && chosen != crew.HarnessDefaultModel {
		return protocol.Ptr(chosen)
	}
	if model := d.crewDefault(agent, kind, d.defaultTerminalModel); model != "" {
		return protocol.Ptr(model)
	}
	if fallback := d.factsOrNone(agent, kind).CrewModel; fallback != "" && !(ownHarness && chosen == crew.HarnessDefaultModel) {
		return protocol.Ptr(fallback)
	}
	return nil
}

func (d *Daemon) crewStartEffort(member crew.Member, agent string, kind harness.Kind) *string {
	if crewRunsOwn(member, agent, kind) {
		if effort := strings.TrimSpace(member.Effort); effort != "" {
			return protocol.Ptr(effort)
		}
	}
	if effort := d.crewDefault(agent, kind, d.defaultTerminalEffort); effort != "" {
		return protocol.Ptr(effort)
	}
	return nil
}

func (d *Daemon) crewDefault(agent string, kind harness.Kind, terminalDefault func(string) string) string {
	if kind != harness.Terminal {
		return ""
	}
	return terminalDefault(agent)
}

func (d *Daemon) crewAgentAvailable(agent string, kind harness.Kind) bool {
	agent = strings.TrimSpace(strings.ToLower(agent))
	for _, h := range d.delegationHarnesses() {
		if h.ID == agent {
			return h.Adapter(kind).Available()
		}
	}
	return false
}

type crewStartRequest struct {
	RequestedBy string
	UserStarted bool
	Cause       string
	SessionID   protocol.SessionID
	Kind        protocol.SessionKind
}

func (d *Daemon) crewLaunchDir(member crew.Member) (string, error) {
	if err := d.requireCrewFiles(member); err != nil {
		return "", err
	}
	if err := d.validateCrewAwarenessDirs(member); err != nil {
		return "", err
	}
	dir := strings.TrimSpace(member.CWD)
	if dir == "" {
		return member.HomeDir(d.dataRoot), nil
	}
	info, err := os.Stat(dir)
	if err != nil {
		return "", protocol.Refuse(protocol.RefusalInvalidInput, "%s launches in %s, which is not there (%v); {attn crew set %s --cwd <dir>} moves it", member.Name, dir, err, member.Name)
	}
	if !info.IsDir() {
		return "", protocol.Refuse(protocol.RefusalInvalidInput, "%s launches in %s, which is not a directory; {attn crew set %s --cwd <dir>} moves it", member.Name, dir, member.Name)
	}
	resolved, err := d.resolveCrewWorkDir(dir)
	if err != nil {
		return "", fmt.Errorf("%s launches in %s: %w", member.Name, dir, err)
	}
	return resolved, nil
}

func (d *Daemon) crewPriming(member crew.Member, agentTools bool) (crew.Priming, error) {
	if err := d.requireCrewFiles(member); err != nil {
		return crew.Priming{}, err
	}
	if err := d.validateCrewWorkDirs(member); err != nil {
		return crew.Priming{}, err
	}
	priming := crew.Priming{
		Member:        member.ID,
		Name:          member.Name,
		HomeDir:       member.HomeDir(d.dataRoot),
		CharterPath:   member.CharterPath(d.dataRoot),
		CWD:           member.CWD,
		AwarenessDirs: member.AwarenessDirs,
		Chief:         member.Chief,
		AgentTools:    agentTools,
	}
	if member.Chief {
		root, err := d.notebookRoot(member.ProfileID)
		if err != nil {
			return crew.Priming{}, err
		}
		priming.NotebookRoot = root
		if member.FirstDay != nil {
			priming.PreviousChief = string(member.FirstDay.PreviousChief)
		}
		priming.Onboarding, _ = member.PendingOnboarding()
	}
	d.primeCrewGarden(&priming, member)
	priming.Charter = d.crewCharterText(member)

	handoffsDir, err := d.validateCrewHandoffsDir(member)
	if err != nil {
		return crew.Priming{}, err
	}
	entries, err := os.ReadDir(handoffsDir)
	if err != nil {
		if !os.IsNotExist(err) {
			d.logf("crew: reading %s's handoffs at %s: %v", member.Name, handoffsDir, err)
		}
		return priming, nil
	}
	names := make([]string, 0, len(entries))
	for _, entry := range entries {
		if entry.IsDir() || !strings.HasSuffix(entry.Name(), ".md") {
			continue
		}
		names = append(names, entry.Name())
	}
	crew.SortHandoffNames(names)
	if len(names) == 0 {
		return priming, nil
	}
	for _, name := range names {
		if err := d.validateCrewLetterPath(member, filepath.Join(handoffsDir, name)); err != nil {
			return crew.Priming{}, err
		}
	}
	priming.HandoffName = names[0]
	priming.OlderHandoffs = names[1:]
	letterPath := filepath.Join(handoffsDir, names[0])
	if letter, err := os.ReadFile(letterPath); err == nil {
		priming.Handoff = string(letter)
	} else {
		d.logf("crew: reading %s's freshest handoff %s: %v", member.Name, names[0], err)
	}
	return priming, nil
}

func (d *Daemon) primeCrewGarden(priming *crew.Priming, member crew.Member) {
	read, err := d.readGarden(member.ProfileID)
	if err != nil {
		d.logf("crew: reading the garden to prime %s: %v", member.ID, err)
		return
	}
	priming.GardenRead = true
	held := garden.Held(read.seeds, member.Key)
	priming.HeldTotal = len(held)
	if len(held) > crew.MaxHeldSeeds {
		held = held[:crew.MaxHeldSeeds]
	}
	for _, seed := range held {
		entry := crew.HeldSeed{ID: seed.ID, Slug: seed.StepSlug, Title: seed.Title}
		if handoff := d.gardenHandoff(seed.ID); handoff != nil {
			entry.Handoff = handoff.Body
		}
		priming.Held = append(priming.Held, entry)
	}
	for _, plot := range garden.PlotsOf(read.seeds, held) {
		priming.Plots = append(priming.Plots, crew.PlotReady{
			ID:    plot.ID,
			Slug:  plot.StepSlug,
			Title: plot.Title,
			Ready: read.plots.Progress(plot.ID, read.ready).Ready,
		})
	}
}

func (d *Daemon) crewStartAsked(msg *protocol.CrewStartMessage, request crewStartRequest) (*protocol.CrewStartResult, error) {
	member, err := d.crewAskedMember(askerOf(msg.SourceSessionID, msg.ProfileID), msg.Member)
	if err != nil {
		return nil, err
	}
	d.home.crewStartMu.Lock()
	defer d.home.crewStartMu.Unlock()
	request.Kind = protocol.Deref(msg.Kind)
	return d.crewStartSessionLocked(member.ID, strings.TrimSpace(strings.ToLower(protocol.Deref(msg.Agent))), nil, request)
}

func (d *Daemon) registerCrewCommands(commands *commandRegistry) {
	onSocketCall(commands, protocol.CmdCrewCharterGet, servedInRecovery, d.handleCrewCharterGet)
	onSocketCall(commands, protocol.CmdCrewCharterSet, servedInRecovery, d.handleCrewCharterSet)
	onSocketCall(commands, protocol.CmdCrewHandoffsGet, servedInRecovery, d.handleCrewHandoffsGet)
	onSocketCall(commands, protocol.CmdCrewHandoffGet, servedInRecovery, d.handleCrewHandoffGet)
	onAppCall(commands, protocol.CmdCrewStart, besideClient, servedInRecovery, func(call appCall, msg *protocol.CrewStartMessage) {
		msg.ProfileID = protocol.Ptr(call.profile)
		d.handleCrewStartWS(call.client, msg)
	})
	onAppCall(commands, protocol.CmdCrewCharterGet, besideClient, servedInRecovery, func(call appCall, msg *protocol.CrewCharterGetMessage) {
		msg.ProfileID = protocol.Ptr(call.profile)
		d.handleCrewCharterGetWS(call.client, msg)
	})
	onAppCall(commands, protocol.CmdCrewCharterSet, besideClient, servedInRecovery, func(call appCall, msg *protocol.CrewCharterSetMessage) {
		msg.ProfileID = protocol.Ptr(call.profile)
		d.handleCrewCharterSetWS(call.client, msg)
	})
	onAppCall(commands, protocol.CmdCrewHandoffsGet, besideClient, servedInRecovery, func(call appCall, msg *protocol.CrewHandoffsGetMessage) {
		msg.ProfileID = protocol.Ptr(call.profile)
		d.handleCrewHandoffsGetWS(call.client, msg)
	})
	onAppCall(commands, protocol.CmdCrewHandoffGet, besideClient, servedInRecovery, func(call appCall, msg *protocol.CrewHandoffGetMessage) {
		msg.ProfileID = protocol.Ptr(call.profile)
		d.handleCrewHandoffGetWS(call.client, msg)
	})
	onAppCall(commands, protocol.CmdCrewClose, besideClient, servedInRecovery, func(call appCall, msg *protocol.CrewCloseMessage) {
		msg.ProfileID = protocol.Ptr(call.profile)
		d.handleCrewCloseWS(call.client, msg)
	})
	onAppCall(commands, protocol.CmdCrewApply, besideClient, refusedInRecovery, func(call appCall, msg *protocol.CrewApplyMessage) {
		msg.ProfileID = protocol.Ptr(call.profile)
		d.handleCrewApplyWS(call.client, msg)
	})
	onAppCall(commands, protocol.CmdCrewRename, besideClient, servedInRecovery, func(call appCall, msg *protocol.CrewRenameMessage) {
		msg.ProfileID = protocol.Ptr(call.profile)
		d.handleCrewRenameWS(call.client, msg)
	})
	onAppCall(commands, protocol.CmdCrewSet, besideClient, servedInRecovery, func(call appCall, msg *protocol.CrewSetMessage) {
		msg.ProfileID = protocol.Ptr(call.profile)
		d.handleCrewSetWS(call.client, msg)
	})
}

func (d *Daemon) handleCrewStartWS(client *wsClient, msg *protocol.CrewStartMessage) {
	result, err := d.crewStartAsked(msg, crewStartRequest{UserStarted: true})
	var showErr error
	if err == nil && !protocol.Deref(msg.NoFocus) {
		showErr = d.showCrewStart(result, client, protocol.Deref(msg.RequestID))
	}
	response := protocol.CrewStartResultMessage{
		Event:     protocol.EventCrewStartResult,
		RequestID: protocol.Deref(msg.RequestID),
		Success:   err == nil,
	}
	if err != nil {
		response.Error = protocol.Ptr(err.Error())
	} else {
		response.Member = protocol.Ptr(result.Member)
		response.SessionID = protocol.Ptr(result.SessionID)
		response.ProfileID = protocol.Ptr(result.ProfileID)
		if result.AlreadyInSession {
			response.AlreadyInSession = protocol.Ptr(true)
		}
		response.ReleasedSessionID = result.ReleasedSessionID
		if showErr != nil {
			response.ShowError = protocol.Ptr(showErr.Error())
		}
	}
	d.sendToClient(client, response)
}

func (d *Daemon) crewStart(name, agent string) (*protocol.CrewStartResult, error) {
	d.home.crewStartMu.Lock()
	defer d.home.crewStartMu.Unlock()
	return d.crewStartSessionLocked(name, agent, nil, crewStartRequest{})
}

func (d *Daemon) crewStartSessionLocked(name, agent string, beforeStart func() error, request crewStartRequest) (*protocol.CrewStartResult, error) {
	member, _, err := d.crewMember(name)
	if err != nil {
		return nil, err
	}
	boundSessionID, _, err := d.crewLiveSession(member)
	if err != nil {
		return nil, err
	}
	if boundSessionID != "" {
		running := &protocol.CrewStartResult{
			Member:           member.ID,
			Name:             member.Name,
			SessionID:        boundSessionID,
			AlreadyInSession: true,
		}
		if session := d.store.Get(boundSessionID); session != nil {
			running.ProfileID = session.ProfileID
		}
		return running, nil
	}
	if held := d.moveHoldsAgents(); held != "" {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "%s does not start: %s", member.Name, held)
	}
	releasedSessionID := protocol.SessionID(d.takeCrewExitedSession(member.ID))
	if member.Retired {
		return nil, retiredMemberError(member)
	}
	if err := crewStartRefusal(member, agent); err != nil {
		return nil, err
	}
	kind := request.Kind
	if agent == "" {
		agent, kind = member.Harness(), cmp.Or(kind, member.SessionKind())
	}
	kind = cmp.Or(kind, harness.Terminal)
	d.awaitHarness(agent)
	if beforeStart != nil {
		if err := beforeStart(); err != nil {
			return nil, err
		}
	}
	member = d.moveHomeToItsName(member)
	profile, err := d.liveLaunchProfile(member.ProfileID)
	if err != nil {
		return nil, fmt.Errorf("start %s: %w", member.Name, err)
	}
	if !d.crewAgentAvailable(agent, kind) {
		return nil, fmt.Errorf("agent %q is not available", agent)
	}
	directory, err := d.crewLaunchDir(member)
	if err != nil {
		return nil, err
	}

	sessionID := request.SessionID
	if sessionID == "" {
		sessionID = protocol.SessionID(uuid.NewString())
	}
	if _, err := d.claimCrewBinding(member.ID, sessionID); err != nil {
		return nil, err
	}

	d.trustCrewHome(member, agent, directory)
	initialPrompt := d.crewStartPrompt(member, request.Cause)
	_, rejection := d.runSpawnPipelineReporting(&protocol.SpawnSessionMessage{
		Cmd:           protocol.CmdSpawnSession,
		ID:            sessionID,
		Cwd:           directory,
		ProfileID:     profile.ID,
		Agent:         agent,
		Kind:          protocol.Ptr(kind),
		Model:         d.crewStartModel(member, agent, kind),
		Effort:        d.crewStartEffort(member, agent, kind),
		Cols:          80,
		Rows:          24,
		Label:         protocol.Ptr(member.Name),
		InitialPrompt: protocol.Ptr(initialPrompt),
	}, internalSpawnPolicy{launchPlacement: &launchPlacement{kind: "crew", itemID: member.ID}})
	if rejection != nil {
		d.releaseCrewBindingIfSession(sessionID)
		return nil, fmt.Errorf("start %s: %w", member.Name, rejection.reason())
	}
	d.recordMemberSession(member.ID, sessionID)
	if !request.UserStarted {
		requester := request.RequestedBy
		if requester == "" {
			requester = "a garden notification"
		}
		d.announceBackgroundLaunch("crew", member.ID, sessionID, requester)
	}
	d.logf("crew: started %s in session %s at %s", member.Name, sessionID, directory)
	result := &protocol.CrewStartResult{
		Member:    member.ID,
		Name:      member.Name,
		SessionID: sessionID,
		ProfileID: profile.ID,
	}
	if releasedSessionID != "" {
		result.ReleasedSessionID = protocol.Ptr(releasedSessionID)
	}
	return result, nil
}

func (d *Daemon) crewCharterText(member crew.Member) string {
	charter, err := os.ReadFile(member.CharterPath(d.dataRoot))
	if err != nil && !os.IsNotExist(err) {
		d.logf("crew: reading %s's charter at %s: %v", member.Name, member.CharterPath(d.dataRoot), err)
	}
	return string(charter)
}

func (d *Daemon) crewStartPrompt(member crew.Member, cause string) string {
	_, onboarding := member.PendingOnboarding()
	return prompts.RenderText("crew", "new-session", prompts.Values{
		"start_cause":     cause,
		"charter_decides": fmt.Sprint(crew.CharterWritten(d.crewCharterText(member)) && !onboarding && !member.Chief),
		"agent_tools":     fmt.Sprint(d.carriesAgentTools(member.Harness(), member.SessionKind())),
	})
}

func (d *Daemon) crewSessionActuallyLive(sessionID protocol.SessionID) (bool, error) {
	if d.store == nil || d.store.Get(sessionID) == nil {
		return false, nil
	}
	if d.chat(d.store.Get(sessionID)) {
		return d.sessionLive(context.Background(), sessionID), nil
	}
	provider, ok := d.ptyBackend.(ptybackend.SessionInfoProvider)
	if !ok {
		return true, nil
	}
	info, err := provider.SessionInfo(context.Background(), d.primaryTerminal(sessionID))
	if err == nil {
		return info.Running, nil
	}
	if errors.Is(err, pty.ErrSessionNotFound) || errors.Is(err, os.ErrNotExist) {
		return false, nil
	}
	return false, err
}

func (d *Daemon) crewPrimeForSession(sessionID protocol.SessionID, agentTools bool) (crew.Member, crew.Priming, string, bool, error) {
	if sessionID == "" || d.store == nil {
		return crew.Member{}, crew.Priming{}, "", false, nil
	}
	members, _, err := d.readCrewMembers()
	if err != nil {
		if docstore.IsUndeclaredCollection(err) {
			return crew.Member{}, crew.Priming{}, "", false, nil
		}
		d.logf("crew: reading roster to prime %s: %v", sessionID, err)
		return crew.Member{}, crew.Priming{}, "", false, err
	}
	for _, member := range members {
		if member.BindingSession != sessionID {
			continue
		}
		priming, err := d.crewPriming(member, agentTools)
		if err != nil {
			return crew.Member{}, crew.Priming{}, "", false, err
		}
		block := priming.Block()
		handoff := priming.HandoffName
		if handoff == "" {
			handoff = "(none)"
		}
		d.logf("crew: priming %s for session %s: %d bytes (charter %d, handoff %s %d, older %d, garden %d for %d of %d held and %d plots)",
			member.Name, sessionID, len(block), len(priming.Charter),
			handoff, len(priming.Handoff), len(priming.OlderHandoffs),
			len(priming.GardenSection()), len(priming.Held), priming.HeldTotal, len(priming.Plots))
		return member, priming, block, true, nil
	}
	return crew.Member{}, crew.Priming{}, "", false, nil
}

func (d *Daemon) handleCrewSetWS(client *wsClient, msg *protocol.CrewSetMessage) {
	if strings.TrimSpace(protocol.Deref(msg.RequestID)) == "" {
		d.sendToClient(client, protocol.CrewSetResultMessage{
			Event: protocol.EventCrewSetResult, Success: false, Conflict: false,
			Error: protocol.Ptr("missing request id"),
		})
		return
	}
	member, conflict, err := d.crewSet(msg)
	result := protocol.CrewSetResultMessage{
		Event: protocol.EventCrewSetResult, RequestID: protocol.Deref(msg.RequestID),
		Success: err == nil && !conflict, Conflict: conflict, Member: member,
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else if conflict {
		result.Error = protocol.Ptr("the member changed after it was read; reconcile the returned revision and retry")
	}
	d.sendToClient(client, result)
}

func (d *Daemon) crewSet(msg *protocol.CrewSetMessage) (*protocol.CrewMember, bool, error) {
	schema, err := d.crewCollection()
	if err != nil {
		return nil, false, err
	}
	if msg.Home != nil && crewSetChangesLaunch(msg) {
		return nil, false, errors.New("--home is a change of its own; run it without other settings")
	}
	asked, err := d.crewAskedMember(askerOf(msg.SourceSessionID, msg.ProfileID), msg.Member)
	if err != nil {
		return nil, false, err
	}
	key := asked.ID
	for {
		member, doc, err := d.crewMember(key)
		if err != nil {
			return nil, false, err
		}
		if msg.ExpectedRevision != nil && int64(*msg.ExpectedRevision) != doc.Rev {
			wire := d.crewMemberWire(member, doc.Rev)
			return &wire, true, nil
		}
		setting := storeLaunchSetting(msg.LaunchDesktopSetting)
		if msg.LaunchDesktop != nil {
			itemName := member.Name
			if itemName == "" {
				itemName = member.ID
			}
			chosen, err := d.launchDesktopFromRef(member.ProfileID, itemName, *msg.LaunchDesktop, msg.LaunchDesktopName)
			if err != nil {
				return nil, false, err
			}
			setting = &chosen
		}
		if msg.Home != nil {
			repointed, revision, err := d.repointCrewHome(member, doc.Rev, *msg.Home)
			if err != nil {
				return nil, false, err
			}
			wire := d.crewMemberWire(repointed, revision)
			return &wire, false, nil
		}
		revision := doc.Rev
		before := member
		if err := d.applyCrewSettings(&member, msg); err != nil {
			return nil, false, err
		}
		if msg.NotebookRoot != nil {
			placed, placedRevision, err := d.placeChiefNotebook(before, doc.Rev, *msg.NotebookRoot)
			if err != nil {
				return nil, false, err
			}
			member.Home, member.CWD, member.AwarenessDirs = placed.Home, placed.CWD, placed.AwarenessDirs
			revision = placedRevision
		}
		revision, err = d.writeCrewMemberWithLaunch(*schema, member, revision, setting)
		if err == nil {
			if setting != nil {
				d.publishArrangementChanged(member.ProfileID)
			}
			wire := d.crewMemberWire(member, revision)
			return &wire, false, nil
		}
		if !docstore.IsConflict(err) {
			return nil, false, err
		}
		if msg.ExpectedRevision != nil {
			current, currentDoc, readErr := d.crewMember(key)
			if readErr != nil {
				return nil, false, readErr
			}
			wire := d.crewMemberWire(current, currentDoc.Rev)
			return &wire, true, nil
		}
	}
}

func crewSetChangesLaunch(msg *protocol.CrewSetMessage) bool {
	return msg.Cwd != nil || msg.Agent != nil || msg.Kind != nil || msg.Model != nil || msg.Effort != nil ||
		msg.AwarenessDirs != nil || msg.ClearAwarenessDirs != nil || msg.NotebookRoot != nil ||
		msg.LaunchDesktop != nil || msg.LaunchDesktopName != nil || msg.LaunchDesktopSetting != nil || msg.Icon != nil || msg.IconSvg != nil
}

func (d *Daemon) applyCrewSettings(member *crew.Member, msg *protocol.CrewSetMessage) error {
	if msg.Cwd != nil {
		cwd, err := d.resolveCrewRecordedDir(*msg.Cwd)
		if err != nil {
			return err
		}
		member.CWD = cwd
	}
	agentChanged := false
	if msg.Agent != nil {
		if strings.TrimSpace(*msg.Agent) == "" {
			return protocol.Refuse(protocol.RefusalInvalidInput, "%s needs a harness; pick one with {attn crew set %s --agent <harness>}", member.Name, crewAlias(*member))
		}
		before := member.Harness()
		member.Agent = strings.TrimSpace(strings.ToLower(*msg.Agent))
		agentChanged = !strings.EqualFold(before, member.Harness())
	}
	if msg.Kind != nil {
		before := member.SessionKind()
		member.Kind = *msg.Kind
		agentChanged = agentChanged || before != member.SessionKind()
	}
	if agentChanged {
		if msg.Model == nil {
			member.Model = ""
		}
		if msg.Effort == nil {
			member.Effort = ""
		}
	}
	if msg.Model != nil {
		member.Model = strings.TrimSpace(*msg.Model)
	}
	if msg.Effort != nil {
		member.Effort = strings.TrimSpace(strings.ToLower(*msg.Effort))
	}
	if msg.Agent != nil || msg.Kind != nil || msg.Model != nil || msg.Effort != nil {
		requireAvailable := (msg.Agent != nil && strings.TrimSpace(*msg.Agent) != "") || msg.Kind != nil ||
			(msg.Model != nil && strings.TrimSpace(*msg.Model) != "") ||
			(msg.Effort != nil && strings.TrimSpace(*msg.Effort) != "")
		if err := d.validateCrewLaunchSelection(*member, requireAvailable); err != nil {
			return err
		}
	}

	if msg.Icon != nil && msg.IconSvg != nil {
		return protocol.Refuse(protocol.RefusalInvalidInput, "pass an icon or an SVG, not both")
	}
	if msg.Icon != nil {
		icon, err := crew.ParseIcon(*msg.Icon)
		if err != nil {
			return protocol.Refuse(protocol.RefusalInvalidInput, "%v", err)
		}
		member.Icon, member.IconSVG, member.IconPNG = icon, "", nil
	}
	if msg.IconSvg != nil {
		drawing, err := crew.ParseIconSVG(*msg.IconSvg)
		if err != nil {
			return protocol.Refuse(protocol.RefusalInvalidInput, "%v", err)
		}
		member.Icon, member.IconSVG, member.IconPNG = "", drawing.SVG, drawing.PNG
	}

	if protocol.Deref(msg.ClearAwarenessDirs) {
		member.AwarenessDirs = nil
	} else if msg.AwarenessDirs != nil {
		dirs := make([]string, 0, len(msg.AwarenessDirs))
		for _, dir := range msg.AwarenessDirs {
			if slices.Contains(member.AwarenessDirs, dir) {
				dirs = append(dirs, dir)
				continue
			}
			resolved, err := d.resolveCrewRecordedDir(dir)
			if err != nil {
				return err
			}
			if resolved != "" {
				dirs = append(dirs, resolved)
			}
		}
		member.AwarenessDirs = dirs
	}
	return nil
}

func (d *Daemon) validateCrewLaunchSelection(member crew.Member, requireAvailable bool) error {
	agent := member.Harness()
	var adapter *protocol.HarnessAdapter
	for _, candidate := range d.delegationHarnesses() {
		if candidate.ID == agent {
			adapter = candidate.Adapter(member.SessionKind())
			break
		}
	}
	if adapter == nil {
		return fmt.Errorf("agent %q is not available; the harness catalog names what this daemon can launch", agent)
	}
	if requireAvailable && !adapter.Available() {
		return fmt.Errorf("agent %q is installed but its executable or driver is unavailable", agent)
	}
	if err := d.validateHarnessModelEffort(agent, member.SessionKind(), member.Model, member.Effort); err != nil {
		return err
	}
	if member.Model == "" || !adapter.Options.Discovery || !adapter.Available() {
		return nil
	}
	model, listed, err := d.harnessModel(context.Background(), modelScope{profile: member.ProfileID, harness: agent, kind: member.SessionKind()}, member.Model, signedOut)
	if err != nil {
		return fmt.Errorf("validate model %q: %w", member.Model, err)
	}
	if !listed {
		return nil
	}
	if signedOut(model) {
		return fmt.Errorf("model %q is unavailable: %s", member.Model, model.Detail)
	}
	if member.Effort != "" && (model.EffortSupport == protocol.ModelCapabilitySupportUnsupported || (len(model.EffortLevels) > 0 && !slices.Contains(model.EffortLevels, member.Effort))) {
		return fmt.Errorf("model %q does not support effort %q", member.Model, member.Effort)
	}
	return nil
}

func absoluteCrewDir(dir string) (string, error) {
	dir = strings.TrimSpace(dir)
	if dir == "" {
		return "", nil
	}
	if strings.HasPrefix(dir, "~") {
		home, err := os.UserHomeDir()
		if err == nil {
			dir = filepath.Join(home, strings.TrimPrefix(dir, "~"))
		}
	}
	absolute, err := filepath.Abs(dir)
	if err != nil {
		return "", fmt.Errorf("%s is not a usable path: %w", dir, err)
	}
	return absolute, nil
}

func resolveCrewDir(dir string) (string, error) {
	absolute, err := absoluteCrewDir(dir)
	if err != nil || absolute == "" {
		return absolute, err
	}
	info, err := os.Stat(absolute)
	if err != nil {
		return "", fmt.Errorf("%s is not there", absolute)
	}
	if !info.IsDir() {
		return "", fmt.Errorf("%s is not a directory", absolute)
	}
	return absolute, nil
}
