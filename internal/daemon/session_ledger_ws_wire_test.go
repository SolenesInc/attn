package daemon_test

import (
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestTheAppReadsTheLedgerOverTheWebSocket(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	panes := spawnPanes(w, app, w.Path("live"), w.Path("closed"))
	live, closed := panes[0], panes[1]
	closePane(app, closed)
	if row := awaitClosed(app, closed.session); protocol.Deref(row.ClosedBy) != "user" {
		t.Errorf("session_closed row closed by %q, want user", protocol.Deref(row.ClosedBy))
	}

	both := ledgerListOverTheWebSocket(app, "both", protocol.SessionListMessage{All: protocol.Ptr(true)})
	if !both.Success || both.Result == nil {
		t.Fatalf("session_list all = %+v, want a page", both)
	}
	want := []string{live.session, closed.session}
	slices.Sort(want)
	if got := sortedLedgerIDs(both.Result); !slices.Equal(got, want) {
		t.Errorf("session_list all = %v, want the live and the closed session %v", got, want)
	}
	if facets := both.Result.Facets; facets == nil || len(facets.Profiles) != 1 || facets.Profiles[0].Count != 2 {
		t.Errorf("facets = %+v, want the one profile both sessions belong to", facets)
	}

	first := ledgerListOverTheWebSocket(app, "first", protocol.SessionListMessage{All: protocol.Ptr(true), Limit: protocol.Ptr(1)})
	if first.Result == nil || first.Result.NextBefore == nil {
		t.Fatalf("first page = %+v, want a cursor onto the older row", first.Result)
	}
	second := ledgerListOverTheWebSocket(app, "second", protocol.SessionListMessage{All: protocol.Ptr(true), Limit: protocol.Ptr(1), Before: first.Result.NextBefore})
	if second.Result == nil || len(second.Result.Entries) != 1 || second.Result.Facets != nil {
		t.Errorf("second page = %+v, want the next row without facets", second.Result)
	}

	inverted := ledgerListOverTheWebSocket(app, "inverted", protocol.SessionListMessage{
		Since: protocol.Ptr("2026-09-05T00:00:00Z"), Until: protocol.Ptr("2026-09-01T00:00:00Z"),
	})
	if inverted.Success || !strings.Contains(protocol.Deref(inverted.Error), "half-open") {
		t.Errorf("an inverted window = %+v, want a refusal explaining the half-open window", inverted)
	}
	vague := ledgerListOverTheWebSocket(app, "vague", protocol.SessionListMessage{Since: protocol.Ptr("yesterday")})
	if vague.Success || !strings.Contains(protocol.Deref(vague.Error), "RFC3339") {
		t.Errorf("since yesterday = %+v, want a refusal naming the format", vague)
	}

	shown := ledgerShowOverTheWebSocket(app, closed.session)
	if !shown.Success || shown.Entry == nil || string(shown.Entry.ID) != closed.session {
		t.Errorf("session_show %s = %+v, want its ledger row", closed.session, shown)
	}
	if unknown := ledgerShowOverTheWebSocket(app, "elsewhere"); unknown.Success || !strings.Contains(protocol.Deref(unknown.Error), "elsewhere") {
		t.Errorf("session_show elsewhere = %+v, want a refusal naming the session", unknown)
	}
}

func ledgerListOverTheWebSocket(app *testworld.Peer, requestID string, msg protocol.SessionListMessage) protocol.SessionListResultMessage {
	app.T.Helper()
	msg.Cmd, msg.RequestID = protocol.CmdSessionList, protocol.Ptr(requestID)
	return testworld.Request(app, msg, protocol.EventSessionListResult, func(r protocol.SessionListResultMessage) bool { return r.RequestID == requestID })
}

func ledgerShowOverTheWebSocket(app *testworld.Peer, session string) protocol.SessionShowResultMessage {
	app.T.Helper()
	requestID := "show-" + session
	return testworld.Request(app, protocol.SessionShowMessage{Cmd: protocol.CmdSessionShow, RequestID: protocol.Ptr(requestID), SessionID: protocol.SessionID(session)},
		protocol.EventSessionShowResult, func(r protocol.SessionShowResultMessage) bool { return r.RequestID == requestID })
}

func reopenOverTheWebSocket(app *testworld.Peer, session string, action ...protocol.SessionReopenAction) protocol.SessionReopenResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	msg := protocol.SessionReopenMessage{Cmd: protocol.CmdSessionReopen, RequestID: protocol.Ptr(requestID), SessionID: protocol.SessionID(session)}
	for _, a := range action {
		msg.Action = protocol.Ptr(a)
	}
	return testworld.Request(app, msg, protocol.EventSessionReopenResult, func(r protocol.SessionReopenResultMessage) bool { return r.RequestID == requestID })
}

