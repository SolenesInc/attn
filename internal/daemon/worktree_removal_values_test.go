package daemon_test

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/rustvalues"
)

func TestTheWorktreeRemovalsOfTheRustDaemon(t *testing.T) {
	const day = 24 * time.Hour
	const gb = 1_000_000_000
	type plan struct {
		Name    string                         `json:"name"`
		Window  time.Duration                  `json:"window"`
		Free    map[string]uint64              `json:"free"`
		Cases   []daemon.WorktreeRemovalCase   `json:"cases"`
		Answers []daemon.WorktreeRemovalAnswer `json:"answers"`
	}
	plans := []plan{
		{Name: "enough space", Window: 14 * day, Free: map[string]uint64{"a": 50 * gb}, Cases: []daemon.WorktreeRemovalCase{
			{Idle: 14 * day, Volume: "a", Size: gb},
			{Idle: 14*day - time.Second, Volume: "a", Size: gb},
			{Idle: 20 * day, Volume: "a", Fails: "permission denied"},
			{Idle: 30 * day, Volume: "a", Holds: []string{"it is pinned", "a seed is open"}},
			{Unknown: true, Volume: "a"},
			{Idle: day, Volume: "a"},
			{Idle: -30 * time.Hour, Volume: "a"},
			{Idle: -50 * time.Hour, Volume: "a"},
		}},
		{Name: "low space takes the longest idle first, until there is enough", Window: 14 * day, Free: map[string]uint64{"a": 10 * gb, "b": 12 * gb}, Cases: []daemon.WorktreeRemovalCase{
			{Idle: 4 * day, Volume: "a", Size: 3 * gb},
			{Idle: 9 * day, Volume: "a", Size: 1_500_000_000},
			{Idle: 6 * day, Volume: "a", Size: 600_000_000},
			{Idle: 5 * day, Volume: "a", Size: gb},
			{Idle: 9 * day, Volume: "b", Size: gb},
			{Idle: 3*day - time.Second, Volume: "a", Size: gb},
		}},
		{Name: "what goes for being idle counts first", Window: 7 * day, Free: map[string]uint64{"a": 11 * gb}, Cases: []daemon.WorktreeRemovalCase{
			{Idle: 5 * day, Volume: "a", Size: gb},
			{Idle: 8 * day, Volume: "a", Size: gb},
		}},
		{Name: "space stays low", Window: 7 * day, Free: map[string]uint64{"a": gb}, Cases: []daemon.WorktreeRemovalCase{
			{Idle: 5 * day, Volume: "a", Fails: "gone"},
			{Idle: 5 * day, Volume: "a", Size: 1},
			{Idle: day, Volume: "a"},
			{Idle: -day, Volume: "a"},
			{Idle: day, Volume: "a", Holds: []string{"it is pinned"}},
			{Unknown: true, Volume: "a"},
		}},
		{Name: "a volume that cannot be read", Window: 7 * day, Free: map[string]uint64{}, Cases: []daemon.WorktreeRemovalCase{
			{Idle: 5 * day, Volume: "unread", Size: gb},
			{Idle: 8 * day, Volume: "unread", Size: gb},
			{Idle: day, Volume: "unread", Size: gb},
		}},
		{Name: "a window shorter than what counts as recent", Window: day, Free: map[string]uint64{"a": gb}, Cases: []daemon.WorktreeRemovalCase{
			{Idle: 2 * day, Volume: "a", Size: gb},
			{Idle: time.Hour, Volume: "a", Size: gb},
		}},
	}
	for i := range plans {
		plans[i].Answers = daemon.PlanWorktreeRemovals(plans[i].Cases, plans[i].Free, plans[i].Window)
	}
	rustvalues.Matches(t, "../../rust/attnd/testdata/worktree_removals.json", plans)
}

