package daemon_test

import (
	"encoding/base64"
	"encoding/json"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func (p *testPhone) welcomedAPI(api int) homegateway.HomeGatewayWelcome {
	p.t.Helper()
	p.hello(api)
	var welcome homegateway.HomeGatewayWelcome
	p.next("welcome", &welcome)
	return welcome
}

func (p *testPhone) readSeedBodyChunkFormat(seedID string, offset int, sha *string, format *homegateway.HomeGatewaySeedBodyFormat) (*homegateway.HomeGatewaySeedBodyChunk, *homegateway.HomeGatewaySeedBodyMismatch, string) {
	p.t.Helper()
	requestID := "seed-body-" + uuid.NewString()
	frame := p.request(homegateway.HomeGatewaySeedBodyGet{
		Cmd:        "seed_body_get",
		RequestID:  requestID,
		SeedID:     seedID,
		Offset:     offset,
		BodySha256: sha,
		Format:     format,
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

func (p *testPhone) readChunkedSeedBodyFormat(seedID, sha string, format *homegateway.HomeGatewaySeedBodyFormat) (string, int) {
	p.t.Helper()
	var buf []byte
	chunks := 0
	for {
		chunk, mismatch, failure := p.readSeedBodyChunkFormat(seedID, len(buf), &sha, format)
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

func (p *testPhone) toggleSeedBlock(seedID, blockID string, checked bool, bodyDocSha string) homegateway.HomeGatewaySeedResult {
	p.t.Helper()
	requestID := "seed-toggle-" + uuid.NewString()
	frame := p.request(homegateway.HomeGatewaySeedBlockToggle{
		Cmd:           "seed_block_toggle",
		RequestID:     requestID,
		SeedID:        seedID,
		BlockID:       blockID,
		Checked:       checked,
		BodyDocSha256: bodyDocSha,
	}, requestID)
	var result homegateway.HomeGatewaySeedResult
	if err := json.Unmarshal(frame, &result); err != nil || result.Event != "seed_result" {
		p.t.Fatalf("seed_block_toggle answered %s (%v), want seed_result", frame, err)
	}
	return result
}

func TestHomeGatewayAttnDocVersionSkewAndFlagOffSafety(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "attn_docs_enabled", "true")
	personal := app.SelectedProfile()
	if err := w.InjectSession("mine", "mine", w.Path("mine"), "claude", personal); err != nil {
		t.Fatal(err)
	}

	richSeed, err := cli.SeedPlant("mine", "Rich phone plan", "# Plan\n\nInitial.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := cli.SeedNote("mine", richSeed.ID, "Keep **log** as markdown.", "note", false, nil); err != nil {
		t.Fatal(err)
	}
	richDoc := attndoc.Doc{
		V: attndoc.SchemaVersion,
		Blocks: []attndoc.Block{
			{ID: "b_h1", T: attndoc.BlockHeading1, C: []attndoc.Run{{Text: "Phone Plan"}}},
			{
				ID:    "b_callout",
				T:     attndoc.BlockCallout,
				Attrs: map[string]json.RawMessage{"tone": json.RawMessage(`"warning"`)},
				Kids: []attndoc.Block{
					{
						ID:    "b_todo_1",
						T:     attndoc.BlockTodo,
						Attrs: map[string]json.RawMessage{"checked": json.RawMessage(`false`)},
						C:     []attndoc.Run{{Text: "Ship native phone view"}},
					},
				},
			},
		},
	}
	canonicalRich, err := attndoc.MarshalCanonical(richDoc)
	if err != nil {
		t.Fatal(err)
	}
	seedDocViaBlockOT(t, app, richSeed.ID, richDoc)

	legacySeed, err := cli.SeedPlant("mine", "Legacy seed", "# Legacy\n\nPlain markdown body.", "", "")
	if err != nil {
		t.Fatal(err)
	}

	oldPhone := connectPhone(t, w, "phone-api25", personal)
	if welcome := oldPhone.welcomedAPI(25); welcome.API != 25 {
		t.Fatalf("oldPhone negotiated api=%d, want 25", welcome.API)
	}
	oldRich, failure := oldPhone.readSeed(richSeed.ID)
	if failure != "" {
		t.Fatalf("oldPhone readSeed(rich): %s", failure)
	}
	if oldRich.BodyDocJson != nil || oldRich.BodyDocSha256 != nil || oldRich.BodyDocTooLargeBytes != nil {
		t.Fatalf("old phone api 25 received A1 fields: json=%v sha=%v tooLarge=%v", oldRich.BodyDocJson, oldRich.BodyDocSha256, oldRich.BodyDocTooLargeBytes)
	}
	if !strings.Contains(oldRich.Body, "Phone Plan") || !strings.Contains(oldRich.Body, "Ship native phone view") {
		t.Fatalf("old phone api 25 body = %q, want derived GFM markdown", oldRich.Body)
	}

	newPhone := connectPhone(t, w, "phone-api26", personal)
	if welcome := newPhone.welcomedAPI(homegateway.APIVersion); welcome.API != homegateway.APIVersion {
		t.Fatalf("newPhone negotiated api=%d, want %d", welcome.API, homegateway.APIVersion)
	}
	newRich, failure := newPhone.readSeed(richSeed.ID)
	if failure != "" {
		t.Fatalf("newPhone readSeed(rich): %s", failure)
	}
	if newRich.Body != "" || newRich.BodyDocJson == nil || *newRich.BodyDocJson != string(canonicalRich) {
		t.Fatalf("newPhone rich detail body=%q doc=%v, want empty body and canonical A1 JSON", newRich.Body, newRich.BodyDocJson)
	}
	if protocol.Deref(newRich.BodyDocSha256) != garden.BodySHA256(string(canonicalRich)) {
		t.Fatalf("newPhone rich body_doc_sha256=%v, want %s", newRich.BodyDocSha256, garden.BodySHA256(string(canonicalRich)))
	}
	if !strings.Contains(func() string {
		var parts []string
		for _, entry := range newRich.Log {
			parts = append(parts, entry.Body)
		}
		return strings.Join(parts, "\n")
	}(), "Keep **log** as markdown.") {
		t.Fatalf("newPhone rich log = %+v, want markdown log entry preserved", newRich.Log)
	}

	newLegacy, failure := newPhone.readSeed(legacySeed.ID)
	if failure != "" {
		t.Fatalf("newPhone readSeed(legacy): %s", failure)
	}
	if newLegacy.Body != "" || newLegacy.BodyDocJson == nil {
		t.Fatalf("newPhone with flag on got legacy body=%q doc=%v, want lazily decoded A1 JSON", newLegacy.Body, newLegacy.BodyDocJson)
	}
	parsedLegacy, err := attndoc.ParseStrict([]byte(*newLegacy.BodyDocJson))
	if err != nil || !strings.Contains(attndoc.PlainText(parsedLegacy), "Plain markdown body.") {
		t.Fatalf("lazily decoded legacy A1 = %q (%v)", *newLegacy.BodyDocJson, err)
	}

	setSetting(t, app, "attn_docs_enabled", "false")
	richFlagOff, failure := newPhone.readSeed(richSeed.ID)
	if failure != "" || richFlagOff.BodyDocJson == nil || *richFlagOff.BodyDocJson != string(canonicalRich) {
		t.Fatalf("with flag off, stored A1 seed returned doc=%v err=%q, want canonical A1 preserved", richFlagOff.BodyDocJson, failure)
	}
	legacyFlagOff, failure := newPhone.readSeed(legacySeed.ID)
	if failure != "" || legacyFlagOff.BodyDocJson != nil || !strings.Contains(legacyFlagOff.Body, "Plain markdown body.") {
		t.Fatalf("with flag off, untouched legacy seed returned body=%q doc=%v err=%q, want plain markdown", legacyFlagOff.Body, legacyFlagOff.BodyDocJson, failure)
	}
}

func TestHomeGatewayStreamsOversizedAttnDocSeedsAndRestartsOnMismatch(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "attn_docs_enabled", "true")
	personal := app.SelectedProfile()
	if err := w.InjectSession("mine", "mine", w.Path("mine"), "claude", personal); err != nil {
		t.Fatal(err)
	}

	var sb strings.Builder
	sb.WriteString("# Oversized A1 Plan\n\n")
	for range 320 {
		sb.WriteString("- [ ] Verify relay chunk boundary — 日本語 🚀 " + strings.Repeat("alpha ", 30) + "\n")
	}
	initialBody := sb.String()
	expectedDoc, err := attndoc.MarshalCanonical(attndoc.ImportMarkdown(initialBody))
	if err != nil {
		t.Fatal(err)
	}
	if len(initialBody) <= cloudlink.MaxMessageBytes || len(expectedDoc) <= cloudlink.MaxMessageBytes {
		t.Fatalf("fixture too small: md=%d a1=%d limit=%d", len(initialBody), len(expectedDoc), cloudlink.MaxMessageBytes)
	}
	vast, err := cli.SeedPlant("mine", "Vast A1 plan", initialBody, "", "")
	if err != nil {
		t.Fatal(err)
	}

	oldPhone := connectPhone(t, w, "phone-api25", personal)
	oldPhone.welcomedAPI(25)
	oldDetail, failure := oldPhone.readSeed(vast.ID)
	if failure != "" || oldDetail.Body != "" || oldDetail.BodyDocTooLargeBytes != nil || protocol.Deref(oldDetail.BodyTooLargeBytes) != len(initialBody) {
		t.Fatalf("oldPhone oversized detail = mdTooLarge=%v a1TooLarge=%v err=%q", oldDetail.BodyTooLargeBytes, oldDetail.BodyDocTooLargeBytes, failure)
	}
	gotMD, mdChunks := oldPhone.readChunkedSeedBodyFormat(vast.ID, *oldDetail.BodySha256, nil)
	if gotMD != initialBody || mdChunks < 2 {
		t.Fatalf("oldPhone streamed md match=%v chunks=%d", gotMD == initialBody, mdChunks)
	}

	newPhone := connectPhone(t, w, "phone-api26", personal)
	newPhone.welcomedAPI(homegateway.APIVersion)
	newDetail, failure := newPhone.readSeed(vast.ID)
	if failure != "" || newDetail.Body != "" || newDetail.BodyDocJson != nil {
		t.Fatalf("newPhone oversized detail unexpectedly sent inline payload: body=%d doc=%v err=%q", len(newDetail.Body), newDetail.BodyDocJson, failure)
	}
	if protocol.Deref(newDetail.BodyDocTooLargeBytes) != len(expectedDoc) || protocol.Deref(newDetail.BodyDocSha256) != garden.BodySHA256(string(expectedDoc)) || protocol.Deref(newDetail.MaxFrameBytes) != cloudlink.MaxMessageBytes {
		t.Fatalf("newPhone oversized metadata = bytes=%v sha=%v max=%v", newDetail.BodyDocTooLargeBytes, newDetail.BodyDocSha256, newDetail.MaxFrameBytes)
	}
	attndocFmt := homegateway.HomeGatewaySeedBodyFormatAttndoc
	gotA1, a1Chunks := newPhone.readChunkedSeedBodyFormat(vast.ID, *newDetail.BodyDocSha256, &attndocFmt)
	if gotA1 != string(expectedDoc) || a1Chunks < 2 {
		t.Fatalf("newPhone streamed A1 match=%v chunks=%d", gotA1 == string(expectedDoc), a1Chunks)
	}

	firstChunk, mismatch, failure := newPhone.readSeedBodyChunkFormat(vast.ID, 0, newDetail.BodyDocSha256, &attndocFmt)
	if failure != "" || mismatch != nil || firstChunk == nil {
		t.Fatalf("first A1 chunk failed: chunk=%v mismatch=%v failure=%q", firstChunk, mismatch, failure)
	}
	firstBytes, err := base64.StdEncoding.DecodeString(firstChunk.DataBase64)
	if err != nil {
		t.Fatal(err)
	}
	shortBody := "# Revised\n\n- [x] Done after restart."
	if _, err := cli.WithGardenProfile("", "mine").SeedEdit(vast.ID, shortBody, garden.BodySHA256(initialBody), ""); err != nil {
		t.Fatal(err)
	}
	chunkAfter, mismatchAfter, failureAfter := newPhone.readSeedBodyChunkFormat(vast.ID, len(firstBytes), newDetail.BodyDocSha256, &attndocFmt)
	if failureAfter != "" || chunkAfter != nil || mismatchAfter == nil {
		t.Fatalf("after mid-transfer edit got chunk=%v mismatch=%v err=%q, want seed_body_mismatch", chunkAfter, mismatchAfter, failureAfter)
	}
	if mismatchAfter.BodySha256 == *newDetail.BodyDocSha256 || mismatchAfter.Size == 0 {
		t.Fatalf("mismatch should report updated canonical A1 doc, got %+v", mismatchAfter)
	}
	restarted, _ := newPhone.readChunkedSeedBodyFormat(vast.ID, mismatchAfter.BodySha256, &attndocFmt)
	if garden.BodySHA256(restarted) != mismatchAfter.BodySha256 || len(restarted) != mismatchAfter.Size {
		t.Fatalf("restarted A1 sha/size mismatch: got sha=%s size=%d want sha=%s size=%d", garden.BodySHA256(restarted), len(restarted), mismatchAfter.BodySha256, mismatchAfter.Size)
	}
	restartedDoc, err := attndoc.ParseStrict([]byte(restarted))
	if err != nil {
		t.Fatalf("restarted A1 invalid canonical JSON: %v\n%s", err, restarted)
	}
	if got := strings.TrimSpace(attndoc.ExportMarkdown(restartedDoc)); got != shortBody {
		t.Fatalf("restarted A1 exported markdown = %q, want %q", got, shortBody)
	}

	badFmt := homegateway.HomeGatewaySeedBodyFormat("xml")
	if _, _, badErr := newPhone.readSeedBodyChunkFormat(vast.ID, 0, nil, &badFmt); !strings.Contains(badErr, "unsupported seed body format") {
		t.Fatalf("unsupported format error = %q, want unsupported seed body format", badErr)
	}
}

func TestHomeGatewaySeedBlockTogglePersistsChecksCASAndSyncsLiveDesktop(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "attn_docs_enabled", "true")
	personal := app.SelectedProfile()
	work := createProfile(app, "Work")
	for _, s := range []struct{ id, profile string }{{"mine", personal}, {"theirs", string(work.ID)}} {
		if err := w.InjectSession(s.id, s.id, w.Path(s.id), "claude", s.profile); err != nil {
			t.Fatal(err)
		}
	}

	seed, err := cli.SeedPlant("mine", "Checklist seed", "# Plan\n\n> [!WARNING]\n> - [ ] Verify LTE handoff\n\nPlain paragraph.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	elsewhere, err := cli.SeedPlant("theirs", "Work checklist", "- [ ] Private work item", "", "")
	if err != nil {
		t.Fatal(err)
	}

	snap := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-live-" + seed.ID),
		Path:      "seed:" + seed.ID,
		SeedID:    protocol.Ptr(seed.ID),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-live-"+seed.ID
	})
	if !snap.Success {
		t.Fatalf("doc_block_open failed: %+v", snap)
	}
	docID := protocol.Deref(snap.Doc)
	clientID := protocol.Deref(snap.Client)
	t.Cleanup(func() {
		app.Send(protocol.DocBlockCloseMessage{Cmd: protocol.CmdDocBlockClose, Doc: docID, Client: clientID})
	})

	phoneA := connectPhone(t, w, "phone-a", personal)
	phoneA.welcomedAPI(homegateway.APIVersion)
	phoneB := connectPhone(t, w, "phone-b", personal)
	phoneB.welcomedAPI(homegateway.APIVersion)

	detail, failure := phoneA.readSeed(seed.ID)
	if failure != "" || detail.BodyDocJson == nil || detail.BodyDocSha256 == nil {
		t.Fatalf("phoneA readSeed: err=%q doc=%v sha=%v", failure, detail.BodyDocJson, detail.BodyDocSha256)
	}
	doc, err := attndoc.ParseStrict([]byte(*detail.BodyDocJson))
	if err != nil {
		t.Fatal(err)
	}
	var todoID, paraID string
	var walk func([]attndoc.Block)
	walk = func(blocks []attndoc.Block) {
		for _, blk := range blocks {
			if blk.T == attndoc.BlockTodo && todoID == "" {
				todoID = blk.ID
			}
			if blk.T == attndoc.BlockParagraph && paraID == "" {
				paraID = blk.ID
			}
			walk(blk.Kids)
		}
	}
	walk(doc.Blocks)
	if todoID == "" || paraID == "" {
		t.Fatalf("expected todo (%q) and paragraph (%q) in %s", todoID, paraID, *detail.BodyDocJson)
	}

	initialSHA := *detail.BodyDocSha256
	res1 := phoneA.toggleSeedBlock(seed.ID, todoID, true, initialSHA)
	if res1.Error != nil || protocol.Deref(res1.BodyDocSha256) == "" || *res1.BodyDocSha256 == initialSHA {
		t.Fatalf("first toggle result = %+v, want success with updated body_doc_sha256", res1)
	}

	broadcast := testworld.Await(app, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID
	})
	var broadcastOps []attndoc.Op
	if err := json.Unmarshal([]byte(broadcast.OpsJson), &broadcastOps); err != nil {
		t.Fatal(err)
	}
	if len(broadcastOps) != 1 || broadcastOps[0].Op != attndoc.OpSetAttr || broadcastOps[0].BlockID != todoID || broadcastOps[0].Key != "checked" || string(broadcastOps[0].Value) != "true" {
		t.Fatalf("desktop broadcast ops = %+v, want single set_attr checked=true on %s", broadcastOps, todoID)
	}

	phoneB.seedChangesUntil(seed.ID)

	shown, err := cli.SeedShow("mine", seed.ID)
	if err != nil || !strings.Contains(shown.Seed.Body, "- [x] Verify LTE handoff") {
		t.Fatalf("SeedShow after toggle = %q (%v), want checked todo", shown.Seed.Body, err)
	}

	phoneC := connectPhone(t, w, "phone-c", personal)
	phoneC.welcomedAPI(homegateway.APIVersion)
	res2 := phoneA.toggleSeedBlock(seed.ID, todoID, false, *res1.BodyDocSha256)
	if res2.Error != nil || protocol.Deref(res2.BodyDocSha256) == "" || *res2.BodyDocSha256 == *res1.BodyDocSha256 {
		t.Fatalf("second coalesced toggle result = %+v, want success with new body_doc_sha256", res2)
	}
	phoneC.seedChangesUntil(seed.ID)
	afterRes2, failure := phoneC.readSeed(seed.ID)
	if failure != "" || afterRes2.BodyDocJson == nil || !strings.Contains(*afterRes2.BodyDocJson, `"checked":false`) {
		t.Fatalf("phoneC readSeed after coalesced toggle = %v (%q), want checked=false", afterRes2.BodyDocJson, failure)
	}
	shown, err = cli.SeedShow("mine", seed.ID)
	if err != nil || !strings.Contains(shown.Seed.Body, "- [ ] Verify LTE handoff") {
		t.Fatalf("SeedShow after second toggle = %q (%v), want unchecked todo", shown.Seed.Body, err)
	}

	staleRes := phoneA.toggleSeedBlock(seed.ID, todoID, true, *res1.BodyDocSha256)
	if !strings.Contains(protocol.Deref(staleRes.Error), "changed") {
		t.Fatalf("stale toggle result = %+v, want conflict refusal", staleRes)
	}

	nonTodoRes := phoneA.toggleSeedBlock(seed.ID, paraID, true, *res2.BodyDocSha256)
	if !strings.Contains(protocol.Deref(nonTodoRes.Error), "not a checklist item") {
		t.Fatalf("non-todo toggle result = %+v, want not-a-checklist refusal", nonTodoRes)
	}
	missingRes := phoneA.toggleSeedBlock(seed.ID, "b_missing", true, *res2.BodyDocSha256)
	if !strings.Contains(protocol.Deref(missingRes.Error), "does not exist") {
		t.Fatalf("missing block toggle result = %+v, want not-found refusal", missingRes)
	}

	workPhone := connectPhone(t, w, "work-phone", string(work.ID))
	workPhone.welcomedAPI(homegateway.APIVersion)
	workDetail, failure := workPhone.readSeed(elsewhere.ID)
	if failure != "" || workDetail.BodyDocJson == nil || workDetail.BodyDocSha256 == nil {
		t.Fatalf("workPhone readSeed: err=%q", failure)
	}
	workDoc, err := attndoc.ParseStrict([]byte(*workDetail.BodyDocJson))
	if err != nil {
		t.Fatal(err)
	}
	workTodoID := workDoc.Blocks[0].ID
	crossRes := phoneA.toggleSeedBlock(elsewhere.ID, workTodoID, true, *workDetail.BodyDocSha256)
	if !strings.Contains(protocol.Deref(crossRes.Error), "no seed "+elsewhere.ID+" is planted here") {
		t.Fatalf("cross-profile toggle result = %+v, want not-found refusal", crossRes)
	}
	workShown, err := cli.SeedShow("theirs", elsewhere.ID)
	if err != nil || !strings.Contains(workShown.Seed.Body, "- [ ] Private work item") {
		t.Fatalf("work seed after refused cross-profile toggle = %q (%v), want untouched", workShown.Seed.Body, err)
	}
}
