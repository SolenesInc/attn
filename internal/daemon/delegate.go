package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/delegationprefs"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtinfacts"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

var delegationGitTask = gitTask{Kind: gitTaskDelegation, Lane: gitInteractive}

func (d *Daemon) validateDelegationName(name string, placement *launchPlacement) error {
	name = strings.TrimSpace(name)
	if name == "" {
		return fmt.Errorf("a name is required; pass --name")
	}
	if name == "." || name == string(filepath.Separator) {
		return fmt.Errorf("%q is not a usable name; pass --name", name)
	}
	if len([]rune(name)) > maxSessionNameRunes {
		return fmt.Errorf("name %q is too long (max %d characters); pass a shorter --name", name, maxSessionNameRunes)
	}

	taken, err := d.desktopLabelTaken(name, placement)
	if err != nil {
		return err
	}
	if taken {
		return fmt.Errorf("session name %q is already used on this desktop; pass a unique --name", name)
	}
	return nil
}

func (d *Daemon) desktopLabelTaken(name string, placement *launchPlacement) (bool, error) {
	if placement == nil {
		return false, nil
	}
	desktop, err := d.store.GetDesktop(placement.desktopID)
	if profiles.IsNotFound(err) {
		return false, nil
	}
	if err != nil {
		return false, fmt.Errorf("read desktop %s to check the name %q: %w", placement.desktopID, name, err)
	}
	for _, pane := range desktop.Panes {
		existing := d.store.Get(pane.SessionID)
		if existing != nil && strings.EqualFold(strings.TrimSpace(existing.Label), name) {
			return true, nil
		}
	}
	return false, nil
}

func (d *Daemon) derivedDelegationName(seedTitle, directory string, placement *launchPlacement) (string, error) {
	base := cmp.Or(seedTitle, filepath.Base(directory))
	name := truncateDelegationName(base)
	for n := 2; ; n++ {
		taken, err := d.desktopLabelTaken(name, placement)
		if err != nil {
			return "", err
		}
		if !taken {
			return name, d.validateDelegationName(name, placement)
		}
		suffix := fmt.Sprintf(" (%d)", n)
		runes := []rune(base)
		limit := maxSessionNameRunes - len(suffix)
		name = base
		if len(runes) > limit {
			name = strings.TrimRight(string(runes[:limit]), "-_. \t")
		}
		name += suffix
	}
}

func truncateDelegationName(name string) string {
	runes := []rune(name)
	if len(runes) <= maxSessionNameRunes {
		return name
	}
	return strings.TrimRight(string(runes[:maxSessionNameRunes]), "-_. \t")
}

func delegationHarness(source *protocol.Session, agent *string, kind *protocol.SessionKind) (string, harness.Kind) {
	named, asked := harnessID(protocol.Deref(agent)), protocol.Deref(kind)
	if named == "" && source != nil && harnessID(source.Agent) != protocol.AgentShellValue {
		named = harnessID(source.Agent)
		if asked == "" {
			asked = source.Kind
		}
	}
	if asked == "" {
		asked = harness.Terminal
	}
	return named, asked
}

func (d *Daemon) resolveDelegationAgent(agent string, kind harness.Kind) (string, error) {
	if agent == "" {
		return "", fmt.Errorf("a delegation from a shell names its harness: pass --agent, %s", d.harnessChoices())
	}
	h, err := d.harness(agent)
	if err != nil {
		return "", err
	}
	a, err := d.adapter(h.ID, kind)
	if err != nil {
		return "", err
	}
	if err := h.Accept(a.Facts(), harness.Request{InitialPrompt: true}); err != nil {
		return "", err
	}
	return h.ID, nil
}

func (d *Daemon) validateHarnessModelEffort(agent string, kind harness.Kind, model, effort string) error {
	if model == "" && effort == "" {
		return nil
	}
	h, err := d.harness(agent)
	if err != nil {
		return err
	}
	return h.Accept(d.factsOrNone(h.ID, kind), harness.Request{Model: model != "", Effort: effort != ""})
}

func (d *Daemon) requireChatModel(msg *resolvedDelegationLaunch, agent, model string) error {
	catalog, err := Call[protocol.AgentCatalogResult](context.Background(), d.router(), protocol.AgentCatalogMessage{Cmd: protocol.CmdAgentCatalog, Host: protocol.Deref(msg.Host), ModelsFor: &agent, ModelsKind: protocol.Ptr(harness.Chat), ProfileID: msg.ProfileID})
	if err != nil {
		return err
	}
	var offered []string
	for _, m := range catalog.Models {
		if m.ID == model {
			return nil
		}
		offered = append(offered, m.ID)
	}
	h, err := d.harness(agent)
	if err != nil {
		return err
	}
	return fmt.Errorf("%s offers no model %q in a chat; pick one of %s", h.DisplayName, model, strings.Join(offered, ", "))
}

