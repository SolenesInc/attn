package daemon_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

func (p *testPhone) showsGarden(match func([]homegateway.HomeGatewaySeed) bool) []homegateway.HomeGatewaySeed {
	p.t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		if p.seedIDs != nil {
			seeds := []homegateway.HomeGatewaySeed{}
			for _, id := range p.seedIDs {
				seeds = append(seeds, p.seeds[id])
			}
			if match(seeds) {
				return seeds
			}
		}
		p.receive(guard, "a matching garden")
	}
}

func (p *testPhone) request(message any, requestID string) []byte {
	p.t.Helper()
	p.send(message)
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		frame := p.receive(guard, "the answer to "+requestID)
		var head struct {
			RequestID string `json:"request_id"`
		}
		_ = json.Unmarshal(frame, &head)
		if head.RequestID == requestID {
			return frame
		}
	}
}

func (p *testPhone) readSeed(seedID string) (homegateway.HomeGatewaySeedDetail, string) {
	p.t.Helper()
	requestID := uuid.NewString()
	frame := p.request(homegateway.HomeGatewaySeedGet{Cmd: "seed_get", RequestID: requestID, SeedID: seedID}, requestID)
	var detail homegateway.HomeGatewaySeedDetail
	var failed homegateway.HomeGatewaySeedError
	_ = json.Unmarshal(frame, &detail)
	if detail.Event == "seed_error" {
		_ = json.Unmarshal(frame, &failed)
		return detail, failed.Message
	}
	if detail.Event != "seed_detail" {
		p.t.Fatalf("the home answered seed_get with %s", frame)
	}
	return detail, ""
}

func (p *testPhone) seedCommand(message any, requestID string) string {
	p.t.Helper()
	var result homegateway.HomeGatewaySeedResult
	if err := json.Unmarshal(p.request(message, requestID), &result); err != nil || result.Event != "seed_result" {
		p.t.Fatalf("the home answered %+v (%v), want seed_result", result, err)
	}
	return protocol.Deref(result.Error)
}

func (p *testPhone) note(seedID, body string) string {
	p.t.Helper()
	requestID := uuid.NewString()
	return p.seedCommand(homegateway.HomeGatewaySeedNoteCommand{Cmd: "seed_note", RequestID: requestID, SeedID: seedID, Body: body}, requestID)
}

func (p *testPhone) move(seedID string, verb homegateway.HomeGatewaySeedVerb, text string) string {
	p.t.Helper()
	requestID := uuid.NewString()
	return p.seedCommand(homegateway.HomeGatewaySeedMove{Cmd: "seed_move", RequestID: requestID, SeedID: seedID, Verb: verb, Text: text}, requestID)
}

func gardenByID(seeds []homegateway.HomeGatewaySeed) map[string]homegateway.HomeGatewaySeed {
	out := map[string]homegateway.HomeGatewaySeed{}
	for _, seed := range seeds {
		out[seed.ID] = seed
	}
	return out
}

func TestPhoneResolvesAskMentionsBeyondItsGarden(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	profile := app.SelectedProfile()
	if err := w.InjectSession("mine", "mine", w.Path("mine"), "claude", profile); err != nil {
		t.Fatal(err)
	}
	old := plantSeedAs(t, cli, "mine", "Old phone work")
	if _, err := cli.SeedTransition("mine", old, "harvest", "done", false, client.SeedTransitionOptions{}); err != nil {
		t.Fatal(err)
	}
	w.advance(25 * time.Hour)
	asked, err := cli.AskOpen("mine", "", "Read "+old+" and old-phone-work.\n\n"+cacheAsk, "", w.Path("mine"))
	if err != nil {
		t.Fatal(err)
	}
	phone := connectPhone(t, w, "phone", profile)
	phone.welcomed()
	phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 1 })
	phone.showsGarden(func(seeds []homegateway.HomeGatewaySeed) bool { return len(seeds) == 0 })
	read := func() []homegateway.HomeGatewaySeedMention {
		t.Helper()
		id := uuid.NewString()
		frame := phone.request(homegateway.HomeGatewayAskSeedMentions{Cmd: "ask_seed_mentions", RequestID: id, AskID: asked.ID}, id)
		var result homegateway.HomeGatewayAskSeedMentionsResult
		if err := json.Unmarshal(frame, &result); err != nil || result.Event != "ask_seed_mentions_result" || result.Error != nil {
			t.Fatalf("phone lookup = %s (%v)", frame, err)
		}
		return result.Mentions
	}
	for _, text := range []string{old, "old-phone-work"} {
		if !slices.Contains(read(), homegateway.HomeGatewaySeedMention{Text: text, SeedID: old}) {
			t.Errorf("phone did not resolve %s outside its garden", text)
		}
	}
	plantSeedAs(t, cli, "mine", "Old phone work")
	if slices.ContainsFunc(read(), func(mention homegateway.HomeGatewaySeedMention) bool { return mention.Text == "old-phone-work" }) {
		t.Error("phone resolved an ambiguous slug")
	}
}

