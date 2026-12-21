package daemon

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

func (d *Daemon) transferCrewBinding(memberID string, from protocol.SessionID, to protocol.SessionID) error {
	_, err := d.updateCrewMemberWith(memberID, func(member *crew.Member) (bool, error) {
		if member.BindingSession != from {
			return false, fmt.Errorf("%s's session is no longer %s; nothing was moved", member.Name, shortSessionID(from))
		}
		member.BindingSession = to
		return true, nil
	}, func() {
		d.invalidateGardenSeedParties("crew handoff")
	}, busFact(FactCrewBound, memberID))
	if err != nil {
		return err
	}
	d.logf("crew: %s's binding moved from session %s to %s", memberID, from, to)
	return nil
}

func (d *Daemon) crewMemberForSession(sessionID protocol.SessionID) (crew.Member, bool) {
	member, bound, err := d.boundCrewMember(sessionID)
	if err != nil {
		d.logf("crew: reading roster for session %s: %v", sessionID, err)
	}
	return member, bound
}

func (d *Daemon) boundCrewMember(sessionID protocol.SessionID) (crew.Member, bool, error) {
	if sessionID == "" || d.store == nil {
		return crew.Member{}, false, nil
	}
	members, _, err := d.readCrewMembers()
	if docstore.IsUndeclaredCollection(err) {
		return crew.Member{}, false, nil
	}
	if err != nil {
		return crew.Member{}, false, err
	}
	for _, member := range members {
		if member.BindingSession == sessionID {
			return member, true, nil
		}
	}
	return crew.Member{}, false, nil
}

func (d *Daemon) crewHandoff(sessionID protocol.SessionID, note string, retry bool) (*protocol.CrewHandoffResult, error) {
	d.home.crewStartMu.Lock()
	defer d.home.crewStartMu.Unlock()
	if sessionID == "" {
		return nil, fmt.Errorf("a handoff is filed by the member's own session; none was named (run from its terminal or pass --session)")
	}
	member, bound := d.crewMemberForSession(sessionID)
	if !bound {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "this session is not a crew member's session, so it has no letter to file. A crew handoff is a member's own letter to its successor; the note you write for whoever tends a piece of work next is `{attn seed note <id> -m \"…\" --handoff}`")
	}
	path, err := d.crewLetterForHandoff(member, sessionID, note, retry)
	if err != nil {
		return nil, err
	}
	return d.crewTurnover(member, sessionID, path)
}

func (d *Daemon) crewTurnover(member crew.Member, sessionID protocol.SessionID, path string) (*protocol.CrewHandoffResult, error) {
	result := &protocol.CrewHandoffResult{Member: member.ID, Name: member.Name, Path: path}
	teardown, err := d.prepareSessionTeardown(sessionID)
	if err != nil {
		return nil, fmt.Errorf("prepare %s's session to close: %w", member.Name, err)
	}
	if !d.crewSwitchDue(member, sessionID) {
		if err := d.closeCrewDay(sessionID, teardown); err != nil {
			d.cancelSessionTeardown(sessionID, teardown)
			return nil, err
		}
		d.logf("crew: %s is between sessions — session %s ended and no successor started", member.Name, sessionID)
		result.Outcome = protocol.Ptr(protocol.CrewDayCloseClosed)
		return result, nil
	}
	newSessionID, err := d.crewSwitchHarness(member, sessionID, teardown)
	if err != nil {
		d.logf("crew: %s's letter is filed but its successor did not start: %v", member.Name, err)
		result.SuccessorError = protocol.Ptr(err.Error())
		return result, nil
	}
	result.SessionID = protocol.Ptr(newSessionID)
	result.Outcome = protocol.Ptr(protocol.CrewDayCloseSuccessor)
	return result, nil
}

func (d *Daemon) crewSwitchDue(member crew.Member, sessionID protocol.SessionID) bool {
	session := d.store.Get(sessionID)
	return member.SwitchingSession == sessionID && !member.Retired && session != nil &&
		!strings.EqualFold(strings.TrimSpace(session.Agent), member.Harness())
}