func (d *Daemon) defaultDelegationEffort(msg *resolvedDelegationLaunch, agent string, kind harness.Kind, model string) string {
	options := d.factsOrNone(agent, kind).Options
	if !options.EffortPin {
		return ""
	}
	if !options.ModelEfforts {
		return "medium"
	}
	if model == "" {
		return ""
	}
	catalog, err := Call[protocol.AgentCatalogResult](context.Background(), d.router(), protocol.AgentCatalogMessage{Cmd: protocol.CmdAgentCatalog, Host: protocol.Deref(msg.Host), ModelsFor: &agent, ModelsKind: protocol.Ptr(kind), ProfileID: msg.ProfileID})
	if err != nil {
		return ""
	}
	for _, m := range catalog.Models {
		if m.ID == model && slices.Contains(m.EffortLevels, "medium") {
			return "medium"
		}
	}
	return ""
}

func validateDelegationDirectory(path string) (string, error) {
	path = localMachine().canonicalize(path).path
	info, err := os.Stat(path)
	if err != nil {
		return "", fmt.Errorf("delegation directory: %w", err)
	}
	if !info.IsDir() {
		return "", fmt.Errorf("delegation directory is not a directory: %s", path)
	}
	return path, nil
}

func (d *Daemon) admitDelegationCheckout(subject protocol.SessionID, host, directory string, excluded ...string) (checkout.Admission, []string, error) {
	skip := map[protocol.SessionID]bool{}
	for _, id := range excluded {
		skip[protocol.SessionID(strings.TrimSpace(id))] = true
	}
	target := checkout.Target{Machine: host, Cwd: directory}
	candidates := map[string][]string{}
	for _, session := range d.store.List("") {
		if skip[session.ID] || d.machineOnWire(session.Host).ID() != host || !d.sessionHasLiveWorker(session.ID) {
			continue
		}
		if len(candidates[session.Directory]) == 0 {
			target.Directories = append(target.Directories, session.Directory)
		}
		candidates[session.Directory] = append(candidates[session.Directory], string(session.ID))
	}
	start, err := d.admitStart(context.Background(), subject, target)
	if err != nil {
		return start, nil, err
	}
	inspection := start.Inspection()
	var occupants []string
	if inspection.RepoRoot != "" {
		for _, candidate := range inspection.Directories {
			if candidate.RepoRoot == inspection.RepoRoot {
				occupants = append(occupants, candidates[candidate.Path]...)
			}
		}
	}
	sort.Strings(occupants)
	return start, occupants, nil
}

func (d *Daemon) occupantsAsSeenIn(profileID string, occupants []string) string {
	ps := d.profileStore(profileID)
	seen := slices.DeleteFunc(slices.Clone(occupants), func(id string) bool { return !ps.OwnsSession(protocol.SessionID(id)) })
	if len(seen) == 0 {
		return "an active Attn session of another profile"
	}
	return "active Attn session " + strings.Join(seen, ", ")
}

func (d *Daemon) createDelegationWorktree(protection foregroundCleanupProtection, msg *resolvedDelegationLaunch, operationID, ownedPath, ownedToken string) (string, bool, error) {
	request := msg.Worktree
	expectedPath := msg.Inspection.WorktreePath
	if operationID != "" {
		if err := d.store.UpdateDelegationOperation(operationID, protocol.DelegationOperationStatePreparing,
			"preparing worktree "+expectedPath, "", "", expectedPath, nil, nil, d.clock.Wall()); err != nil {
			return "", false, fmt.Errorf("record delegated worktree preparation: %w", err)
		}
		crashpoint.At(crashAfterWorktreeJournaled)
	}
	owner := &protocol.DelegationWorktreeOwner{Token: cmp.Or(ownedToken, operationID), Recovering: ownedPath != ""}
	var result protocol.WorktreeCreation
	var err error
	if protocol.Deref(request.ExistingBranch) {
		result, err = Call[protocol.WorktreeCreation](protection.Context(), d.router(), protocol.CreateWorktreeFromBranchMessage{
			Cmd: protocol.CmdCreateWorktreeFromBranch, Host: msg.Host, Owner: owner, MainRepo: protocol.Deref(request.Repo), Branch: request.Branch, Path: request.Path,
		})
	} else {
		result, err = Call[protocol.WorktreeCreation](protection.Context(), d.router(), protocol.CreateWorktreeMessage{
			Cmd: protocol.CmdCreateWorktree, Host: msg.Host, Owner: owner, MainRepo: protocol.Deref(request.Repo), Branch: request.Branch, Path: request.Path, StartingFrom: request.StartingFrom,
		})
	}
	if err != nil {
		return result.Path, result.Path != "", fmt.Errorf("create delegated worktree: %w", err)
	}
	if result.Error != nil {
		return result.Path, result.Path != "", fmt.Errorf("create delegated worktree: %s", *result.Error)
	}
	if err := d.store.MarkDelegationWorktreeOwned(operationID, result.Path, owner.Token, d.clock.Wall()); err != nil {
		return result.Path, true, fmt.Errorf("record delegated worktree ownership: %w", err)
	}
	crashpoint.At(crashAfterWorktreeOwned)
	return result.Path, true, nil
}

