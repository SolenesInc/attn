package daemon

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

// routedPickWithin is how long a routed start waits for the machines' readings and clone scans before it picks
// among those that answered. Measured 2026-12-05, a home on oma with outposts ai-sandbox and attn-linux: spawn_session
// to the stored session took 32-82 ms over 14 runs with every machine answering, and 1.01-1.04 s with one stalled.
const routedPickWithin = time.Second

const routedPickTimer stepclock.Name = "routed-pick"

// routeRepository is the machine a start that names id and no machine goes to: the repository's pin, or the least
// busy machine of pool that can start the agent (D19, D20, D27). pool holds machine ids, and nil means every machine.
// offers says whether a machine can start the agent, and is nil for a terminal, which every machine can. A tie after
// clones goes to tieTo. The scans the pick read come back in found, for the placement there, with the pick's reason
// and the reservation that counts the start on its machine until it is released.
func (d *Daemon) routeRepository(ctx context.Context, id git.Identity, offers func(ctx context.Context, host string) error, pool []string, tieTo string) (routedPick, error) {
	found := foundRepository{Identity: id, Scans: map[string]protocol.RepositoryScan{}}
	if pin, err := d.repositoryPin(id); err != nil || pin != "" {
		return routedPick{host: pin, found: found, reason: "the repository is pinned there"}, err
	}
	readings, err := d.machineReadings()
	if err != nil {
		return routedPick{found: found}, err
	}
	if pool != nil {
		readings = slices.DeleteFunc(readings, func(r protocol.MachineReading) bool { return !slices.Contains(pool, r.ID) })
	}
	switch len(readings) {
	case 0:
		return routedPick{found: found}, errors.New("the pool holds no machine")
	case 1:
		return routedPick{host: readings[0].ID, found: found, reason: "the only machine of its pool"}, nil
	}
	ctx, stop := d.answeringWithin(ctx, routedPickTimer, routedPickWithin)
	defer stop()
	scanned := askMachines(d, ctx, readings, "repositoryScan", d.scanMachine)
	offering := func() map[string]machineAnswer[struct{}] { return nil }
	if offers != nil {
		offering = askMachines(d, ctx, readings, "agentOffer", func(ctx context.Context, host string) (struct{}, error) {
			return struct{}{}, offers(ctx, host)
		})
	}
	d.answerVitals(ctx, readings, true)
	for host, scan := range scanned() {
		if scan.err == nil {
			found.Scans[host] = scan.value
		}
	}
	offered := offering()
	d.routingMu.Lock()
	defer d.routingMu.Unlock()
	inFlight := d.startsInFlightLocked()
	for i := range readings {
		readings[i].Agents.Live += inFlight[readings[i].ID]
	}
	host, reason, err := pickMachine(readings, found, offers != nil, offered, tieTo)
	if err != nil {
		return routedPick{found: found}, err
	}
	return routedPick{host: host, found: found, reason: reason, reservation: d.reserveStartLocked(host)}, nil
}

func agentsPerCores(reading protocol.MachineReading) string {
	agents := "agents"
	if reading.Agents.Live == 1 {
		agents = "agent"
	}
	return fmt.Sprintf("%d %s on %d cores", reading.Agents.Live, agents, reading.Vitals.Capacity.Cores)
}

type routedPick struct {
	host        string
	found       foundRepository
	reason      string
	reservation *startReservation
}

type machineAnswer[T any] struct {
	value T
	err   error
}

// askMachines asks every machine of readings that can answer, all at once. Its result waits for the answers and holds
// each one that came before ctx ended.
func askMachines[T any](d *Daemon, ctx context.Context, readings []protocol.MachineReading, name string, ask func(ctx context.Context, host string) (T, error)) func() map[string]machineAnswer[T] {
	type reply struct {
		host   string
		answer machineAnswer[T]
	}
	replies := make(chan reply, len(readings))
	pending := 0
	for _, reading := range readings {
		if reading.Reach != protocol.MachineReachHere && reading.Reach != protocol.MachineReachReachable {
			continue
		}
		host := reading.ID
		if d.life.Go(name, func() {
			value, err := ask(ctx, host)
			replies <- reply{host: host, answer: machineAnswer[T]{value: value, err: err}}
		}) {
			pending++
		}
	}
	return func() map[string]machineAnswer[T] {
		answers := map[string]machineAnswer[T]{}
		for range pending {
			var got reply
			select {
			case got = <-replies:
			case <-ctx.Done():
				select {
				case got = <-replies:
				default:
					return answers
				}
			}
			answers[got.host] = got.answer
		}
		return answers
	}
}

