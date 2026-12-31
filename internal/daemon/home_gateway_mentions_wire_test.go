package daemon_test

import (
	"encoding/json"
	"maps"
	"slices"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

func (p *testPhone) lookUpSeeds(ids ...string) homegateway.HomeGatewaySeedLookupResult {
	p.t.Helper()
	return p.lookUp(homegateway.HomeGatewaySeedLookup{Ids: ids})
}

func (p *testPhone) lookUp(command homegateway.HomeGatewaySeedLookup) homegateway.HomeGatewaySeedLookupResult {
	p.t.Helper()
	command.Cmd, command.RequestID = "seed_lookup", uuid.NewString()
	var result homegateway.HomeGatewaySeedLookupResult
	if err := json.Unmarshal(p.request(command, command.RequestID), &result); err != nil || result.Event != "seed_lookup_result" || result.Error != nil {
		p.t.Fatalf("the home answered seed_lookup with %+v (%v)", result, err)
	}
	return result
}

func (p *testPhone) searchGarden(command homegateway.HomeGatewayGardenSearch) homegateway.HomeGatewayGardenSearchResult {
	p.t.Helper()
	command.Cmd, command.RequestID = "garden_search", uuid.NewString()
	var result homegateway.HomeGatewayGardenSearchResult
	if err := json.Unmarshal(p.request(command, command.RequestID), &result); err != nil || result.Event != "garden_search_result" || result.Error != nil {
		p.t.Fatalf("the home answered garden_search with %+v (%v)", result, err)
	}
	return result
}

func (p *testPhone) closedAmong(ids ...string) []string {
	p.t.Helper()
	return p.sessionsClosed(ids...).Closed
}

func (p *testPhone) sessionsClosed(ids ...string) homegateway.HomeGatewaySessionsClosedResult {
	p.t.Helper()
	requestID := uuid.NewString()
	var result homegateway.HomeGatewaySessionsClosedResult
	if err := json.Unmarshal(p.request(homegateway.HomeGatewaySessionsClosed{Cmd: "sessions_closed", RequestID: requestID, Ids: ids}, requestID), &result); err != nil || result.Event != "sessions_closed_result" || result.Error != nil {
		p.t.Fatalf("the home answered sessions_closed with %+v (%v)", result, err)
	}
	return result
}

func TestAPhoneHearsTheSeedOfABotsClosedWorkerOnly(t *testing.T) {
	b := newWorkerWorld(t)
	setSetting(t, b.app, "phone_access_enabled", "true")
	launched := b.NextLaunch()
	worker, seed := b.sent(fakeagent.Claude, string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
	launched().Prompted()
	shell := b.userShell()
	phone := connectPhone(t, b.world, "phone", b.app.SelectedProfile())
	phone.welcomed()
	if open := phone.sessionsClosed(worker, shell); len(open.Closed) != 0 || len(open.Workers) != 0 {
		t.Fatalf("while both are open the phone hears %+v, want neither", open)
	}
	for _, session := range []string{worker, shell} {
		if closed := outcomeOf(b.app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session), RequestID: protocol.Ptr("close-" + session)}, "close-"+session); closed.Outcome != protocol.CommandOutcomeOk {
			t.Fatalf("closing %s = %+v", session, closed)
		}
		awaitClosed(b.app, session)
	}
	closed := phone.sessionsClosed(worker, shell)
	if want := []homegateway.HomeGatewayClosedWorker{{ID: worker, WorkerSeed: seed}}; !slices.Equal(closed.Closed, []string{worker, shell}) || !slices.Equal(closed.Workers, want) {
		t.Fatalf("the phone hears %+v, want both closed and %+v", closed, want)
	}
}