func TestHomeGatewayShowsThePairedProfilesGardenAndTendsItAsTheDesktopDoes(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	personal := app.SelectedProfile()
	work := createProfile(app, "Work")
	for _, s := range []struct{ id, profile string }{{"mine", personal}, {"theirs", work.ID}} {
		if err := w.InjectSession(s.id, s.id+" label", w.Path(s.id), "claude", s.profile); err != nil {
			t.Fatal(err)
		}
	}
	plant := func(session, title, body, partOf string) string {
		t.Helper()
		planted, err := cli.SeedPlant(protocol.SessionID(session), title, body, partOf, "")
		if err != nil {
			t.Fatalf("planting %s: %v", title, err)
		}
		return planted.ID
	}
	planted, err := cli.SeedPlot("mine", client.Plot{
		Title: "Ship the phone", Body: protocol.Ptr("# Plan\n\nThe phone reads the **Garden**."),
		Children: []client.PlotChild{
			{Title: "Read seeds", Body: protocol.Ptr("List and read.")},
			{Title: "Move seeds", Body: protocol.Ptr("Park and harvest."), After: []string{"read-seeds"}},
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	plot, first, second := planted.Crown.ID, planted.Children[0].ID, planted.Children[1].ID
	if _, err := cli.SeedTransition("mine", first, "tend", "", false, client.SeedTransitionOptions{}); err != nil {
		t.Fatal(err)
	}
	elsewhere := plant("theirs", "Work only", "Not for the personal phone.", "")

	phone := connectPhone(t, w, "phone", personal)
	phone.welcomed()
	seeds := gardenByID(phone.showsGarden(func(seeds []homegateway.HomeGatewaySeed) bool { return len(seeds) == 3 }))
	if _, leaked := seeds[elsewhere]; leaked || seeds[plot].ID == "" || seeds[first].ID == "" || seeds[second].ID == "" {
		t.Fatalf("the personal phone's garden is %v, want the plot and both children, without %s", phone.seedIDs, elsewhere)
	}
	if got := seeds[plot]; got.Progress == nil || got.Progress.Total != 2 || got.Progress.Growing != 1 || got.Progress.Blocked != 1 || got.Ready {
		t.Fatalf("the plot reads %+v, want two children, one growing and one blocked", got)
	}
	if got := seeds[first]; got.Status != homegateway.HomeGatewaySeedStatusGrowing || !got.Claimed || protocol.Deref(got.Tender) == "" || protocol.Deref(got.PlotID) != plot {
		t.Fatalf("the tended child reads %+v, want growing, claimed by mine, in the plot", got)
	}
	if got := seeds[second]; !slices.Equal(got.WaitsFor, []string{first}) || got.Ready {
		t.Fatalf("the blocked child reads %+v, want it waiting for %s", got, first)
	}

	detail, failure := phone.readSeed(plot)
	if children := gardenByID(detail.Children); failure != "" || !strings.Contains(detail.Body, "The phone reads the **Garden**.") || len(children) != 2 || children[first].ID == "" || children[second].ID == "" {
		t.Fatalf("reading the plot gave %+v (%s), want its body and both children", detail, failure)
	}
	if _, failure := phone.readSeed(elsewhere); !strings.Contains(failure, "no seed "+elsewhere+" is planted here") {
		t.Fatalf("reading another profile's seed failed with %q, want it to read as absent", failure)
	}

	if failure := phone.note(first, "Checked from the phone."); failure != "" {
		t.Fatalf("noting: %s", failure)
	}
	detail, _ = phone.readSeed(first)
	if len(detail.Log) == 0 || detail.Log[0].Body != "Checked from the phone." || detail.Log[0].Author != "the user" || detail.LogTotal != len(detail.Log) {
		t.Fatalf("the log after the note reads %+v, want the user's note newest", detail.Log)
	}
	if failure := phone.note(elsewhere, "Not mine to note."); !strings.Contains(failure, "no seed "+elsewhere) {
		t.Fatalf("noting another profile's seed failed with %q, want it to read as absent", failure)
	}
	if theirs, err := cli.SeedNotes("theirs", elsewhere, client.SeedNotesQuery{}); err != nil || theirs.Total != 0 {
		t.Fatalf("the work seed's log holds %+v (%v) after the refused note, want nothing", theirs, err)
	}

	if failure := phone.move(first, homegateway.HomeGatewaySeedVerbPark, "Waiting on the phone build."); failure != "" {
		t.Fatalf("parking the tended seed: %s", failure)
	}
	seeds = gardenByID(phone.showsGarden(func(seeds []homegateway.HomeGatewaySeed) bool {
		return gardenByID(seeds)[first].Status == homegateway.HomeGatewaySeedStatusParked
	}))
	if got := seeds[first]; got.Claimed || got.Tender != nil {
		t.Fatalf("the parked seed reads %+v, want its claim released", got)
	}
	detail, _ = phone.readSeed(first)
	if !slices.ContainsFunc(detail.Log, func(entry homegateway.HomeGatewaySeedLogEntry) bool {
		return strings.Contains(entry.Body, "Waiting on the phone build.")
	}) {
		t.Fatalf("the parked seed's log %+v, want the park's comment", detail.Log)
	}

	if failure := phone.move(second, homegateway.HomeGatewaySeedVerbHarvest, ""); !strings.Contains(failure, "records what got done") {
		t.Fatalf("harvesting without a reason failed with %q, want the reason asked for", failure)
	}
	if failure := phone.move(second, homegateway.HomeGatewaySeedVerbHarvest, "Moves work from the phone."); failure != "" {
		t.Fatalf("harvesting: %s", failure)
	}
	seeds = gardenByID(phone.showsGarden(func(seeds []homegateway.HomeGatewaySeed) bool {
		return gardenByID(seeds)[second].Status == homegateway.HomeGatewaySeedStatusHarvested
	}))
	if got := seeds[plot].Progress; got == nil || got.Done != 1 || got.Parked != 1 {
		t.Fatalf("the plot after the harvest reads %+v, want one done and one parked", got)
	}
	if failure := phone.move(second, homegateway.HomeGatewaySeedVerbReplant, "Harvested by mistake."); failure != "" {
		t.Fatalf("replanting the seed closed a moment ago: %s", failure)
	}
	phone.showsGarden(func(seeds []homegateway.HomeGatewaySeed) bool {
		return gardenByID(seeds)[second].Status == homegateway.HomeGatewaySeedStatusPlanted
	})
	if failure := phone.move(second, homegateway.HomeGatewaySeedVerbHarvest, "Moves work from the phone."); failure != "" {
		t.Fatalf("harvesting again: %s", failure)
	}
	detail, _ = phone.readSeed(plot)
	if harvested := gardenByID(detail.Children)[second]; harvested.Status != homegateway.HomeGatewaySeedStatusHarvested || protocol.Deref(harvested.Reason) != "Moves work from the phone." {
		t.Fatalf("the plot's children read %+v, want the harvested one with its reason", detail.Children)
	}

	if failure := phone.move(elsewhere, homegateway.HomeGatewaySeedVerbWither, "Not mine to close."); !strings.Contains(failure, "no seed "+elsewhere) {
		t.Fatalf("withering another profile's seed failed with %q, want it to read as absent", failure)
	}
	shown, err := cli.SeedShow("theirs", elsewhere)
	if err != nil || shown.Seed.Status != "planted" {
		t.Fatalf("the work seed after the refused move: %+v, %v", shown, err)
	}
}

func (p *testPhone) endWait(seedID string, action homegateway.HomeGatewaySeedWaitAction) string {
	p.t.Helper()
	requestID := uuid.NewString()
	return p.seedCommand(homegateway.HomeGatewaySeedWaitEndCommand{Cmd: "seed_wait_end", RequestID: requestID, SeedID: seedID, Action: action}, requestID)
}

func (p *testPhone) showsWait(seedID string, match func(*homegateway.HomeGatewaySeedWait) bool) homegateway.HomeGatewaySeedWait {
	p.t.Helper()
	seeds := gardenByID(p.showsGarden(func(seeds []homegateway.HomeGatewaySeed) bool {
		wait := gardenByID(seeds)[seedID].Wait
		return wait != nil && match(wait)
	}))
	return *seeds[seedID].Wait
}

func TestThePhoneShowsASeedsWaitAndWakesOrCancelsItAsTheWaitingSectionDoes(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session, seed := string(delegated.SessionID), delegated.SeedID
	tender := w.Launched(session)
	tender.Prompted()
	asTender := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), delegated.SessionID)
	if _, err := asTender.SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h", Stay: true}); err != nil {
		t.Fatalf("seed wait --stay: %v", err)
	}
	closePane(app, sessionPane{session: session})
	awaitClosed(app, session)

	phone := connectPhone(t, w, "phone", protocol.Deref(delegated.ProfileID))
	phone.welcomed()
	open := phone.showsWait(seed, func(wait *homegateway.HomeGatewaySeedWait) bool {
		return wait.Ended == nil && wait.Wakes == homegateway.HomeGatewayWaitWakesClosedSession
	})
	if open.Note != waitNote || !open.Deadline.Equal(w.clock.Now().Add(6*time.Hour).Truncate(time.Second).UTC()) || protocol.Deref(open.TenderSession) == "" ||
		open.Check == nil || open.Check.State != homegateway.HomeGatewayWakeCheckStateOk {
		t.Fatalf("the phone shows the wait as %+v, want its note, its deadline, the closed session it resumes and a wake check that is ok", open)
	}

	if failure := phone.endWait(seed, homegateway.HomeGatewaySeedWaitActionWakeNow); failure != "" {
		t.Fatalf("Wake now from the phone: %s", failure)
	}
	resumed := w.Launched(session)
	if !resumed.Resumed || resumed.ConversationID != tender.ConversationID || !strings.Contains(resumed.DeliveredPrompt(), waitNote) {
		t.Fatalf("Wake now ran %s %q delivering %q, want it resuming conversation %s with the note", resumed.Harness, resumed.Argv, resumed.DeliveredPrompt(), tender.ConversationID)
	}
	if mail := seedMail(t, cli, session, seed); len(mail) != 1 {
		t.Fatalf("the woken tender's seed mailbox holds %+v, want the wake", mail)
	}
	woken := phone.showsWait(seed, func(wait *homegateway.HomeGatewaySeedWait) bool { return wait.Ended != nil })
	if woken.Ended.Cause != homegateway.HomeGatewayWaitEndCauseWakeNow || protocol.Deref(woken.Ended.Woke) == "" || woken.Check != nil {
		t.Fatalf("after Wake now the phone shows %+v, want it ended by wake_now, naming who woke", woken.Ended)
	}

	if _, err := asTender.SeedWait(seed, client.SeedWaitOptions{Note: "Check again tomorrow.", In: "20h", Stay: true}); err != nil {
		t.Fatalf("seed wait again: %v", err)
	}
	phone.showsWait(seed, func(wait *homegateway.HomeGatewaySeedWait) bool {
		return wait.Ended == nil && wait.Note == "Check again tomorrow."
	})
	if failure := phone.endWait(seed, homegateway.HomeGatewaySeedWaitActionCancel); failure != "" {
		t.Fatalf("Cancel from the phone: %s", failure)
	}
	canceled := phone.showsWait(seed, func(wait *homegateway.HomeGatewaySeedWait) bool { return wait.Ended != nil })
	if canceled.Ended.Cause != homegateway.HomeGatewayWaitEndCauseCanceled || canceled.Ended.Woke != nil {
		t.Fatalf("after Cancel the phone shows %+v, want it canceled, waking nobody", canceled.Ended)
	}
	if failure := phone.endWait(seed, homegateway.HomeGatewaySeedWaitActionWakeNow); !strings.Contains(failure, "no longer waits") {
		t.Fatalf("Wake now on an ended wait answered %q, want the home to say it no longer waits", failure)
	}
}

