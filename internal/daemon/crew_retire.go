package daemon

import (
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

type errRetiredMember struct{ name string }

func (e errRetiredMember) Error() string { return protocol.CLIText(e.Mentioned()) }

func (e errRetiredMember) Mentioned() string {
	return fmt.Sprintf("%s is retired; {attn crew restore %s} brings them back", e.name, e.name)
}

func (e errRetiredMember) Refusal() protocol.Refusal { return protocol.RefusalConflict }

func retiredMemberError(member crew.Member) error { return errRetiredMember{name: member.Name} }

func (d *Daemon) retiredCrewMember(key string) (crew.Member, bool) {
	if key == "" {
		return crew.Member{}, false
	}
	member, _, err := d.crewMember(key)
	return member, err == nil && member.Retired
}

func (d *Daemon) retireCrewMember(member crew.Member) (*protocol.CrewRetireResult, error) {
	if err := chiefRefusesRetire(member); err != nil {
		return nil, err
	}
	d.home.crewStartMu.Lock()
	retirement, err := d.store.RetireCrewMember(member.Key, time.Now(), store.CrewRetireFacts{
		Updated:   FactCrewUpdated,
		AskClosed: FactAskClosed,
	})
	d.home.crewStartMu.Unlock()
	if err != nil {
		return nil, err
	}
	d.cleanupClosedAsks(retirement.ClosedAsks)
	d.announceCommitted()
	result := &protocol.CrewRetireResult{AlreadyRetired: retirement.AlreadyRetired, ClosedAsks: append([]string{}, retirement.ClosedAsks...)}
	stopped, err := d.stopMemberPullRequestWatches(member.Key)
	if err != nil {
		return nil, err
	}
	result.RemovedWatches = retirement.RemovedWatches + stopped
	if result.ReleasedSeeds, err = d.releaseRetiredClaims(member); err != nil {
		return nil, err
	}
	closed, err := d.crewClose(crewAsker{profileID: member.ProfileID}, crew.KeyRefPrefix+member.ID)
	if err != nil {
		return nil, err
	}
	if !closed.AlreadyClosed {
		result.Close = closed
	}
	attempt, err := d.store.InboxAttempt(who.Member(member.Key).Address())
	if err != nil {
		return nil, err
	}
	result.Unread = attempt.Unread
	retired, doc, err := d.crewMember(member.ID)
	if err != nil {
		return nil, err
	}
	result.Member = d.crewMemberWire(retired, doc.Rev)
	return result, nil
}

func (d *Daemon) stopMemberPullRequestWatches(key who.MemberKey) (int, error) {
	address := who.Member(key).Address()
	stopped := 0
	for _, watch := range d.store.PullRequestWatches() {
		if watch.To != address {
			continue
		}
		changed, err := d.store.StopPullRequestWatch(address, watch.PRID)
		if err != nil {
			return stopped, fmt.Errorf("stop watching pull request %s: %w", watch.PRID, err)
		}
		if changed {
			stopped++
			d.publishSessionPullRequestMembershipChanged(watch.PRID, string(watch.SessionID))
		}
	}
	return stopped, nil
}

func (d *Daemon) releaseRetiredClaims(member crew.Member) ([]string, error) {
	read, err := d.readGarden(member.ProfileID)
	if err != nil {
		return nil, err
	}
	released := []string{}
	for _, seed := range garden.Held(read.seeds, member.Key) {
		if seed.Status != garden.StatusGrowing {
			continue
		}
		if _, _, err := d.applySeedTransition(seed.ID, garden.VerbReplant, garden.Ask{Actor: who.Attn(), Force: true}); err != nil {
			return released, fmt.Errorf("release %s: %w", seed.ID, err)
		}
		if _, err := d.appendSeedNote(seed.ID, fmt.Sprintf("%s was retired, so attn released their claim.", member.Name), who.Attn(), "", nil, false, ""); err != nil {
			return released, fmt.Errorf("note the release of %s: %w", seed.ID, err)
		}
		released = append(released, seed.ID)
	}
	return released, nil
}