func TestAPhoneLooksUpMentionedSeedsAndClosedSessionsOfItsProfileOnly(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	personal := app.SelectedProfile()
	work := createProfile(app, "Work")
	for _, s := range []struct{ id, profile string }{{"mine", personal}, {"mine-closed", personal}, {"theirs-closed", string(work.ID)}} {
		if err := w.InjectSession(s.id, s.id+" label", w.Path(s.id), "claude", s.profile); err != nil {
			t.Fatal(err)
		}
	}
	closedLongAgo := plantSeedAs(t, cli, "mine", "Closed long ago")
	lifeMove(t, cli, "mine", closedLongAgo, "harvest", "Shipped", "")
	elsewhere := plantSeedAs(t, cli, "theirs-closed", "Work only")
	for _, id := range []string{"mine-closed", "theirs-closed"} {
		if err := cli.Unregister(protocol.SessionID(id)); err != nil {
			t.Fatal(err)
		}
	}
	w.advance(25 * time.Hour)
	open := plantSeedAs(t, cli, "mine", "Still open")

	phone := connectPhone(t, w, "phone", personal)
	phone.welcomed()
	phone.showsGarden(func(seeds []homegateway.HomeGatewaySeed) bool { return len(seeds) == 1 && seeds[0].ID == open })

	found := phone.lookUpSeeds(closedLongAgo, elsewhere, "s-000000", closedLongAgo).Seeds
	if len(found) != 1 || found[0].ID != closedLongAgo || found[0].Title != "Closed long ago" || found[0].Status != homegateway.HomeGatewaySeedStatusHarvested || protocol.Deref(found[0].Reason) != "Shipped" {
		t.Errorf("looking up a seed closed 25 hours ago, one of another profile and one that never was = %+v, want the first alone, harvested", found)
	}
	if closed := phone.closedAmong("mine", "mine-closed", "theirs-closed", "never-was"); !slices.Equal(closed, []string{"mine-closed"}) {
		t.Errorf("the closed sessions are %v, want mine-closed alone", closed)
	}

	other := connectPhone(t, w, "work-phone", string(work.ID))
	other.welcomed()
	if closed := other.closedAmong("mine", "mine-closed", "theirs-closed"); !slices.Equal(closed, []string{"theirs-closed"}) {
		t.Errorf("the work phone's closed sessions are %v, want theirs-closed alone", closed)
	}
}

func TestAPhoneLooksUpTheNewestSeedOfEachSlug(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	personal := app.SelectedProfile()
	work := createProfile(app, "Work")
	for _, s := range []struct{ id, profile string }{{"mine", personal}, {"theirs", string(work.ID)}} {
		if err := w.InjectSession(s.id, s.id+" label", w.Path(s.id), "claude", s.profile); err != nil {
			t.Fatal(err)
		}
	}
	plantSeedAs(t, cli, "mine", "Fix the total")
	w.advance(time.Hour)
	newest := plantSeedAs(t, cli, "mine", "Fix the total")
	other := plantSeedAs(t, cli, "mine", "Old export")
	w.advance(time.Hour)
	plantSeedAs(t, cli, "theirs", "Fix the total")
	plantSeedAs(t, cli, "theirs", "Work only")

	phone := connectPhone(t, w, "phone", personal)
	phone.welcomed()
	bySlug := map[string]string{}
	for _, seed := range phone.lookUp(homegateway.HomeGatewaySeedLookup{Ids: []string{other}, Slugs: []string{"fix-total", "work-only", "no-such-seed"}}).Seeds {
		bySlug[seed.Slug] = seed.ID
	}
	if want := map[string]string{"fix-total": newest, "old-export": other}; !maps.Equal(bySlug, want) {
		t.Errorf("the seeds by slug are %v, want %v", bySlug, want)
	}

	plantSeedAs(t, cli, "mine", "What it is")
	plantSeedAs(t, cli, "mine", "Settings")
	asked, err := cli.AskOpen(
		"mine",
		"",
		"Check "+other+", old-export, fix-total, settings, and say what below.\n\n:::question-text\nReady?\n:::\n",
		"Review old-export",
		w.Path("mine"),
	)
	if err != nil {
		t.Fatal(err)
	}
	reqID := uuid.NewString()
	var oldPhoneMentions homegateway.HomeGatewayAskSeedMentionsResult
	if err := json.Unmarshal(
		phone.request(homegateway.HomeGatewayAskSeedMentions{Cmd: "ask_seed_mentions", RequestID: reqID, AskID: asked.ID}, reqID),
		&oldPhoneMentions,
	); err != nil || oldPhoneMentions.Event != "ask_seed_mentions_result" || oldPhoneMentions.Error != nil {
		t.Fatalf("old-phone ask_seed_mentions = %+v (%v)", oldPhoneMentions, err)
	}
	wantOldPhone := []homegateway.HomeGatewaySeedMention{
		{Text: "old-export", SeedID: other},
		{Text: other, SeedID: other},
	}
	if !slices.Equal(oldPhoneMentions.Mentions, wantOldPhone) {
		t.Errorf("old-phone ask_seed_mentions = %+v, want %+v (single-word and ambiguous slugs must stay out)", oldPhoneMentions.Mentions, wantOldPhone)
	}
}