func TestHomeGatewaySendsASeedsNewestLogThatFitsAFrameAndSaysWhenItsBodyCannot(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	if err := w.InjectSession("mine", "mine", w.Path("mine"), "claude", app.SelectedProfile()); err != nil {
		t.Fatal(err)
	}
	busy, err := cli.SeedPlant("mine", "A busy seed", "Short body.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	for i := range 6 {
		if _, err := cli.SeedNote("mine", busy.ID, fmt.Sprintf("entry %d %s", i, strings.Repeat("x", 25_000)), "", false, nil); err != nil {
			t.Fatal(err)
		}
	}
	vast, err := cli.SeedPlant("mine", "A vast plan", strings.Repeat("plan ", 20_000), "", "")
	if err != nil {
		t.Fatal(err)
	}

	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()
	detail, failure := phone.readSeed(busy.ID)
	if failure != "" || detail.LogTotal != 6 || len(detail.Log) != 2 || !strings.HasPrefix(detail.Log[0].Body, "entry 5 ") || !strings.HasPrefix(detail.Log[1].Body, "entry 4 ") || detail.Body != "Short body." {
		t.Fatalf("the busy seed arrived with %d of %d entries (%s), want its body and the newest two of six 25 KB entries", len(detail.Log), detail.LogTotal, failure)
	}
	detail, failure = phone.readSeed(vast.ID)
	if failure != "" || detail.Body != "" || protocol.Deref(detail.BodyTooLargeBytes) != 100_000 || protocol.Deref(detail.MaxFrameBytes) != cloudlink.MaxMessageBytes {
		t.Fatalf("the vast seed arrived as body %d bytes, too large %v of max %v (%s), want no body and both sizes", len(detail.Body), detail.BodyTooLargeBytes, detail.MaxFrameBytes, failure)
	}
}