func (d *Daemon) spawnDelegatedRuntimeProtected(protection foregroundCleanupProtection, msg *resolvedDelegationLaunch, sessionID protocol.SessionID, profileID string, placement *launchPlacement, start checkout.Admission, name, agent string, kind harness.Kind, model, effort, seedID, seedTitle string, guidance string, tend func() error) (placementOutcome, error) {
	initialPrompt, err := d.delegatedSeedPrompt(profileID, seedID, seedTitle, guidance, d.carriesAgentTools(agent, kind), msg)
	if err != nil {
		return placementOutcome{}, err
	}
	spawnMsg := &protocol.SpawnSessionMessage{
		Cmd:           protocol.CmdSpawnSession,
		ID:            sessionID,
		Cwd:           start.Inspection().Cwd,
		ProfileID:     profileID,
		Agent:         agent,
		Kind:          protocol.Ptr(kind),
		Host:          d.wireHost(protocol.Deref(msg.Host)),
		Cols:          80,
		Rows:          24,
		Label:         protocol.Ptr(name),
		YoloMode:      msg.YoloMode,
		Priority:      msg.Priority,
		InitialPrompt: protocol.Ptr(initialPrompt),
	}
	if msg.Handover != nil {
		if predecessor := d.store.SessionLedgerEntry(msg.PreviousTenderSession); predecessor != nil && protocol.Deref(predecessor.Priority) {
			spawnMsg.Priority = protocol.Ptr(true)
		}
	}
	if model != "" {
		spawnMsg.Model = protocol.Ptr(model)
	}
	if effort != "" {
		spawnMsg.Effort = protocol.Ptr(effort)
	}
	if placement != nil {
		spawnMsg.Placement = &protocol.SessionPlacement{DesktopID: protocol.Ptr(placement.desktopID), AnchorPaneID: protocol.Ptr(placement.anchorPaneID)}
	}
	placed, rejection := d.runSpawnPipelineProtected(protection, spawnMsg, internalSpawnPolicy{installWorkflowSkill: msg.InstallWorkflowSkill, requireWorkflowSkill: msg.RequireWorkflowSkill, beforeTerminal: tend, start: &start})
	placed.launch.finish()
	return placed, rejection.reason()
}