func TestOmittingTheProfileNeverListsAnotherProfilesSessions(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		home := app.SelectedProfile()
		w.advance(time.Second)
		side := createProfile(app, "Side")
		sideApp := w.AppOn(string(side.ID))
		registerSessions(t, w, cli, "home-session")
		if err := w.InjectSession("side-session", "side-session", w.Path("side"), "claude", string(side.ID)); err != nil {
			t.Fatalf("inject side-session: %v", err)
		}
		w.advance(time.Second)
		selectProfile(app, home)

		only := func(what string, got []string, want string) {
			t.Helper()
			if !slices.Equal(got, []string{want}) {
				t.Errorf("%s = %v, want only %s", what, got, want)
			}
		}
		facetProfiles := func(page protocol.SessionListResultMessage) []string {
			if page.Result == nil || page.Result.Facets == nil {
				return nil
			}
			ids := make([]string, 0, len(page.Result.Facets.Profiles))
			for _, facet := range page.Result.Facets.Profiles {
				ids = append(ids, string(facet.ProfileID))
			}
			return ids
		}

		homeList := ledgerListOverTheWebSocket(app, "home-implicit", protocol.SessionListMessage{All: protocol.Ptr(true)})
		only("websocket list of the home client without a profile", sortedLedgerIDs(homeList.Result), "home-session")
		only("home client facets without a profile", facetProfiles(homeList), home)
		sideList := ledgerListOverTheWebSocket(sideApp, "side-implicit", protocol.SessionListMessage{All: protocol.Ptr(true)})
		only("websocket list of the side client without a profile", sortedLedgerIDs(sideList.Result), "side-session")
		only("side client facets without a profile", facetProfiles(sideList), string(side.ID))
		explicit := ledgerListOverTheWebSocket(app, "side-explicit", protocol.SessionListMessage{All: protocol.Ptr(true), ProfileID: protocol.Ptr(protocol.ProfileRef(side.ID))})
		if explicit.Error == nil || explicit.Result != nil {
			t.Errorf("websocket list naming another profile = %+v, want refusal", explicit)
		}

		only("raw socket list without a profile", sortedLedgerIDs(ledger(t, cli, client.SessionListOptions{All: true})), "home-session")
		only("raw socket list naming the side profile", sortedLedgerIDs(ledger(t, cli, client.SessionListOptions{All: true, ProfileID: string(side.ID)})), "side-session")

		var unbound protocol.SessionListResult
		if err := cli.RunCommand("session list", "", map[string]any{"all": true}, &unbound); err != nil {
			t.Fatalf("session list command without a caller: %v", err)
		}
		only("session list command without a caller or profile", sortedLedgerIDs(&unbound), "home-session")

		var foreignBefore protocol.SessionListResult
		err := cli.RunCommand("session list", "", map[string]any{"all": true, "before": "side-ses"}, &foreignBefore)
		if err == nil || strings.Contains(err.Error(), "side-session") {
			t.Errorf("unbound session list --before foreign prefix = %v, want error without resolved foreign session id", err)
		}

		w.advance(time.Second)
		selectProfile(sideApp, string(side.ID))
		only("raw socket list follows MRU switch", sortedLedgerIDs(ledger(t, cli, client.SessionListOptions{All: true})), "side-session")

		var named protocol.SessionListResult
		if err := cli.RunCommand("session list", "", map[string]any{"all": true, "profile": home}, &named); err != nil {
			t.Fatalf("session list command naming a profile: %v", err)
		}
		only("session list command naming the home profile", sortedLedgerIDs(&named), "home-session")

		var foreign protocol.SessionListResult
		bound := cli.WithGardenProfile(home, "")
		if err := bound.RunCommand("session list", "", map[string]any{"all": true, "profile": side.ID}, &foreign); err != nil {
			t.Fatalf("session list command bound to home asking for side: %v", err)
		}
		if len(foreign.Entries) != 0 {
			t.Errorf("bound caller asking for another profile = %v, want an empty list", sortedLedgerIDs(&foreign))
		}
	})
}