func TestTheWorktreeSweepOfTheRustDaemon(t *testing.T) {
	const day = 24 * time.Hour
	now := time.Date(2026, 12, 25, 12, 0, 0, 0, time.UTC)
	ago := func(d time.Duration) string { return now.Add(-d).Format(time.RFC3339) }
	type swept struct {
		Case   daemon.WorktreeSweepCase    `json:"case"`
		Cheap  *daemon.WorktreeSweepAnswer `json:"cheap,omitempty"`
		Looked daemon.WorktreeSweepAnswer  `json:"looked"`
	}
	merged := daemon.WorktreeSweepCase{CreatedAt: ago(40 * day), LastActivityAt: ago(20 * day), ObservedAt: ago(0), Branch: "feat", HeadSHA: "0123456789abcdef", MergedSignal: "patch", Integration: "main"}
	with := func(change func(*daemon.WorktreeSweepCase)) daemon.WorktreeSweepCase {
		c := merged
		change(&c)
		return c
	}
	cases := []daemon.WorktreeSweepCase{
		merged,
		{},
		{ObservedAt: ago(0), MergedSignal: "tree"},
		with(func(c *daemon.WorktreeSweepCase) { c.Prunable, c.PinnedAt = true, ago(0) }),
		with(func(c *daemon.WorktreeSweepCase) { c.Locked, c.PinnedAt = true, ago(0) }),
		with(func(c *daemon.WorktreeSweepCase) { c.PinnedAt, c.Sessions = ago(0), []string{"s1"} }),
		with(func(c *daemon.WorktreeSweepCase) { c.Sessions, c.SeedOwned = []string{"s1", "s2"}, true }),
		with(func(c *daemon.WorktreeSweepCase) { c.SeedOwned, c.DirtyFiles = true, 1 }),
		with(func(c *daemon.WorktreeSweepCase) { c.ObservedAt, c.RefreshError = "", "git failed" }),
		with(func(c *daemon.WorktreeSweepCase) { c.RefreshError, c.DirtyFiles = "git failed", 1 }),
		with(func(c *daemon.WorktreeSweepCase) { c.DirtyFiles, c.Stashes = 3, 1 }),
		with(func(c *daemon.WorktreeSweepCase) { c.Stashes, c.Detached, c.MergedSignal = 1, true, "" }),
		with(func(c *daemon.WorktreeSweepCase) { c.Stashes = 2 }),
		with(func(c *daemon.WorktreeSweepCase) { c.Detached = true }),
		with(func(c *daemon.WorktreeSweepCase) { c.Detached, c.HeadSHA, c.Integration = true, "0123", "" }),
		with(func(c *daemon.WorktreeSweepCase) { c.Detached, c.MergedSignal = true, "ancestor" }),
		with(func(c *daemon.WorktreeSweepCase) { c.MergedSignal, c.Unpushed = "", 4 }),
		with(func(c *daemon.WorktreeSweepCase) { c.MergedSignal, c.Unpushed = "pull_request", 4 }),
		with(func(c *daemon.WorktreeSweepCase) { c.LastActivityAt = "not a date" }),
		with(func(c *daemon.WorktreeSweepCase) { c.LastActivityAt = ago(14 * day) }),
		with(func(c *daemon.WorktreeSweepCase) { c.LastActivityAt = ago(14*day - time.Second) }),
		with(func(c *daemon.WorktreeSweepCase) { c.CreatedAt = ago(3 * day) }),
		with(func(c *daemon.WorktreeSweepCase) { c.LastActivityAt = ago(-30 * time.Hour) }),
	}
	var values struct {
		Swept []swept                   `json:"swept"`
		Kept  []daemon.KeptContentsCase `json:"kept"`
	}
	for _, c := range cases {
		cheap, looked := daemon.SweepVerdicts(c, now, 14*day)
		values.Swept = append(values.Swept, swept{Case: c, Cheap: cheap, Looked: looked})
	}
	looked := now.Add(-time.Hour)
	next := looked.Add(day).Format(time.RFC3339)
	values.Kept = []daemon.KeptContentsCase{
		{Status: "kept_dirty", SweepAt: next},
		{Status: "kept_dirty", SweepAt: next, Save: true},
		{Status: "kept_unsaveable", SweepAt: next, Save: true},
		{Status: "kept_unmerged", SweepAt: next},
		{Status: "kept_dirty"},
		{Status: "kept_dirty", SweepAt: now.Format(time.RFC3339)},
		{Status: "kept_dirty", SweepAt: next, LastUse: looked.Format(time.RFC3339Nano)},
		{Status: "kept_dirty", SweepAt: next, LastUse: looked.Add(999 * time.Millisecond).Format(time.RFC3339Nano)},
		{Status: "kept_dirty", SweepAt: next, LastUse: looked.Add(time.Second).Format(time.RFC3339Nano)},
	}
	for i := range values.Kept {
		values.Kept[i].Kept = daemon.KeptForContents(values.Kept[i], now)
	}
	rustvalues.Matches(t, "../../rust/attnd/testdata/worktree_sweeps.json", values)
}