func (d *Daemon) delegateOperationProtected(protection foregroundCleanupProtection, msg *resolvedDelegationLaunch, operationID string, reservedSessionID protocol.SessionID, ownedWorktreePath string, worktreeOwned bool, worktreeToken string, initiatingChiefSessionID protocol.SessionID, resolved *delegationprefs.Resolved) (*protocol.DelegateResult, error) {
	guidance := ""
	if resolved != nil {
		copy := *msg
		msg = &copy
		cfg, err := d.store.GetDelegationPreferences()
		if err != nil {
			return nil, err
		}
		msg.InstallWorkflowSkill, msg.RequireWorkflowSkill = cfg.WorkflowSkillEnabled, resolved.Builtin != nil
		s := resolved.Selection
		msg.Agent = &s.Harness
		msg.Kind = protocol.Ptr(cmp.Or(protocol.Deref(s.Kind), harness.Terminal))
		msg.Model = &s.Model
		msg.Effort = &s.Effort
		guidance = prompts.DelegationExecutionGuidance(resolved.RoleName, resolved.Instructions)
	}
	sessionID := reservedSessionID
	if sessionID == "" {
		sessionID = protocol.SessionID(uuid.NewString())
	}
	sourceSessionID := protocol.SessionID(strings.TrimSpace(string(protocol.Deref(msg.SourceSessionID))))
	handover, err := d.prepareSeedHandover(msg, operationID, sessionID)
	if err != nil {
		return nil, err
	}
	brief := strings.TrimSpace(protocol.Deref(msg.Brief))
	if brief == "" && handover == nil {
		return nil, fmt.Errorf("a brief is required")
	}
	var source *protocol.Session
	existingSession := d.store.Get(sessionID)
	if sourceSessionID != "" {
		source = d.store.Get(sourceSessionID)
		if source == nil && existingSession == nil {
			return nil, fmt.Errorf("source session %s was not found; omit --source-session for a standalone launch", sourceSessionID)
		}
	}
	if pinned := protocol.Deref(msg.ProfileID); pinned != "" && source != nil && source.ProfileID != pinned {
		owner, err := d.store.GetProfile(pinned)
		if err != nil {
			return nil, err
		}
		actual, err := d.store.GetProfile(source.ProfileID)
		if err != nil {
			return nil, err
		}
		return nil, fmt.Errorf("delegation was accepted in profile %q; source session %s belongs to profile %q now", owner.Name, source.ID, actual.Name)
	}
	if source == nil && existingSession == nil && msg.Agent == nil {
		return nil, fmt.Errorf("source inheritance is unavailable; choose an agent directly or through a configured role/fallback")
	}
	caller := source
	if caller == nil {
		caller = existingSession
	}
	named, kind := delegationHarness(caller, msg.Agent, msg.Kind)
	if named != "" {
		d.awaitHarnessUnder(protection.Context(), named)
	}
	agent, err := d.resolveDelegationAgent(named, kind)
	if err != nil {
		return nil, err
	}
	if builtinfacts.Has(agent) {
		if err := d.requireCatalogAgent(context.Background(), protocol.Deref(msg.Host), agent, kind, "", true); err != nil {
			return nil, err
		}
	}
	model := strings.TrimSpace(protocol.Deref(msg.Model))
	effort := strings.TrimSpace(strings.ToLower(protocol.Deref(msg.Effort)))
	if err := d.validateHarnessModelEffort(agent, kind, model, effort); err != nil {
		return nil, err
	}
	if kind == harness.Chat && model != "" {
		if err := d.requireChatModel(msg, agent, model); err != nil {
			return nil, err
		}
	}
	if resolved == nil && msg.Effort == nil {
		effort = d.defaultDelegationEffort(msg, agent, kind, model)
	}
	seedID := strings.TrimSpace(protocol.Deref(msg.Plot))
	if handover == nil && msg.Assignment.Kind != protocol.DelegateAssignmentKindNew && !d.sentToSeed(operationID, sessionID, seedID) {
		if err := d.validateDispatchCrown(seedID, sourceSessionID); err != nil {
			return nil, err
		}
		if msg.Assignment.Kind == protocol.DelegateAssignmentKindSeed {
			if seed, _, readErr := d.readSeed(seedID); readErr != nil {
				return nil, readErr
			} else if sourceSessionID != "" && seed.Tender == d.partyOfSession(sourceSessionID) && d.sessionActive(sourceSessionID) {
				return nil, fmt.Errorf("seed %s is tended by the source session; use --handover to transfer it to another worker", seedID)
			}
		}
	}
	name := strings.TrimSpace(protocol.Deref(msg.Label))
	delegatedByChief := initiatingChiefSessionID != "" ||
		(operationID == "" && d.isChiefOfStaffSession(sourceSessionID))
	createdWorktreePath := ""
	operationWorktreePath := ""
	if existing := d.store.Get(sessionID); existing != nil {
		if name != "" && existing.Label != name {
			d.store.UpdateSessionLabel(sessionID, name)
			existing.Label = name
		}
		var watch *launchWatch
		if msg.Handover != nil {
			seedID = strings.TrimSpace(msg.Handover.SeedID)
		} else if bound, ok := d.gardenDispatchCrown(sessionID); ok {
			seedID = bound
		}
		tend := func() error {
			inspection, err := d.requireCheckout(protocol.Deref(msg.Host), existing.Directory, nil)
			if err != nil {
				return err
			}
			observed := d.delegationExecution(sessionID, protocol.Deref(msg.Host), agent, inspection)
			return d.tendDelegation(protection, msg, handover, operationID, sessionID, sourceSessionID, seedID, existing.Directory, agent, observed, delegatedByChief, existing.ProfileID)
		}
		pausepoint.At(pausepoint.DelegationLaunchRecovering)
		runtimeSurvives, err := d.delegatedRuntimeSurvives(protection.Context(), sessionID)
		if err != nil {
			return nil, fmt.Errorf("recover delegated session runtime: %w", err)
		}
		recovered := d.takeRecoveredLaunch(sessionID)
		if runtimeSurvives || recovered != nil && recovered.settled() {
			watch = recovered
			if err := tend(); err != nil {
				return nil, err
			}
			d.finishDelegatedLaunch(sessionID)
		} else {
			if operationID != "" {
				_ = d.store.UpdateDelegationOperation(operationID, protocol.DelegationOperationStatePreparing,
					"recovering delegated runtime", existing.ProfileID, "", existing.Directory, nil, nil, d.clock.Wall())
			}
			watch = d.watchLaunch(sessionID)
			var err error
			if d.isSessionLaunching(sessionID) {
				err = d.resumeDelegatedLaunchProtected(protection, sessionID, tend)
			} else if start, admitErr := d.admitRecordedStart(protection.Context(), existing, existing.Directory); admitErr != nil {
				err = admitErr
			} else {
				_, err = d.spawnDelegatedRuntimeProtected(protection, msg, sessionID, existing.ProfileID, nil, start, existing.Label, agent, kind, model, effort, seedID, cmp.Or(msg.SeedTitle, existing.Label), guidance, tend)
			}
			if err != nil {
				d.forgetLaunchWatch(sessionID, watch)
				return nil, fmt.Errorf("recover delegated session runtime: %w", err)
			}
		}
		if operationID != "" {
			worktreePath := ""
			if msg.Worktree != nil {
				worktreePath = existing.Directory
			}
			_ = d.store.UpdateDelegationOperation(operationID, protocol.DelegationOperationStatePreparing,
				"recovered delegated session", existing.ProfileID, "", worktreePath, nil, nil, d.clock.Wall())
		}
		result := d.completedDelegationResult(existing, worktreeOwned)
		result.SeedID, result.Agent, result.Model, result.Effort = seedID, agent, model, effort
		if handover != nil && protocol.TrimID(msg.PreviousTenderSession) != "" {
			result.PredecessorSessionID = protocol.Ptr(protocol.TrimID(msg.PreviousTenderSession))
		}
		if resolved != nil {
			result.Role = protocol.Ptr(resolved.RoleName)
		}
		if watch != nil {
			if err := d.confirmDelegatedLaunch(protection.Context(), operationID, sessionID, agent, watch, result); err != nil {
				return nil, err
			}
		}
		return result, nil
	}

	profile, placement, err := d.delegationDestination(source, protocol.Deref(msg.Desktop), protocol.Deref(msg.ProfileID))
	if err != nil {
		return nil, err
	}
	directory := msg.Inspection.Cwd
	if name != "" {
		if err := d.validateDelegationName(name, placement); err != nil {
			return nil, err
		}
	}
	if msg.Worktree != nil {
		worktreePath, created, createErr := d.createDelegationWorktree(protection, msg, operationID, ownedWorktreePath, worktreeToken)
		if createErr != nil {
			if operationID != "" && worktreePath != "" {
				if recordErr := d.store.UpdateDelegationOperation(operationID, protocol.DelegationOperationStatePreparing,
					"worktree creation failed after creating "+worktreePath, "", "", worktreePath, nil, nil, d.clock.Wall()); recordErr != nil {
					return nil, fmt.Errorf("%w; record actual worktree path %s: %v", createErr, worktreePath, recordErr)
				}
			}
			return nil, createErr
		}
		if created {
			createdWorktreePath = worktreePath
		}
		directory = worktreePath
		if msg.Inspection.RepositorySubdir != "" {
			directory = filepath.Join(worktreePath, msg.Inspection.RepositorySubdir)
		}
		operationWorktreePath = worktreePath
	}
	d.home.delegationCheckoutMu.Lock()
	checkoutLocked := true
	defer func() {
		if checkoutLocked {
			d.home.delegationCheckoutMu.Unlock()
		}
	}()
	var predecessorID protocol.SessionID
	if handover != nil {
		predecessorID = protocol.TrimID(msg.PreviousTenderSession)
	}
	start, occupants, err := d.admitDelegationCheckout(sessionID, protocol.Deref(msg.Host), directory, string(predecessorID), string(sessionID))
	if err != nil {
		return nil, err
	}
	inspection := start.Inspection()
	directory = inspection.Cwd
	if len(occupants) > 0 && !protocol.Deref(msg.AllowWorktreeReuse) {
		return nil, fmt.Errorf("checkout %s is used by %s; pass --allow-worktree-reuse only when sharing it is intentional", inspection.RepoRoot, d.occupantsAsSeenIn(protocol.Deref(msg.ProfileID), occupants))
	}

	if name == "" {
		name, err = d.derivedDelegationName(msg.SeedTitle, directory, placement)
		if err != nil {
			return nil, err
		}
	}
	seedTitle := cmp.Or(msg.SeedTitle, name)
	if handover != nil {
		seedID = strings.TrimSpace(msg.Handover.SeedID)
	}
	observed := d.delegationExecution(sessionID, protocol.Deref(msg.Host), agent, inspection)
	tend := func() error {
		return d.tendDelegation(protection, msg, handover, operationID, sessionID, sourceSessionID, seedID, directory, agent, observed, delegatedByChief, profile.ID)
	}
	if operationID != "" {
		if err := d.store.UpdateDelegationOperation(operationID, protocol.DelegationOperationStatePreparing,
			"assembling the session", profile.ID, "", operationWorktreePath, nil, nil, d.clock.Wall()); err != nil {
			return nil, err
		}
	}

	watch := d.watchLaunch(sessionID)
	pausepoint.At(pausepoint.DelegationSpawning)
	spawned, err := d.spawnDelegatedRuntimeProtected(protection, msg, sessionID, profile.ID, placement, start, name, agent, kind, model, effort, seedID, seedTitle, guidance, tend)
	if err != nil {
		d.forgetLaunchWatch(sessionID, watch)
		return nil, fmt.Errorf("spawn delegated session: %w", err)
	}

	session := d.store.Get(sessionID)
	if session == nil {
		return nil, fmt.Errorf("delegated session was not persisted")
	}
	d.home.delegationCheckoutMu.Unlock()
	checkoutLocked = false
	if operationID != "" {
		_ = d.store.UpdateDelegationOperation(operationID, protocol.DelegationOperationStatePreparing,
			"delegated session bound", profile.ID, "", operationWorktreePath, nil, nil, d.clock.Wall())
	}
	result := &protocol.DelegateResult{
		SeedID:    seedID,
		SessionID: session.ID,
		ProfileID: protocol.Ptr(profile.ID),
		Directory: session.Directory,
		Checkout:  "reused",
		Agent:     agent,
		Model:     model,
		Effort:    effort,
	}
	if spawned.paneID != "" {
		result.DesktopID = protocol.Ptr(spawned.desktopID)
		result.PaneID = protocol.Ptr(spawned.paneID)
	}
	if predecessorID != "" {
		result.PredecessorSessionID = protocol.Ptr(predecessorID)
	}
	if resolved != nil {
		result.Role = protocol.Ptr(resolved.RoleName)
	}
	if createdWorktreePath != "" {
		result.WorktreeCreated = protocol.Ptr(true)
		result.Checkout = "created"
	}
	if session.Branch != nil && strings.TrimSpace(*session.Branch) != "" {
		result.Branch = protocol.Ptr(strings.TrimSpace(*session.Branch))
	}
	if err := d.confirmDelegatedLaunch(protection.Context(), operationID, sessionID, agent, watch, result); err != nil {
		return nil, err
	}
	return result, nil
}

