package daemon_test

import (
	"encoding/base64"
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

func TestHomeGatewayShowsThePairedProfilesGardenAndTendsItAsTheDesktopDoes(t *testing.T) {
	inProcess(t, needsPhoneStream)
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
	inProcess(t, needsPhoneStream)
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
	if open.Note != waitNote || !open.Deadline.Equal(w.now().Add(6*time.Hour).Truncate(time.Second).UTC()) || protocol.Deref(open.TenderSession) == "" ||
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
	inProcess(t, needsPhoneStream)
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
	if failure != "" || detail.Body != "" || protocol.Deref(detail.BodyTooLargeBytes) != 100_000 || protocol.Deref(detail.MaxFrameBytes) != cloudlink.MaxMessageBytes || protocol.Deref(detail.BodySha256) != garden.BodySHA256(strings.Repeat("plan ", 20_000)) {
		t.Fatalf("the vast seed arrived as body %d bytes, too large %v of max %v, sha %v (%s), want no body, both sizes, and body_sha256", len(detail.Body), detail.BodyTooLargeBytes, detail.MaxFrameBytes, detail.BodySha256, failure)
	}
}

func (p *testPhone) readSeedBodyChunk(seedID string, offset int, sha *string) (*homegateway.HomeGatewaySeedBodyChunk, *homegateway.HomeGatewaySeedBodyMismatch, string) {
	p.t.Helper()
	requestID := "seed-body-" + uuid.NewString()
	frame := p.request(homegateway.HomeGatewaySeedBodyGet{
		Cmd:        "seed_body_get",
		RequestID:  requestID,
		SeedID:     seedID,
		Offset:     offset,
		BodySha256: sha,
	}, requestID)
	var head struct {
		Event string `json:"event"`
	}
	if err := json.Unmarshal(frame, &head); err != nil {
		p.t.Fatal(err)
	}
	switch head.Event {
	case "seed_body_chunk":
		var chunk homegateway.HomeGatewaySeedBodyChunk
		if err := json.Unmarshal(frame, &chunk); err != nil {
			p.t.Fatal(err)
		}
		return &chunk, nil, ""
	case "seed_body_mismatch":
		var mismatch homegateway.HomeGatewaySeedBodyMismatch
		if err := json.Unmarshal(frame, &mismatch); err != nil {
			p.t.Fatal(err)
		}
		return nil, &mismatch, ""
	case "seed_error":
		var failed homegateway.HomeGatewaySeedError
		if err := json.Unmarshal(frame, &failed); err != nil {
			p.t.Fatal(err)
		}
		return nil, nil, failed.Message
	default:
		p.t.Fatalf("unexpected reply to seed_body_get: %s", frame)
		return nil, nil, ""
	}
}

func (p *testPhone) readChunkedSeedBody(seedID string, sha string) (string, int) {
	p.t.Helper()
	var buf []byte
	chunks := 0
	for {
		chunk, mismatch, failure := p.readSeedBodyChunk(seedID, len(buf), &sha)
		if failure != "" {
			p.t.Fatalf("seed_body_get failed at offset %d: %s", len(buf), failure)
		}
		if mismatch != nil {
			p.t.Fatalf("unexpected mismatch at offset %d: %+v", len(buf), mismatch)
		}
		data, err := base64.StdEncoding.DecodeString(chunk.DataBase64)
		if err != nil {
			p.t.Fatal(err)
		}
		if chunk.Offset != len(buf) || chunk.BodySha256 != sha {
			p.t.Fatalf("chunk offset=%d sha=%s, want offset=%d sha=%s", chunk.Offset, chunk.BodySha256, len(buf), sha)
		}
		buf = append(buf, data...)
		chunks++
		if len(buf) == chunk.Size {
			if garden.BodySHA256(string(buf)) != sha {
				p.t.Fatalf("reassembled sha mismatch")
			}
			return string(buf), chunks
		}
		if len(data) == 0 {
			p.t.Fatalf("empty chunk at offset %d of %d", len(buf), chunk.Size)
		}
	}
}

func TestHomeGatewayStreamsOversizedSeedBodiesPinnedBySHA256(t *testing.T) {
	inProcess(t, needsPhoneStream)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	personal := app.SelectedProfile()
	work := createProfile(app, "Work")
	for _, s := range []struct{ id, profile string }{{"mine", personal}, {"theirs", work.ID}} {
		if err := w.InjectSession(s.id, s.id, w.Path(s.id), "claude", s.profile); err != nil {
			t.Fatal(err)
		}
	}
	// Multi-byte UTF-8 glyphs cross 40 KiB chunk boundaries cleanly when reassembled as raw UTF-8 bytes.
	initialBody := strings.Repeat("plan — 日本語 🚀\n", 5_500)
	if len(initialBody) <= cloudlink.MaxMessageBytes {
		t.Fatalf("test fixture must exceed cloudlink.MaxMessageBytes=%d, got %d", cloudlink.MaxMessageBytes, len(initialBody))
	}
	vast, err := cli.SeedPlant("mine", "Oversized plan", initialBody, "", "")
	if err != nil {
		t.Fatal(err)
	}
	elsewhere, err := cli.SeedPlant("theirs", "Work secret", "Work only.", "", "")
	if err != nil {
		t.Fatal(err)
	}

	phone := connectPhone(t, w, "phone", personal)
	phone.welcomed()
	detail, failure := phone.readSeed(vast.ID)
	if failure != "" || detail.Body != "" || protocol.Deref(detail.BodyTooLargeBytes) != len(initialBody) || protocol.Deref(detail.BodySha256) != garden.BodySHA256(initialBody) {
		t.Fatalf("vast detail = body(%d) too_large=%v sha=%v err=%q", len(detail.Body), detail.BodyTooLargeBytes, detail.BodySha256, failure)
	}

	got, chunks := phone.readChunkedSeedBody(vast.ID, *detail.BodySha256)
	if got != initialBody || chunks < 2 {
		t.Fatalf("chunked body matched=%v across %d chunks, want exact match across >=2 chunks", got == initialBody, chunks)
	}

	// Mutate mid-transfer (including shrinking past the requested offset) and verify mismatch-restart.
	firstChunk, mismatch, failure := phone.readSeedBodyChunk(vast.ID, 0, detail.BodySha256)
	if failure != "" || mismatch != nil || firstChunk == nil {
		t.Fatalf("first chunk failed: chunk=%v mismatch=%v failure=%q", firstChunk, mismatch, failure)
	}
	firstData, err := base64.StdEncoding.DecodeString(firstChunk.DataBase64)
	if err != nil {
		t.Fatal(err)
	}
	shorterBody := "Revised short plan after edit."
	if _, err := cli.WithGardenProfile("", "mine").SeedEdit(vast.ID, shorterBody, garden.BodySHA256(initialBody), ""); err != nil {
		t.Fatal(err)
	}
	chunkAfterEdit, mismatchAfterEdit, failureAfterEdit := phone.readSeedBodyChunk(vast.ID, len(firstData), detail.BodySha256)
	if failureAfterEdit != "" || chunkAfterEdit != nil || mismatchAfterEdit == nil {
		t.Fatalf("after mid-transfer edit got chunk=%v mismatch=%v failure=%q, want seed_body_mismatch", chunkAfterEdit, mismatchAfterEdit, failureAfterEdit)
	}
	if mismatchAfterEdit.BodySha256 != garden.BodySHA256(shorterBody) || mismatchAfterEdit.Size != len(shorterBody) {
		t.Fatalf("mismatch = %+v, want sha=%s size=%d", mismatchAfterEdit, garden.BodySHA256(shorterBody), len(shorterBody))
	}
	restarted, _ := phone.readChunkedSeedBody(vast.ID, mismatchAfterEdit.BodySha256)
	if restarted != shorterBody {
		t.Fatalf("restarted body = %q, want %q", restarted, shorterBody)
	}

	// Profile isolation and out-of-range offsets refuse with seed_error.
	if _, _, otherErr := phone.readSeedBodyChunk(elsewhere.ID, 0, nil); !strings.Contains(otherErr, "no seed") {
		t.Fatalf("cross-profile seed_body_get got %q, want not-found refusal", otherErr)
	}
	if _, _, badOffset := phone.readSeedBodyChunk(vast.ID, len(shorterBody)+1, &mismatchAfterEdit.BodySha256); !strings.Contains(badOffset, "outside") {
		t.Fatalf("out-of-range offset got %q, want outside-range error", badOffset)
	}
	if _, _, negOffset := phone.readSeedBodyChunk(vast.ID, -1, &mismatchAfterEdit.BodySha256); !strings.Contains(negOffset, "outside") {
		t.Fatalf("negative offset got %q, want outside-range error", negOffset)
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
	inProcess(t, needsPhoneStream)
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
