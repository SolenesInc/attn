package daemon_test

import (
	"maps"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestTheLedgerPagesClosedSessionsNewestFirst(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()
	shop := w.Path("shop")
	panes := spawnPanes(w, app, shop, shop, shop, shop, shop, shop)
	live, a, b, c, d, e := panes[0].session, panes[1].session, panes[2].session, panes[3].session, panes[4].session, panes[5].session
	for _, closing := range panes[1:] {
		closePane(app, closing)
	}

	first := ledger(t, cli, client.SessionListOptions{Closed: true, Limit: 2})
	if got := ledgerIDs(first); !slices.Equal(got, []string{e, d}) || first.Omitted != 3 || protocol.Deref(first.NextBefore) != d {
		t.Fatalf("first page = %v omitting %d before %q, want [%s %s] omitting 3 before %s", got, first.Omitted, protocol.Deref(first.NextBefore), e, d, d)
	}
	second := ledger(t, cli, client.SessionListOptions{Closed: true, Limit: 2, Before: d})
	if got := ledgerIDs(second); !slices.Equal(got, []string{c, b}) || second.Omitted != 1 {
		t.Fatalf("second page = %v omitting %d, want [%s %s] omitting 1", got, second.Omitted, c, b)
	}
	last := ledger(t, cli, client.SessionListOptions{Closed: true, Limit: 2, Before: protocol.Deref(second.NextBefore)})
	if got := ledgerIDs(last); !slices.Equal(got, []string{a}) || last.Omitted != 0 || last.NextBefore != nil {
		t.Fatalf("last page = %v omitting %d before %q, want [%s] with nothing left", got, last.Omitted, protocol.Deref(last.NextBefore), a)
	}

	if got := ledgerIDs(ledger(t, cli, client.SessionListOptions{})); !slices.Equal(got, []string{live}) {
		t.Errorf("live scope = %v, want only the open session %s", got, live)
	}
	if got := ledgerIDs(ledger(t, cli, client.SessionListOptions{All: true})); len(got) != 6 || !slices.Contains(got, live) || !slices.Contains(got, a) {
		t.Errorf("all scope = %v, want the open session and every closed one", got)
	}

	_, err := cli.SessionList(client.SessionListOptions{Limit: 1001})
	if err == nil || !strings.Contains(err.Error(), "1001") || !strings.Contains(err.Error(), "1000") {
		t.Errorf("an over-limit page = %v, want a refusal naming the ask and the limit", err)
	}
	_, err = cli.SessionList(client.SessionListOptions{Before: "never-existed"})
	if err == nil || !strings.Contains(err.Error(), "never-existed") {
		t.Errorf("paging from an unknown row = %v, want a refusal naming the cursor", err)
	}
}

func TestTheLedgerWindowIsHalfOpenOverEachRowsInstant(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()

	shop := w.Path("shop")
	seenBeforeTheWindow := spawnPanes(w, app, shop, shop)
	closedInside := seenBeforeTheWindow[1]
	inside := spawnPanes(w, app, shop)[0]
	since := showSession(t, cli, inside.session).LastSeen
	closedAfter := spawnPanes(w, app, shop)[0]
	closePane(app, closedInside)
	atUntil := spawnPanes(w, app, shop)[0]
	until := showSession(t, cli, atUntil.session).LastSeen
	closePane(app, closedAfter)

	page := ledger(t, cli, client.SessionListOptions{All: true, Since: since, Until: until})
	want := []string{closedInside.session, inside.session}
	slices.Sort(want)
	if got := sortedLedgerIDs(page); !slices.Equal(got, want) {
		t.Errorf("window [%s, %s) = %v, want the row seen at its start and the one closed inside it %v", since, until, got, want)
	}
}

func TestAClosedShellLeavesEveryLedgerListingAndTheAgentItWasOpenedBesideStays(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()
	shop := w.Path("shop")
	agents := spawnPanes(w, app, shop, shop)
	beside, closedAgent := agents[0].session, agents[1].session
	openShell := func() string {
		t.Helper()
		shell := w.Spawn(app, shellHarness, shop, func(msg *protocol.SpawnSessionMessage) { msg.SpawnedFrom = protocol.Ptr(protocol.SessionID(beside)) })
		testworld.AwaitSession(app, shell, func(s protocol.Session) bool { return protocol.Deref(s.Title) == "shop" })
		return shell
	}
	closedByUser, exited, liveShell := openShell(), openShell(), openShell()
	if result := closeFromApp(app, closedByUser); !result.Accepted {
		t.Fatalf("close shell %s: %+v", closedByUser, result)
	}
	awaitClosed(app, closedByUser)
	app.TypeLine(exited, "exit 0")
	awaitClosed(app, exited)
	closePane(app, agents[1])
	awaitClosed(app, closedAgent)

	for _, scope := range []struct {
		name string
		opts client.SessionListOptions
		want []string
	}{
		{"live", client.SessionListOptions{}, []string{beside, liveShell}},
		{"closed", client.SessionListOptions{Closed: true}, []string{closedAgent}},
		{"all", client.SessionListOptions{All: true}, []string{beside, closedAgent, liveShell}},
	} {
		slices.Sort(scope.want)
		if got := sortedLedgerIDs(ledger(t, cli, scope.opts)); !slices.Equal(got, scope.want) {
			t.Errorf("CLI %s ledger = %v, want %v without the closed shells %s and %s", scope.name, got, scope.want, closedByUser, exited)
		}
		msg := protocol.SessionListMessage{Closed: protocol.Ptr(scope.opts.Closed), All: protocol.Ptr(scope.opts.All)}
		page := ledgerListOverTheWebSocket(app, "closed-shells-"+scope.name, msg)
		if !page.Success || page.Result == nil {
			t.Fatalf("app %s ledger = %+v", scope.name, page)
		}
		if got := sortedLedgerIDs(page.Result); !slices.Equal(got, scope.want) {
			t.Errorf("app %s ledger = %v, want %v", scope.name, got, scope.want)
		}
		if facets := page.Result.Facets; facets == nil || len(facets.Profiles) != 1 || facets.Profiles[0].Count != len(scope.want) {
			t.Errorf("app %s profile facets = %+v, want one profile counting %d rows", scope.name, facets, len(scope.want))
		}
	}

	shown := showSession(t, cli, closedByUser)
	if protocol.Deref(shown.ClosedAt) == "" || protocol.Deref(shown.ClosedBy) != "user" {
		t.Errorf("session show %s = closed_at %q by %q, want who closed the shell", closedByUser, protocol.Deref(shown.ClosedAt), protocol.Deref(shown.ClosedBy))
	}
}

type sessionPane struct {
	session, desktop, pane string
}

func spawnPanes(w *world, app *testworld.Peer, dirs ...string) []sessionPane {
	app.T.Helper()
	panes := make([]sessionPane, 0, len(dirs))
	for _, dir := range dirs {
		spawned, desktop, pane := w.RequestSpawn(app, fakeagent.Claude, dir)
		if !spawned.Success {
			app.T.Fatalf("spawn in %s: %s", dir, protocol.Deref(spawned.Error))
		}
		panes = append(panes, sessionPane{session: string(spawned.ID), desktop: desktop, pane: pane})
	}
	for _, p := range panes {
		w.Launched(p.session)
		testworld.AwaitSession(app, p.session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	}
	return panes
}

func closePane(app *testworld.Peer, p sessionPane) {
	app.T.Helper()
	if closed := closeFromApp(app, p.session); !closed.Accepted {
		app.T.Fatalf("close the pane of %s: %s", p.session, protocol.Deref(closed.Error))
	}
}

func ledger(t *testing.T, cli *client.Client, opts client.SessionListOptions) *protocol.SessionListResult {
	t.Helper()
	page, err := cli.SessionList(opts)
	if err != nil {
		t.Fatalf("session list %+v: %v", opts, err)
	}
	return page
}

func sortedLedgerIDs(page *protocol.SessionListResult) []string {
	ids := ledgerIDs(page)
	slices.Sort(ids)
	return ids
}

func ledgerIDs(page *protocol.SessionListResult) []string {
	ids := make([]string, 0, len(page.Entries))
	for _, entry := range page.Entries {
		ids = append(ids, string(entry.ID))
	}
	return ids
}

func TestAClosedSessionsLedgerRowKeepsItsUsage(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	run := w.Launched(session)
	app.TypeLine(session, "price the cart")
	run.Prompted()
	reply := "Priced. <!-- attn:state=idle -->"
	run.Reply(reply)
	spent := awaitUsageTokens(app, session, claudeTokens(reply)).TotalTokens

	closeSession(t, w.Client(), session, "priced")
	if closed := awaitClosed(app, session); closed.Usage == nil || closed.Usage.TotalTokens != spent {
		t.Errorf("the close announced usage %+v, want %d tokens", closed.Usage, spent)
	}

	w.restart()
	cli := w.Client()
	if shown := showSession(t, cli, session); shown.Usage == nil || shown.Usage.TotalTokens != spent {
		t.Errorf("session show after a restart reports usage %+v, want %d tokens", shown.Usage, spent)
	}
	page := ledger(t, cli, client.SessionListOptions{Closed: true})
	if len(page.Entries) != 1 || page.Entries[0].Usage == nil || page.Entries[0].Usage.TotalTokens != spent {
		t.Errorf("closed ledger after a restart = %+v, want the row with its %d tokens", page.Entries, spent)
	}
}

func TestASessionClosedRightAfterItsLastReplyIsRecordedWithThatReplysUsage(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	run := w.Launched(session)
	app.TypeLine(session, "price the cart")
	run.Prompted()
	first := "Priced. <!-- attn:state=idle -->"
	run.Reply(first)
	awaitUsageTokens(app, session, claudeTokens(first))
	app.TypeLine(session, "and again")
	run.Prompted()
	last := "Priced again. <!-- attn:state=idle -->"
	run.Reply(last)

	closeSession(t, w.Client(), session, "priced")
	want := claudeTokens(first) + claudeTokens(last)
	if closed := awaitClosed(app, session); closed.Usage == nil || closed.Usage.TotalTokens != want {
		t.Errorf("the close announced usage %+v, want %d tokens", closed.Usage, want)
	}
	w.restart()
	if shown := showSession(t, w.Client(), session); shown.Usage == nil || shown.Usage.TotalTokens != want {
		t.Errorf("session show after a restart reports usage %+v, want %d tokens", shown.Usage, want)
	}
}

func TestTheLedgerFiltersByWorkspaceAndRepositoryAndCountsEveryChoice(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()
	attn := newRepo(t, "attn")
	other := newRepo(t, "other")
	panes := spawnPanes(w, app, attn, filepath.Join(attn, "app"), other)
	attnOne, attnTwo, elsewhere := panes[0], panes[1], panes[2]

	byRepository := ledger(t, cli, client.SessionListOptions{Repository: attn})
	want := []string{attnOne.session, attnTwo.session}
	slices.Sort(want)
	if got := sortedLedgerIDs(byRepository); !slices.Equal(got, want) {
		t.Errorf("repository %s = %v, want both sessions in it %v", attn, got, want)
	}
	profile := app.SelectedProfile()
	all := []string{attnOne.session, attnTwo.session, elsewhere.session}
	slices.Sort(all)
	if got := sortedLedgerIDs(ledger(t, cli, client.SessionListOptions{ProfileID: profile})); !slices.Equal(got, all) {
		t.Errorf("profile %s = %v, want every session in it %v", profile, got, all)
	}
	if got := sortedLedgerIDs(ledger(t, cli, client.SessionListOptions{ProfileID: profile, Repository: attn})); !slices.Equal(got, want) {
		t.Errorf("profile %s in repository %s = %v, want the sessions matching both %v", profile, attn, got, want)
	}

	requestID := "facets"
	faceted := testworld.Request(app, protocol.SessionListMessage{
		Cmd: protocol.CmdSessionList, RequestID: protocol.Ptr(requestID), Repository: protocol.Ptr(attn),
	}, protocol.EventSessionListResult, func(r protocol.SessionListResultMessage) bool { return r.RequestID == requestID })
	if !faceted.Success || faceted.Result == nil || faceted.Result.Facets == nil {
		t.Fatalf("faceted list = %+v, want a page with its facets", faceted)
	}
	facets := faceted.Result.Facets
	if len(facets.Profiles) != 1 || facets.Profiles[0].ProfileID != profile || facets.Profiles[0].Count != 3 {
		t.Errorf("profile facets = %+v, want the one profile counted with the sessions the repository filter hides too", facets.Profiles)
	}
	if got := facetCounts(facets.Repositories); !maps.Equal(got, map[string]int{attn: 2, other: 1}) {
		t.Errorf("repository facets = %v, want every repository the filter hides too", got)
	}
}

func facetCounts(facets []protocol.SessionLedgerFacet) map[string]int {
	counts := make(map[string]int, len(facets))
	for _, facet := range facets {
		counts[facet.Value] = facet.Count
	}
	return counts
}