func (d *Daemon) crewLetterForHandoff(member crew.Member, sessionID protocol.SessionID, note string, retry bool) (string, error) {
	if err := d.requireCrewFiles(member); err != nil {
		return "", err
	}
	filedName, hasFiled := member.FiledLetterFor(sessionID)
	filed := filepath.Join(member.HomeDir(d.dataRoot), crew.HandoffsDirName, filedName)
	if retry {
		if !hasFiled {
			return "", protocol.Refuse(protocol.RefusalWrongState, "%s's session has filed no letter yet, so there is no turnover to retry — write one with `{attn handoff -m \"<your letter>\"}`", member.Name)
		}
		if err := d.validateCrewLetterPath(member, filed); err != nil {
			return "", err
		}
		if _, err := os.Stat(filed); err != nil {
			return "", protocol.Refuse(protocol.RefusalWrongState, "%s's filed letter is recorded at %s but is not readable there (%v); file this session's letter again with `{attn handoff -m \"<your letter>\"}`", member.Name, filed, err)
		}
		d.logf("crew: %s is retrying its turnover with the letter already filed at %s", member.Name, filed)
		return filed, nil
	}
	if err := crew.ValidateHandoffNote(note); err != nil {
		return "", err
	}
	if _, err := d.validateCrewHandoffsDir(member); err != nil {
		return "", err
	}
	path, err := crew.FileHandoff(member.HomeDir(d.dataRoot), member.ID, note, time.Now(), sessionID)
	if err != nil {
		return "", err
	}
	d.logf("crew: %s filed a letter at %s (%d bytes)", member.Name, path, len(note))
	if err := d.recordCrewLetter(member.ID, sessionID, path); err != nil {
		return "", err
	}
	return path, nil
}

func (d *Daemon) recordCrewLetter(memberID string, sessionID protocol.SessionID, path string) error {
	if _, err := d.updateCrewMember(memberID, func(member *crew.Member) (bool, error) {
		if member.BindingSession != sessionID {
			return false, nil
		}
		member.LetterFile = filepath.Base(path)
		member.LetterSession = sessionID
		if member.FirstDay != nil {
			member.FirstDay.PreviousChief = ""
		}
		return true, nil
	}); err != nil {
		d.logf("crew: recording %s's filed letter at %s: %v", memberID, path, err)
		return err
	}
	return nil
}

func (d *Daemon) crewSwitchHarness(member crew.Member, oldSessionID protocol.SessionID, teardown *sessionTeardown) (newSessionID protocol.SessionID, err error) {
	committed := false
	defer func() {
		if !committed {
			d.cancelSessionTeardown(oldSessionID, teardown)
		}
	}()
	if err := d.requireCrewFiles(member); err != nil {
		return "", err
	}
	if err := d.validateCrewWorkDirs(member); err != nil {
		return "", err
	}
	session := d.profileStore(member.ProfileID).GetSession(oldSessionID)
	if session == nil {
		return "", fmt.Errorf("session %s is no longer here", shortSessionID(oldSessionID))
	}
	launchDir, err := d.resolveCrewWorkDir(session.Directory)
	if err != nil {
		return "", fmt.Errorf("start %s's next session in %s: %w", member.Name, session.Directory, err)
	}
	successorID := protocol.SessionID(uuid.NewString())
	start, err := checkout.AdmitRecorded(string(successorID), d.admissionMachine(session.Host), launchDir)
	if err != nil {
		return "", fmt.Errorf("start %s's next session in %s: %w", member.Name, launchDir, err)
	}
	spawnMsg, policy := d.crewSuccessorSpawn(member, session, successorID, launchDir, start)
	newSessionID = spawnMsg.ID

	if err := d.transferCrewBinding(member.ID, oldSessionID, newSessionID); err != nil {
		return "", err
	}
	undoBinding := func() {
		if err := d.transferCrewBinding(member.ID, newSessionID, oldSessionID); err != nil {
			d.logf("crew: could not give %s's binding back to session %s: %v", member.Name, oldSessionID, err)
		}
	}

	if rejection := d.runSpawnPipeline(spawnMsg, policy); rejection != nil {
		undoBinding()
		return "", fmt.Errorf("start %s's next session: %w", member.Name, rejection.reason())
	}
	d.recordMemberSession(member.ID, newSessionID)

	if err := d.closeCrewDay(oldSessionID, teardown); err != nil {
		return newSessionID, fmt.Errorf("successor %s is running, but session %s could not close: %w", newSessionID, oldSessionID, err)
	}
	committed = true
	d.clearCrewSwitching(member.ID)
	d.announceBackgroundLaunch("crew", member.ID, newSessionID, member.Name+" handoff")
	d.logf("crew: %s switched to %s — session %s ended, session %s continues from its letter", member.Name, member.Harness(), oldSessionID, newSessionID)
	return newSessionID, nil
}