func (d *Daemon) tendDelegation(protection foregroundCleanupProtection, msg *resolvedDelegationLaunch, handover *seedHandoverPlan, operationID string, sessionID, sourceSessionID protocol.SessionID, seedID, directory, agent string, observed garden.Execution, fromChief bool, profileID string) error {
	if handover == nil {
		if _, err := d.tendDelegatedSeedProtected(protection, operationID, sessionID, sourceSessionID, msg.By, seedID, observed, fromChief, profileID); err != nil {
			return err
		}
	} else if !handover.alreadyBound {
		if _, err := d.bindSeedHandoverProtected(protection, msg, operationID, sessionID, directory, agent, observed, fromChief); err != nil {
			return fmt.Errorf("bind seed handover: %w", err)
		}
	}
	crashpoint.At(crashAfterDelegatedSeedTended)
	return d.saveDelegationAuthorization(msg, seedID)
}

func (d *Daemon) delegatedRuntimeSurvives(ctx context.Context, sessionID protocol.SessionID) (bool, error) {
	if d.chat(d.store.Get(sessionID)) || d.sessionHost(sessionID) == "" && !d.isSessionLaunching(sessionID) {
		return d.sessionHasLiveWorker(sessionID), nil
	}
	for _, terminal := range d.terminalsOf(sessionID) {
		if running, err := d.launchedTerminalRunning(ctx, sessionID, terminal); err != nil || running {
			return running, err
		}
	}
	return false, nil
}

