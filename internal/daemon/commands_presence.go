package daemon

import (
	"context"
	"slices"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) presenceCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"presence": command.Typed(d.runPresence),
	}
}

func (d *Daemon) runPresence(ctx context.Context, c command.Caller, a command.PresenceArgs) (any, error) {
	if c.Session == "" || a.SessionOnly {
		return protocol.PresenceResult{SessionID: c.Session, SeedIds: []string{}}, nil
	}
	if !d.enrollmentStatus().IsHome() {
		result, refusal := d.forwardCommand(ctx, c, "presence", nil)
		if refusal != nil {
			return nil, refusal
		}
		return result, nil
	}
	return d.presenceWithSeeds(c)
}

func (d *Daemon) presenceWithSeeds(c command.Caller) (protocol.PresenceResult, error) {
	result := protocol.PresenceResult{SessionID: c.Session, SeedIds: []string{}}
	if session := d.store.Get(c.Session); session != nil {
		if stake, ok := d.gardenDispatchCrown(c.Session); ok && stake != "" {
			if seed, _, err := d.readSeed(stake); err == nil && seed.ProfileID == session.ProfileID {
				result.SeedIds = append(result.SeedIds, stake)
			}
		}
	}
	tended, err := d.seedsTendedBy(c)
	if err != nil {
		return protocol.PresenceResult{}, err
	}
	for _, id := range tended {
		if !slices.Contains(result.SeedIds, id) {
			result.SeedIds = append(result.SeedIds, id)
		}
	}
	return result, nil
}

// seedsTendedBy lists the growing seeds the caller's session tends, by delegation or by claiming them.
func (d *Daemon) seedsTendedBy(c command.Caller) ([]string, error) {
	msg := seedListRequest{Cmd: cmdSeedList}
	msg.SourceSessionID, msg.ProfileID = gardenScope(c)
	if err := d.scoped(&msg, msg.Cmd); err != nil {
		return nil, err
	}
	listed, err := d.seedList(&msg)
	if err != nil {
		return nil, err
	}
	tended := []string{}
	for _, seed := range listed.Seeds {
		if seed.Tender != nil && protocol.Deref(seed.Tender.SessionID) == c.Session && seed.Status == garden.StatusGrowing {
			tended = append(tended, seed.ID)
		}
	}
	return tended, nil
}