// scanAnswering asks every machine of readings that can answer for its clones at once. Its result waits for the
// scans and holds each answer that came before ctx ended, and the machines whose scan was still running then.
func (d *Daemon) scanAnswering(ctx context.Context, readings []protocol.MachineReading) func() (map[string]machineAnswer[protocol.RepositoryScan], []string) {
	asked := askMachines(d, ctx, readings, "repositoryScan", d.scanMachine)
	return func() (map[string]machineAnswer[protocol.RepositoryScan], []string) {
		answers := asked()
		listing := []string{}
		for _, reading := range readings {
			answer, answered := answers[reading.ID]
			if answered && ctx.Err() != nil && errors.Is(answer.err, context.Cause(ctx)) {
				delete(answers, reading.ID)
				answered = false
			}
			if !answered && (reading.Reach == protocol.MachineReachHere || reading.Reach == protocol.MachineReachReachable) {
				listing = append(listing, reading.ID)
			}
		}
		return answers, listing
	}
}

// pickMachine is the machine of readings a routed start of found goes to: of those whose vitals and clones both
// answered, that are not strained and, when filtered, that offer the start's agent, the one with the fewest agents per
// core, then one that holds a clone, then tieTo, then the one with the most memory available. The reason names the
// pick's agents and cores and why each other machine was left out.
func pickMachine(readings []protocol.MachineReading, found foundRepository, filtered bool, offering map[string]machineAnswer[struct{}], tieTo string) (string, string, error) {
	type candidate struct {
		reading protocol.MachineReading
		load    float64
		clone   bool
	}
	var candidates []candidate
	var dropped []string
	for _, reading := range readings {
		if reading.Vitals == nil || reading.Health == protocol.MachineHealthUnreachable || reading.Health == protocol.MachineHealthStrained {
			dropped = append(dropped, fmt.Sprintf("%s is %s: %s", reading.Name, reading.Health, protocol.Deref(reading.Reason)))
			continue
		}
		scan, scanned := found.Scans[reading.ID]
		if !scanned {
			dropped = append(dropped, reading.Name+" did not list its clones")
			continue
		}
		if offer, answered := offering[reading.ID]; filtered && (!answered || offer.err != nil) {
			dropped = append(dropped, fmt.Sprintf("%s cannot start the agent: %v", reading.Name, cmp.Or(offer.err, errors.New("it did not answer"))))
			continue
		}
		clones, _ := clonesOf(scan, found.Identity)
		load := float64(reading.Agents.Live) / float64(max(reading.Vitals.Capacity.Cores, 1))
		candidates = append(candidates, candidate{reading: reading, load: load, clone: len(clones) > 0})
	}
	if len(candidates) == 0 {
		return "", "", fmt.Errorf("no machine can start %s: %s", found.Identity, strings.Join(dropped, "; "))
	}
	first := func(a, b bool) int {
		switch {
		case a == b:
			return 0
		case a:
			return -1
		}
		return 1
	}
	picked := slices.MinFunc(candidates, func(a, b candidate) int {
		return cmp.Or(
			cmp.Compare(a.load, b.load),
			first(a.clone, b.clone),
			first(a.reading.ID == tieTo, b.reading.ID == tieTo),
			cmp.Compare(b.reading.Vitals.MemoryAvailable, a.reading.Vitals.MemoryAvailable),
		)
	})
	reason := agentsPerCores(picked.reading)
	for _, other := range candidates {
		if other.reading.ID != picked.reading.ID {
			reason += fmt.Sprintf(". %s has %s", other.reading.Name, agentsPerCores(other.reading))
		}
	}
	for _, why := range dropped {
		reason += ". " + why
	}
	return picked.reading.ID, reason, nil
}