func (d *Daemon) finishDelegatedLaunch(sessionID protocol.SessionID) {
	lease := d.lockSessionLifecycle(sessionID)
	defer lease.unlock()
	d.finishStartedLaunch(sessionID)
}

func (d *Daemon) resumeDelegatedLaunchProtected(protection foregroundCleanupProtection, sessionID protocol.SessionID, tend func() error) error {
	_, request, err := d.storedLaunchRequest(sessionID)
	if err != nil {
		return err
	}
	ctx, end, ok := d.tryResumeSessionLaunch(d.life.Context(), sessionID)
	if !ok {
		return fmt.Errorf("the launch of session %s is already running", sessionID)
	}
	defer end()
	msg, policy := request.resumed()
	policy.launchCtx, policy.endLaunch, policy.beforeTerminal = ctx, end, tend
	placed, rejection := d.runSpawnPipelineProtected(protection, msg, policy)
	placed.launch.finish()
	return rejection.reason()
}

func (d *Daemon) delegationDestination(source *protocol.Session, desktopRef string, requestedProfile ...string) (profiles.Profile, *launchPlacement, error) {
	var profile profiles.Profile
	var beside *launchPlacement
	var err error
	if source == nil {
		if profile, err = d.resolveGardenProfile("", firstProfile(requestedProfile), ""); err != nil {
			return profiles.Profile{}, nil, fmt.Errorf("resolve the profile for a delegation without a source session: %w", err)
		}
	} else {
		if profile, err = d.liveLaunchProfile(source.ProfileID); err != nil {
			return profiles.Profile{}, nil, fmt.Errorf("source session %s: %w", source.ID, err)
		}
		if pinned := firstProfile(requestedProfile); pinned != "" && pinned != profile.ID {
			owner, _ := d.store.GetProfile(pinned)
			return profiles.Profile{}, nil, fmt.Errorf("delegation was accepted in profile %q; source session %s belongs to profile %q now", owner.Name, source.ID, profile.Name)
		}
		beside = d.placementBeside(source.ID)
	}
	if strings.TrimSpace(desktopRef) == "" {
		if beside == nil {
			desktop, err := d.store.LaunchDesktop(profile.ID, "")
			if err != nil {
				return profiles.Profile{}, nil, err
			}
			beside = &launchPlacement{desktopID: desktop.ID, direction: layouttree.DirectionVertical}
		}
		return profile, beside, nil
	}
	desktopID, err := d.resolveDesktopTarget(profile, desktopRef)
	if err != nil {
		return profiles.Profile{}, nil, fmt.Errorf("--desktop: %w", err)
	}
	if beside != nil && beside.desktopID == desktopID {
		return profile, beside, nil
	}
	return profile, &launchPlacement{desktopID: desktopID, direction: layouttree.DirectionVertical}, nil
}

