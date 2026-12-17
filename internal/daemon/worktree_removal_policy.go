package daemon

import (
	"fmt"
	"slices"
	"time"

	"github.com/victorarias/attn/internal/machinehealth"
	"github.com/victorarias/attn/internal/store"
)

// worktreeRecentUseFloor keeps work this recent on disk even when its volume runs low on space. Receipt (s-gapd6w,
// 2026-12-16): over 311 returns to 147 worktrees in Claude Code transcripts from 2026-11-04 to 2026-12-16, p95 of the
// idle time before a return was 3.4 days; 5.8% of returns came after more than 3 days and none after more than 14.
const worktreeRecentUseFloor = 3 * 24 * time.Hour

// worktreeReturnReserve is the free space bringing a removed worktree back needs above machinehealth.DiskFree.
// Receipt (s-gapd6w, 2026-12-16): an attn checkout is 77 MB, its pnpm install 32 MB and a cold cargo build of cli/
// 585 MB; machinehealth.DiskFree's receipt counts 1.7 GB for a cold build of attn on the Mac.
const worktreeReturnReserve = 2_000_000_000

const worktreeLowSpace = machinehealth.DiskFree + worktreeReturnReserve

type worktreeRemovalAction string

const (
	worktreeRemovalKeep     worktreeRemovalAction = "keep"
	worktreeRemovalIdle     worktreeRemovalAction = "idle"
	worktreeRemovalLowSpace worktreeRemovalAction = "low_space"
)

type worktreeRemovalCandidate struct {
	path    string
	volume  string
	lastUse time.Time
	holds   []worktreeHold
	measure func() (int64, error)
}

// worktreeHold is one reason a worktree stays, with the sweep status it records.
type worktreeHold struct {
	status store.WorktreeSweepStatus
	why    string
}

type worktreeVolumeSpace struct {
	free  uint64
	known bool
}

type worktreeRemovalDecision struct {
	path        string
	action      worktreeRemovalAction
	status      store.WorktreeSweepStatus
	reasons     []string
	lastUse     time.Time
	eligibleAt  time.Time
	reclaimable int64
	measured    bool
}

func planWorktreeRemovals(candidates []worktreeRemovalCandidate, volumes map[string]worktreeVolumeSpace, now time.Time, idleWindow time.Duration) []worktreeRemovalDecision {
	decisions := make([]worktreeRemovalDecision, len(candidates))
	projected := make(map[string]uint64, len(volumes))
	for volume, space := range volumes {
		if space.known {
			projected[volume] = space.free
		}
	}
	measure := func(i int) {
		size, err := candidates[i].measure()
		if err != nil {
			decisions[i].reasons = append(decisions[i].reasons, "its size could not be measured: "+err.Error())
			return
		}
		decisions[i].reclaimable, decisions[i].measured = size, true
	}
	var early []int
	for i, candidate := range candidates {
		idle := now.Sub(candidate.lastUse)
		decision := worktreeRemovalDecision{path: candidate.path, lastUse: candidate.lastUse, action: worktreeRemovalKeep}
		switch {
		case len(candidate.holds) > 0:
			decision.status = candidate.holds[0].status
			for _, hold := range candidate.holds {
				decision.reasons = append(decision.reasons, hold.why)
			}
		case candidate.lastUse.IsZero():
			decision.reasons = []string{"when it was last used is unknown"}
		case idle >= idleWindow:
			decision.action = worktreeRemovalIdle
			decision.reasons = []string{fmt.Sprintf("idle %s, past the %s idle window", idleDays(idle), idleDays(idleWindow))}
		default:
			decision.status = store.WorktreeSweepScheduled
			decision.eligibleAt = candidate.lastUse.Add(idleWindow)
			decision.reasons = []string{fmt.Sprintf("used %s ago; the idle window is %s", idleDays(idle), idleDays(idleWindow))}
			if idle >= worktreeRecentUseFloor {
				early = append(early, i)
			}
		}
		decisions[i] = decision
	}
	for i := range decisions {
		if decisions[i].action != worktreeRemovalIdle {
			continue
		}
		measure(i)
		if free, ok := projected[candidates[i].volume]; ok && decisions[i].measured {
			projected[candidates[i].volume] = free + uint64(decisions[i].reclaimable)
		}
	}
	slices.SortStableFunc(early, func(a, b int) int { return candidates[a].lastUse.Compare(candidates[b].lastUse) })
	for _, i := range early {
		volume := candidates[i].volume
		free, known := projected[volume]
		switch {
		case !known:
			decisions[i].reasons = append(decisions[i].reasons, "free space on its volume is unknown, so only the idle window applies")
			continue
		case free >= worktreeLowSpace:
			continue
		}
		measure(i)
		if !decisions[i].measured {
			continue
		}
		decisions[i].action = worktreeRemovalLowSpace
		decisions[i].eligibleAt = time.Time{}
		decisions[i].reasons = []string{fmt.Sprintf("idle %s while its volume has %s free, under %s", idleDays(now.Sub(candidates[i].lastUse)), spaceGB(free), spaceGB(worktreeLowSpace))}
		projected[volume] = free + uint64(decisions[i].reclaimable)
	}
	for i := range decisions {
		if decisions[i].action == worktreeRemovalKeep && now.Sub(candidates[i].lastUse) < worktreeRecentUseFloor && len(candidates[i].holds) == 0 && !candidates[i].lastUse.IsZero() {
			if free, known := projected[candidates[i].volume]; known && free < worktreeLowSpace {
				decisions[i].reasons = append(decisions[i].reasons, fmt.Sprintf("used within %s, so it stays even while space is low", idleDays(worktreeRecentUseFloor)))
			}
		}
	}
	return decisions
}

func idleDays(d time.Duration) string {
	n := int(d.Hours() / 24)
	if n == 1 {
		return "1 day"
	}
	return fmt.Sprintf("%d days", n)
}

func spaceGB(bytes uint64) string {
	return fmt.Sprintf("%.1f GB", float64(bytes)/1e9)
}
