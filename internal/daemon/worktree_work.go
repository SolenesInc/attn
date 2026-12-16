package daemon

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
)

type machineWork struct {
	uses       []sessionUse
	live       []liveSession
	executions []normalizedExecution
}

type sessionUse struct {
	profile   string
	directory string
	lastAt    time.Time
}

type liveSession struct {
	id        string
	directory normalizedPath
	lastSeen  time.Time
}

func (d *Daemon) workOnThisMachine(ctx context.Context) (machineWork, error) {
	answer, err := Call[protocol.WorktreeWork](ctx, d.router(), protocol.WorktreeWorkMessage{Cmd: protocol.CmdWorktreeWork})
	if err != nil {
		return machineWork{}, fmt.Errorf("reading where attn worked from the home: %w", err)
	}
	local := localMachine()
	work := machineWork{
		uses:       make([]sessionUse, 0, len(answer.SessionUses)),
		live:       make([]liveSession, 0, len(answer.LiveSessions)),
		executions: make([]normalizedExecution, 0, len(answer.SeedExecutions)),
	}
	for _, use := range answer.SessionUses {
		work.uses = append(work.uses, sessionUse{profile: use.ProfileID, directory: use.Directory, lastAt: parseWireTime(use.LastAt)})
	}
	for _, session := range answer.LiveSessions {
		directory := local.normalize(session.Directory)
		if directory.Empty() {
			continue
		}
		work.live = append(work.live, liveSession{id: session.ID, directory: directory, lastSeen: parseWireTime(session.LastSeen)})
	}
	for _, execution := range answer.SeedExecutions {
		place := local
		if !execution.MachineKnown {
			place = unknownMachine
		}
		work.executions = append(work.executions, normalizedExecution{
			cwd:            place.normalize(execution.Cwd),
			repositoryRoot: place.normalize(execution.RepositoryRoot),
			branch:         strings.TrimSpace(execution.Branch),
		})
	}
	return work, nil
}

func parseWireTime(raw *string) time.Time {
	at, err := time.Parse(time.RFC3339Nano, protocol.Deref(raw))
	if err != nil {
		return time.Time{}
	}
	return at
}

func wireTime(at time.Time) *string {
	if at.IsZero() {
		return nil
	}
	return protocol.Ptr(at.UTC().Format(time.RFC3339Nano))
}

func (d *Daemon) worktreeWorkHere(ctx context.Context, _ protocol.WorktreeWorkMessage) (protocol.WorktreeWork, error) {
	target := d.originPlace(ctx)
	work := protocol.WorktreeWork{
		SessionUses:    []protocol.WorktreeSessionUse{},
		LiveSessions:   []protocol.WorktreeLiveSession{},
		SeedExecutions: []protocol.WorktreeSeedExecution{},
	}
	uses, err := d.store.SessionDirectoryUses()
	if err != nil {
		return protocol.WorktreeWork{}, fmt.Errorf("reading which sessions worked where: %w", err)
	}
	for _, use := range uses {
		if use.Directory != "" && d.machineFor(use.Host).SameAs(target) {
			work.SessionUses = append(work.SessionUses, protocol.WorktreeSessionUse{Directory: use.Directory, ProfileID: use.Profile, LastAt: wireTime(use.LastAt)})
		}
	}
	for _, session := range d.store.List("") {
		if session.Directory == "" || !d.machineOnWire(session.Host).SameAs(target) {
			continue
		}
		live := protocol.WorktreeLiveSession{ID: string(session.ID), Directory: session.Directory}
		if seen, err := time.Parse(time.RFC3339, session.LastSeen); err == nil {
			live.LastSeen = wireTime(seen)
		}
		work.LiveSessions = append(work.LiveSessions, live)
	}
	err = d.eachSeedExecution(target, false, func(_ garden.Seed, place machine, execution garden.Execution) {
		work.SeedExecutions = append(work.SeedExecutions, protocol.WorktreeSeedExecution{
			Cwd:            execution.Cwd,
			RepositoryRoot: execution.RepositoryRoot,
			Branch:         execution.Branch,
			MachineKnown:   place.Known(),
		})
	})
	if err != nil {
		return protocol.WorktreeWork{}, err
	}
	return work, nil
}