func (d *Daemon) confirmDelegatedLaunch(ctx context.Context, operationID string, sessionID protocol.SessionID, agent string, watch *launchWatch, result *protocol.DelegateResult) error {
	if operationID != "" {
		_ = d.store.UpdateDelegationOperation(operationID, protocol.DelegationOperationStatePreparing,
			fmt.Sprintf("waiting for %s's first turn", agent), "", "", "", nil, nil, d.clock.Wall())
	}
	holdAgain := stepclock.LetGo(ctx)
	outcome := d.awaitDelegatedLaunch(sessionID, watch)
	holdAgain()
	if outcome.interrupted {
		return errDelegationInterrupted
	}
	if outcome.exit != nil {
		seedID, _ := d.gardenDispatchCrown(sessionID)
		d.noteDelegatedExitOnSeed(seedID, agent, sessionID, outcome.exit)
		return launchExitError(agent, sessionID, outcome.exit)
	}
	if outcome.unconfirmed != "" {
		result.FirstTurnUnconfirmed = protocol.Ptr(d.noteDelegatedStallOnSeed(agent, sessionID, outcome.unconfirmed))
	}
	if !outcome.startedAt.IsZero() {
		result.FirstTurnAt = protocol.Ptr(outcome.startedAt.UTC().Format(time.RFC3339Nano))
	}
	return nil
}

func (d *Daemon) completedDelegationResult(session *protocol.Session, worktreeCreated bool) *protocol.DelegateResult {
	result := &protocol.DelegateResult{SessionID: session.ID, ProfileID: protocol.Ptr(session.ProfileID), Directory: session.Directory, Checkout: "reused", Agent: session.Agent}
	if worktreeCreated {
		result.WorktreeCreated = protocol.Ptr(true)
		result.Checkout = "created"
	}
	if branch := strings.TrimSpace(protocol.Deref(session.Branch)); branch != "" {
		result.Branch = protocol.Ptr(branch)
	}
	if placement, placed, err := d.store.SessionPlacement(session.ID); err == nil && placed {
		result.DesktopID = protocol.Ptr(placement.DesktopID)
		result.PaneID = protocol.Ptr(placement.PaneID)
	}
	return result
}

