package daemon_test

import (
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestBlockingEdgesGateReadiness(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	worker := spawnPanes(w, app, w.Path("worker"))[0].session
	first := plantSeedAs(t, cli, worker, "waited longest")
	second := plantSeedAs(t, cli, worker, "just planted")

	undispatched := edgeReady(t, cli, worker, "", false)
	if got := lifeSeedIDs(undispatched.Seeds); !slices.Equal(got, []string{first, second}) {
		t.Fatalf("ready = %v, want both seeds oldest first", got)
	}
	if undispatched.Scope != "garden" || undispatched.ScopeID != "" || undispatched.Crown != nil {
		t.Fatalf("flag-free ready for an undispatched session scoped to %s/%s with crown %+v, want the whole garden", undispatched.Scope, undispatched.ScopeID, undispatched.Crown)
	}

	edgeLink(t, cli, first, "blocks", second)
	pushed := testworld.Await(app, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
		return len(m.Seeds) == 2 && slices.ContainsFunc(m.Seeds, func(s protocol.Seed) bool { return len(s.Edges) == 1 })
	})
	for _, seed := range pushed.Seeds {
		if seed.Ready != (seed.ID == first) {
			t.Errorf("the garden push after linking carries %s ready=%t, want only the blocker ready", seed.ID, seed.Ready)
		}
	}
	if got := lifeSeedIDs(edgeReady(t, cli, worker, "", false).Seeds); !slices.Equal(got, []string{first}) {
		t.Fatalf("ready after linking = %v, want only the blocker %s", got, first)
	}
	if again := edgeLink(t, cli, first, "blocks", second); again.Changed {
		t.Error("re-linking the same edge reported a change")
	}

	unlinked, err := cli.SeedLink(first, "blocks", second, true)
	if err != nil {
		t.Fatal(err)
	}
	if len(unlinked.Seed.Edges) != 0 {
		t.Errorf("unlinking left %+v", unlinked.Seed.Edges)
	}
	if got := lifeSeedIDs(edgeReady(t, cli, worker, "", false).Seeds); !slices.Equal(got, []string{first, second}) {
		t.Fatalf("ready after unlinking = %v, want both seeds back", got)
	}

	plot := plantSeedAs(t, cli, worker, "the plot")
	edgeLink(t, cli, first, "blocks", second)
	edgeLink(t, cli, second, "part-of", plot)
	lifeMove(t, cli, worker, first, "tend", "", "")
	lifeMove(t, cli, worker, first, "harvest", "done", "")
	if got := lifeSeedIDs(edgeReady(t, cli, worker, "", false).Seeds); !slices.Equal(got, []string{second}) {
		t.Errorf("after harvesting the blocker, ready = %v, want the dependent %s", got, second)
	}
}

func TestSeedShowReadsEdgesFromBothEnds(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()
	first := plantSeedAs(t, cli, "", "first")
	second := plantSeedAs(t, cli, "", "second")
	plot := plantSeedAs(t, cli, "", "the plot")
	edgeLink(t, cli, first, "blocks", second)
	edgeLink(t, cli, second, "part-of", plot)

	relations := lifeShow(t, cli, second).Relations
	labels := map[string]string{}
	for _, relation := range relations {
		labels[relation.Label] = relation.SeedID
		if relation.Title == "" || relation.Status == "" {
			t.Errorf("relation %+v carries no title or status", relation)
		}
	}
	if len(relations) != 2 || labels["part-of"] != plot || labels["blocked-by"] != first {
		t.Errorf("the blocked seed shows relations %+v, want part-of %s and blocked-by %s", relations, plot, first)
	}
	edgeRelation(t, cli, first, "blocks", second)

	origin := plantSeedAs(t, cli, "", "the work in hand")
	found := plantSeedAs(t, cli, "", "the follow-up")
	edgeLink(t, cli, found, "discovered-from", origin)
	edgeRelation(t, cli, found, "discovered-from", origin)
	edgeRelation(t, cli, origin, "discovered", found)
	if got := lifeSeedIDs(edgeReady(t, cli, "", "", true).Seeds); !slices.Contains(got, found) || !slices.Contains(got, origin) {
		t.Errorf("discovered-from changed readiness: ready = %v", got)
	}

	if _, err := cli.SeedLink(found, "discovered-from", origin, true); err != nil {
		t.Fatalf("unlink discovered-from: %v", err)
	}
	for _, seed := range []string{found, origin} {
		if got := lifeShow(t, cli, seed).Relations; len(got) != 0 {
			t.Errorf("%s keeps relations %+v after the unlink", seed, got)
		}
	}
}

