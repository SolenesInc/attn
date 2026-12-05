package daemon

import (
	"cmp"
	"context"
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
// busy of every machine (D19, D20, D27). The scans the pick read come back in found, for the placement there.
func (d *Daemon) routeRepository(ctx context.Context, id git.Identity) (string, foundRepository, error) {
	found := foundRepository{Identity: id, Scans: map[string]protocol.RepositoryScan{}}
	if pin, err := d.repositoryPin(id); err != nil || pin != "" {
		return pin, found, err
	}
	readings, err := d.machineReadings()
	if err != nil {
		return "", found, err
	}
	if len(readings) == 1 {
		return readings[0].ID, found, nil
	}
	ctx, stop := d.answeringWithin(ctx, routedPickTimer, routedPickWithin)
	defer stop()
	scanned := d.scanAnswering(ctx, readings)
	d.answerVitals(ctx, readings, true)
	found.Scans = scanned()
	host, err := pickMachine(readings, found, d.here().ID())
	return host, found, err
}

type machineScan struct {
	host string
	scan protocol.RepositoryScan
	err  error
}

// scanAnswering asks every machine of readings that can answer for its clones at once. Its result waits for the
// scans and holds each one that answered before ctx ended.
func (d *Daemon) scanAnswering(ctx context.Context, readings []protocol.MachineReading) func() map[string]protocol.RepositoryScan {
	answers := make(chan machineScan, len(readings))
	pending := 0
	for _, reading := range readings {
		if reading.Reach != protocol.MachineReachHere && reading.Reach != protocol.MachineReachReachable {
			continue
		}
		host := reading.ID
		if d.life.Go("repositoryScan", func() {
			scan, err := d.scanMachine(ctx, host)
			answers <- machineScan{host: host, scan: scan, err: err}
		}) {
			pending++
		}
	}
	return func() map[string]protocol.RepositoryScan {
		scans := map[string]protocol.RepositoryScan{}
		for range pending {
			var answer machineScan
			select {
			case answer = <-answers:
			case <-ctx.Done():
				select {
				case answer = <-answers:
				default:
					return scans
				}
			}
			if answer.err == nil {
				scans[answer.host] = answer.scan
			}
		}
		return scans
	}
}

// pickMachine is the machine of readings a routed start of found goes to: of those whose vitals and clones both
// answered and that are not strained, the one with the fewest agents per core, then one that holds a clone, then the home, then the one with the
// most memory available.
func pickMachine(readings []protocol.MachineReading, found foundRepository, home string) (string, error) {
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
			dropped = append(dropped, fmt.Sprintf("%s did not list its clones within %s", reading.Name, routedPickWithin))
			continue
		}
		clones, _ := clonesOf(scan, found.Identity)
		load := float64(reading.Agents.Live) / float64(max(reading.Vitals.Capacity.Cores, 1))
		candidates = append(candidates, candidate{reading: reading, load: load, clone: len(clones) > 0})
	}
	if len(candidates) == 0 {
		return "", fmt.Errorf("no machine can start %s: %s", found.Identity, strings.Join(dropped, "; "))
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
			first(a.reading.ID == home, b.reading.ID == home),
			cmp.Compare(b.reading.Vitals.MemoryAvailable, a.reading.Vitals.MemoryAvailable),
		)
	})
	return picked.reading.ID, nil
}