func (d *Daemon) delegatedSeedPrompt(profileID, seedID, seedTitle, guidance string, tools bool, msg *resolvedDelegationLaunch) (string, error) {
	checkIDs, err := d.seedCheckIDs(profileID, seedID)
	if err != nil {
		return "", err
	}
	opening := prompts.RenderText("delegation", "brief", prompts.Values{"seed_id": seedID, "seed_title": seedTitle, "check_ids": checkIDs, "agent_tools": strconv.FormatBool(tools)})
	if guidance != "" {
		opening = prompts.DelegationOpeningWithGuidance(opening, guidance)
	}
	if seedID == "" {
		return opening, nil
	}
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return "", err
	}
	granted := seed.Authorization
	if words := strings.TrimSpace(msg.Authorization); words != "" && granted.Words() != words {
		granted = &garden.Authorization{Text: words, SetBy: msg.By}
	}
	if granted.Words() == "" {
		return opening, nil
	}
	line := prompts.RenderText("delegation", "authorization", prompts.Values{
		"authorization": granted.Text, "set_by": d.authorizationSetterName(*granted),
	})
	return opening + "\n\n" + line, nil
}

func (d *Daemon) saveDelegationAuthorization(msg *resolvedDelegationLaunch, seedID string) error {
	return d.saveSeedAuthorization(seedID, msg.Authorization, msg.By, protocol.TrimID(protocol.Deref(msg.SourceSessionID)))
}

func (d *Daemon) handleDelegate(call socketCall, msg *protocol.DelegateMessage) {
	ctx, conn, by, callerProfile := call.ctx, call.conn, call.by.Actor(), call.profile
	if callerProfile != "" && strings.TrimSpace(protocol.Deref(msg.ProfileID)) == "" {
		copied := *msg
		copied.ProfileID = protocol.Ptr(callerProfile)
		msg = &copied
	}
	operation, err := d.startDelegation(ctx, msg, by)
	if err != nil {
		d.sendError(conn, "delegate: "+err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{
		Ok:                  true,
		DelegationOperation: operation,
	})
}

func (d *Daemon) handleDelegateStatus(call socketCall, msg *protocol.DelegateStatusMessage) {
	conn, callerProfile := call.conn, call.profile
	operation, err := d.delegationStatus(msg, callerProfile, peerClosed(conn))
	if errors.Is(err, errCallerGone) {
		return
	}
	if err != nil {
		d.sendError(conn, "delegate status: "+err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, DelegationOperation: operation})
}

func (d *Daemon) delegatingProfile(selected string, msg *protocol.DelegateMessage) (string, error) {
	profile, err := d.resolveGardenProfile(protocol.Deref(msg.SourceSessionID), protocol.Deref(msg.ProfileID), selected)
	if err != nil || profile.ID == selected {
		return profile.ID, err
	}
	app, err := d.store.GetProfile(selected)
	if err != nil {
		return "", err
	}
	return "", fmt.Errorf("source session belongs to profile %q; app belongs to profile %q", profile.Name, app.Name)
}

func (d *Daemon) handleDelegateWS(call appCall, msg *protocol.DelegateMessage) {
	client := call.client
	profileID, err := d.delegatingProfile(call.profile, msg)
	if err != nil {
		d.sendToClient(client, protocol.DelegateResultMessage{Event: protocol.EventDelegateResult, RequestID: protocol.Ptr(msg.RequestID), Error: protocol.Ptr(err.Error())})
		return
	}
	msg.ProfileID = protocol.Ptr(profileID)
	operation, err := d.startDelegation(context.Background(), msg, client.caller)
	if err == nil {
		operation, err = d.awaitDelegationSettled(client.selectedProfile(), operation.OperationID, client.gone)
		if errors.Is(err, errCallerGone) {
			return
		}
		if errors.Is(err, errDaemonStopping) {
			d.sendCommandError(client, protocol.CmdDelegate, err.Error())
			return
		}
	}
	var result *protocol.DelegateResult
	if operation != nil {
		result = operation.Result
		if operation.State == protocol.DelegationOperationStateFailed && operation.Error != nil {
			err = fmt.Errorf("%s", protocol.Deref(operation.Error))
		}
	}
	response := protocol.DelegateResultMessage{
		Event:     protocol.EventDelegateResult,
		RequestID: protocol.Ptr(msg.RequestID),
		Success:   err == nil,
		Result:    result,
	}
	if err != nil {
		response.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, response)
}