func TestSeedLinkRefusalsNameTheSeedsAndTheWayOut(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()
	first := plantSeedAs(t, cli, "", "first")
	second := plantSeedAs(t, cli, "", "second")
	third := plantSeedAs(t, cli, "", "third")
	plot := plantSeedAs(t, cli, "", "the plot")
	otherPlot := plantSeedAs(t, cli, "", "another plot")
	edgeLink(t, cli, first, "blocks", second)
	edgeLink(t, cli, second, "blocks", third)
	edgeLink(t, cli, third, "part-of", plot)
	if again := edgeLink(t, cli, first, "blocks", second); again.Changed {
		t.Error("linking the same edge twice reported a change")
	}

	for _, refusal := range []struct {
		name       string
		from, kind string
		to         string
		unlink     bool
		wants      []string
	}{
		{"a blocks cycle", second, "blocks", first, false, []string{first, second, "deadlock", "attn seed unlink"}},
		{"an indirect blocks cycle", third, "blocks", first, false, []string{first + " → " + second + " → " + third, "attn seed unlink " + first + " blocks " + second}},
		{"a seed blocking itself", first, "blocks", first, false, []string{first, "cannot"}},
		{"a plot inside itself", plot, "part-of", third, false, []string{"plot inside itself", "attn seed unlink " + third + " part-of " + plot}},
		{"a second plot", third, "part-of", otherPlot, false, []string{"already part of " + plot, "attn seed unlink " + third + " part-of " + plot, otherPlot}},
		{"a derived kind", first, "relates-to", second, false, []string{"real edge kind"}},
		{"an unknown kind", first, "sort-of", second, false, []string{"blocks and part-of"}},
		{"an unknown seed", first, "blocks", "s-zzzzzz", false, []string{"s-zzzzzz", "attn seed ls"}},
		{"a malformed id", first, "blocks", "nope", false, []string{"seed id"}},
		{"unlinking an edge that is not there", first, "part-of", second, true, []string{"does not part-of"}},
	} {
		_, err := cli.SeedLink(refusal.from, refusal.kind, refusal.to, refusal.unlink)
		lifeRefusal(t, refusal.name, err, refusal.wants...)
	}
	if got := lifeSeedIDs(edgeReady(t, cli, "", "", true).Seeds); !slices.Contains(got, first) || slices.Contains(got, second) || slices.Contains(got, third) {
		t.Errorf("after the refusals ready = %v, want the chain still gated behind %s", got, first)
	}
}

func edgeLink(t *testing.T, cli *client.Client, from, kind, to string) *protocol.SeedLinkResult {
	t.Helper()
	linked, err := cli.SeedLink(from, kind, to, false)
	if err != nil {
		t.Fatalf("link %s %s %s: %v", from, kind, to, err)
	}
	return linked
}

func edgeReady(t *testing.T, cli *client.Client, session, plot string, all bool) *protocol.SeedReadyResult {
	t.Helper()
	ready, err := cli.SeedReady(protocol.SessionID(session), plot, all)
	if err != nil {
		t.Fatalf("ready as %q: %v", session, err)
	}
	return ready
}

func edgeRelation(t *testing.T, cli *client.Client, seedID, label, relatedID string) {
	t.Helper()
	relations := lifeShow(t, cli, seedID).Relations
	if len(relations) != 1 || relations[0].Label != label || relations[0].SeedID != relatedID {
		t.Errorf("%s shows relations %+v, want %s %s", seedID, relations, label, relatedID)
	}
}