func TestAPhoneLearnsWhichSessionIsABotsChatFromAPI37(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	turnBotsOn(t, app)
	setSetting(t, app, "phone_access_enabled", "true")
	if err := w.InjectSession("ordinary", "ordinary", w.Path("ordinary"), "claude", app.SelectedProfile()); err != nil {
		t.Fatal(err)
	}
	ledger := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})

	for _, tc := range []struct {
		api  int
		want string
	}{{37, ledger.ID}, {36, ""}} {
		phone := connectPhone(t, w, uuid.NewString(), app.SelectedProfile())
		phone.hello(tc.api)
		bots := map[string]string{}
		for _, session := range phone.sessions() {
			bots[session.ID] = protocol.Deref(session.Bot)
		}
		chat, listed := bots[string(ledger.SessionID)]
		if !listed || chat != tc.want || bots["ordinary"] != "" {
			t.Errorf("a phone of api %d reads the bots %v, want %q for the bot chat %s and none for ordinary", tc.api, bots, tc.want, ledger.SessionID)
		}
	}
}

func TestAPhoneReadsTheGardenPageByPage(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	if err := w.InjectSession("planter", "Planter", w.Path("planter"), "claude", app.SelectedProfile()); err != nil {
		t.Fatal(err)
	}
	var want []string
	for _, title := range []string{"Sort the receipts", "Call the landlord", "Plan the trip"} {
		seed, err := cli.SeedPlant("planter", title, "", "", "")
		if err != nil {
			t.Fatal(err)
		}
		want = slices.Insert(want, 0, seed.ID)
	}
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()

	var got []string
	page := homegateway.HomeGatewayGardenSearch{First: protocol.Ptr(1)}
	for range want {
		found := phone.searchGarden(page)
		if len(found.Seeds) != 1 || found.Total != len(want) {
			t.Fatalf("after %q the phone finds %+v of %d, want one seed of %d", protocol.Deref(page.After), found.Seeds, found.Total, len(want))
		}
		got = append(got, found.Seeds[0].ID)
		page.After = protocol.Ptr(found.Seeds[0].ID)
	}
	if !slices.Equal(got, want) {
		t.Errorf("the pages hold %q, want %q", got, want)
	}
	if rest := phone.searchGarden(page).Seeds; len(rest) != 0 {
		t.Errorf("after the last seed the phone finds %+v, want none", rest)
	}

	bed := runBot[protocol.SeedBedResult](t, cli, "seed bed add", command.SeedBedAddArgs{Name: "Studio"}).Bed
	plot := runBot[protocol.SeedPlantResult](t, cli, "seed plant", command.SeedPlantArgs{Title: "Home plot", Bed: bed.ID})
	child, err := cli.SeedPlant("planter", "Home child", "", plot.ID, "")
	if err != nil {
		t.Fatal(err)
	}
	runBotAs(t, cli, "planter", "seed tend", command.SeedTendArgs{Seed: child.ID})
	idsOf := func(res homegateway.HomeGatewayGardenSearchResult) []string {
		out := make([]string, len(res.Seeds))
		for i, s := range res.Seeds {
			out[i] = s.ID
		}
		slices.Sort(out)
		return out
	}
	wantBed := []string{plot.ID, child.ID}
	slices.Sort(wantBed)
	if got := idsOf(phone.searchGarden(homegateway.HomeGatewayGardenSearch{BedID: protocol.Ptr(bed.ID)})); !slices.Equal(got, wantBed) {
		t.Errorf("phone bed_id=%s found %q, want %q", bed.ID, got, wantBed)
	}
	slices.Sort(want)
	if got := idsOf(phone.searchGarden(homegateway.HomeGatewayGardenSearch{NoBed: protocol.Ptr(true)})); !slices.Equal(got, want) {
		t.Errorf("phone no_bed found %q, want %q", got, want)
	}
	if got := idsOf(phone.searchGarden(homegateway.HomeGatewayGardenSearch{PlotID: protocol.Ptr(plot.ID)})); !slices.Equal(got, []string{child.ID}) {
		t.Errorf("phone plot_id=%s found %q, want [%s]", plot.ID, got, child.ID)
	}
	if got := idsOf(phone.searchGarden(homegateway.HomeGatewayGardenSearch{TenderID: protocol.Ptr("planter")})); !slices.Equal(got, []string{child.ID}) {
		t.Errorf("phone tender_id=planter found %q, want [%s]", got, child.ID)
	}
	wantUntended := append(slices.Clone(want), plot.ID)
	slices.Sort(wantUntended)
	if got := idsOf(phone.searchGarden(homegateway.HomeGatewayGardenSearch{NoTender: protocol.Ptr(true)})); !slices.Equal(got, wantUntended) {
		t.Errorf("phone no_tender found %q, want %q", got, wantUntended)
	}
	if got := idsOf(phone.searchGarden(homegateway.HomeGatewayGardenSearch{NoPlot: protocol.Ptr(true)})); !slices.Equal(got, wantUntended) {
		t.Errorf("phone no_plot found %q, want %q", got, wantUntended)
	}
}