func (d *Daemon) crewSuccessorSpawn(member crew.Member, session *protocol.Session, successorID protocol.SessionID, launchDir string, start checkout.Admission) (*protocol.SpawnSessionMessage, internalSpawnPolicy) {
	cols, rows := d.crewSessionGeometry(session.ID)
	var spawnMsg *protocol.SpawnSessionMessage
	var policy internalSpawnPolicy
	if intent, ok := d.store.LaunchIntent(session.ID); ok {
		spawnMsg, policy = buildStoredIntentSpawn(session, intent, start, cols, rows)
	} else {
		d.logf("crew: no launch intent for %s's closing day; the successor launches with defaults", member.Name)
		spawnMsg = &protocol.SpawnSessionMessage{
			Cmd:       protocol.CmdSpawnSession,
			Cwd:       launchDir,
			Agent:     session.Agent,
			ProfileID: session.ProfileID,
			Label:     protocol.Ptr(member.Name),
			Cols:      cols,
			Rows:      rows,
		}
	}
	spawnMsg.Priority = session.Priority
	spawnMsg.ID = successorID
	spawnMsg.Label = protocol.Ptr(member.Name)
	spawnMsg.InitialPrompt = protocol.Ptr(prompts.RenderText("crew", "successor", nil))
	previousAgent := spawnMsg.Agent
	spawnMsg.Agent, spawnMsg.Kind = member.Harness(), protocol.Ptr(member.SessionKind())
	spawnMsg.Model = d.crewStartModel(member, spawnMsg.Agent, member.SessionKind())
	spawnMsg.Effort = d.crewStartEffort(member, spawnMsg.Agent, member.SessionKind())
	if !strings.EqualFold(previousAgent, spawnMsg.Agent) || session.Kind != member.SessionKind() {
		spawnMsg.Executable = nil
		policy.unattendedLaunch = launchcontract.UnattendedLaunchSpec{}
	}
	if launch := policy.unattendedLaunch; !launch.IsZero() &&
		(strings.TrimSpace(launch.Model) != strings.TrimSpace(protocol.Deref(spawnMsg.Model)) ||
			strings.TrimSpace(launch.Effort) != strings.TrimSpace(protocol.Deref(spawnMsg.Effort)) ||
			strings.TrimSpace(launch.Executable) != strings.TrimSpace(protocol.Deref(spawnMsg.Executable))) {
		policy.unattendedLaunch = launchcontract.UnattendedLaunchSpec{}
	}

	spawnMsg.ResumeSessionID = nil
	spawnMsg.Placement = nil
	policy.launchPlacement = d.placementBeside(session.ID)
	if policy.launchPlacement == nil {
		policy.launchPlacement = &launchPlacement{kind: "crew", itemID: member.ID}
	}
	if strings.TrimSpace(spawnMsg.Cwd) == "" {
		spawnMsg.Cwd = member.HomeDir(d.dataRoot)
	}
	return spawnMsg, policy
}

func (d *Daemon) crewSessionGeometry(sessionID protocol.SessionID) (int, int) {
	cols, rows := 80, 24
	provider, ok := d.ptyBackend.(ptybackend.SessionInfoProvider)
	if !ok {
		return cols, rows
	}
	info, err := provider.SessionInfo(context.Background(), d.primaryTerminal(sessionID))
	if err != nil {
		return cols, rows
	}
	if info.Cols > 0 {
		cols = int(info.Cols)
	}
	if info.Rows > 0 {
		rows = int(info.Rows)
	}
	return cols, rows
}

func (d *Daemon) closeCrewDay(sessionID protocol.SessionID, teardown *sessionTeardown) error {
	if err := d.commitSessionUnregister(sessionID, store.SessionClose{By: who.Attn(), Reason: "crew member closed its session"}); err != nil {
		return err
	}
	if teardown.session != nil {
		d.publishFact(FactSessionTerminated, string(teardown.session.ID), nil)
	}
	d.terminateSessionAsync(sessionID, syscall.SIGTERM, teardown)
	return nil
}

func (d *Daemon) handoffCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"handoff": command.Typed(func(_ context.Context, c command.Caller, a command.HandoffArgs) (any, error) {
			if a.Retry && strings.TrimSpace(a.Letter) != "" {
				return nil, command.Refuse(command.CodeLetterAndRetry, "{retry} finishes the handoff with the letter you already filed, so it takes no {letter}; drop one of the two")
			}
			result, err := d.crewHandoff(c.Session, a.Letter, a.Retry)
			if err != nil {
				return nil, fmt.Errorf("crew handoff: %w", err)
			}
			return result, nil
		}),
	}
}