func (p *testPhone) seedChangesUntil(seedID string) []string {
	p.t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	var changed []string
	for {
		frame := p.receive(guard, "seed_changed for "+seedID)
		var message homegateway.HomeGatewaySeedChanged
		if json.Unmarshal(frame, &message) != nil || message.Event != "seed_changed" {
			continue
		}
		changed = append(changed, message.SeedID)
		if message.SeedID == seedID {
			return changed
		}
	}
}

func TestHomeGatewayTellsThePhoneWhenASeedsNotesOrBodyChange(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	personal := app.SelectedProfile()
	work := createProfile(app, "Work")
	for _, s := range []struct{ id, profile string }{{"mine", personal}, {"theirs", work.ID}} {
		if err := w.InjectSession(s.id, s.id+" label", w.Path(s.id), "claude", s.profile); err != nil {
			t.Fatal(err)
		}
	}
	open, err := cli.SeedPlant("mine", "Open on the phone", "The first plan.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	elsewhere, err := cli.SeedPlant("theirs", "Work only", "Not for the personal phone.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	phone := connectPhone(t, w, "phone", personal)
	phone.welcomed()
	phone.readSeed(open.ID)

	if _, err := cli.SeedNote("theirs", elsewhere.ID, "Work goes on.", "", false, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := cli.SeedNote("mine", open.ID, "Handing off: read the new plan.", "handoff", false, nil); err != nil {
		t.Fatal(err)
	}
	changed := phone.seedChangesUntil(open.ID)
	detail, _ := phone.readSeed(open.ID)
	if len(detail.Log) == 0 || detail.Log[0].Body != "Handing off: read the new plan." {
		t.Fatalf("after seed_changed the seed's log reads %+v, want the handoff newest", detail.Log)
	}

	if _, err := cli.WithGardenProfile("", "mine").SeedEdit(open.ID, "The second plan.", garden.BodySHA256("The first plan."), ""); err != nil {
		t.Fatal(err)
	}
	changed = append(changed, phone.seedChangesUntil(open.ID)...)
	detail, _ = phone.readSeed(open.ID)
	if detail.Body != "The second plan." {
		t.Fatalf("after seed_changed the seed's body reads %q, want the edit", detail.Body)
	}
	if slices.Contains(changed, elsewhere.ID) {
		t.Fatalf("the personal phone heard seed_changed for %v, which includes the work seed %s", changed, elsewhere.ID)
	}
}
