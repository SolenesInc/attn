package daemon_test

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func seedDocViaBlockOT(t *testing.T, app *testworld.Peer, seedID string, doc attndoc.Doc) {
	t.Helper()
	snap := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("seed-init-open-" + seedID),
		Path:      "seed:" + seedID,
		SeedID:    protocol.Ptr(seedID),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "seed-init-open-"+seedID
	})
	if !snap.Success {
		t.Fatalf("doc_block_open %s failed: %+v", seedID, snap)
	}
	existing, err := attndoc.ParseStrict([]byte(protocol.Deref(snap.DocJson)))
	if err != nil {
		t.Fatalf("parse initial seed doc: %v", err)
	}
	ops := make([]attndoc.Op, 0, len(existing.Blocks)+len(doc.Blocks)+1)
	for _, blk := range existing.Blocks {
		ops = append(ops, attndoc.Op{Op: attndoc.OpDelete, BlockID: blk.ID})
	}
	for i := range doc.Blocks {
		blk := attndoc.CloneBlock(doc.Blocks[i])
		ops = append(ops, attndoc.Op{Op: attndoc.OpInsert, Index: i, Block: &blk})
	}
	if doc.Page != nil && doc.Page.Width != "" {
		wRaw, _ := json.Marshal(doc.Page.Width)
		ops = append(ops, attndoc.Op{Op: attndoc.OpSetAttr, Key: "page.width", Value: wRaw})
	}
	opsBytes, err := json.Marshal(ops)
	if err != nil {
		t.Fatal(err)
	}
	docID := protocol.Deref(snap.Doc)
	clientID := protocol.Deref(snap.Client)
	app.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     docID,
		Client:  clientID,
		OpID:    "seed-init-op-" + seedID,
		BaseRev: protocol.Deref(snap.Rev),
		OpsJson: string(opsBytes),
	})
	testworld.Await(app, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.Client == clientID && m.OpID == "seed-init-op-"+seedID
	})
	app.Send(protocol.DocBlockCloseMessage{
		Cmd:    protocol.CmdDocBlockClose,
		Doc:    docID,
		Client: clientID,
	})
}

func editNoteVersions(t *testing.T, cli *client.Client, seedID string) []int {
	t.Helper()
	notes, err := cli.SeedNotes("", seedID, client.SeedNotesQuery{})
	if err != nil {
		t.Fatalf("seed notes %s: %v", seedID, err)
	}
	var versions []int
	for _, note := range notes.Notes {
		if note.Kind != garden.NoteKindEdit {
			continue
		}
		var v int
		if _, err := fmt.Sscanf(note.Body, "body v%d:", &v); err != nil {
			t.Fatalf("parse edit note version %q: %v", note.Body, err)
		}
		versions = append(versions, v)
	}
	slices.Sort(versions)
	return versions
}

func fetchSeedDocJSON(t *testing.T, app *testworld.Peer, seedID, reqID string) string {
	t.Helper()
	got := testworld.Request(app, protocol.SeedDocumentGetMessage{
		Cmd:       protocol.CmdSeedDocumentGet,
		RequestID: reqID,
		SeedID:    seedID,
	}, protocol.EventSeedDocumentGetResult, func(m protocol.SeedDocumentGetResultMessage) bool {
		return m.RequestID == reqID
	})
	if !got.Success || got.Document == nil {
		t.Fatalf("seed_document_get %s failed: %+v", seedID, got)
	}
	return protocol.Deref(got.Document.Seed.BodyDocJson)
}

func TestSeedAttnDocStoreSearchCoalesceAndRollback(t *testing.T) {
	w := newWorld(t)
	app, cli := w.TrustedApp(), w.Client()

	fullRaw, err := os.ReadFile(filepath.Join("..", "attndoc", "testdata", "golden", "full.attndoc"))
	if err != nil {
		t.Fatalf("read full.attndoc: %v", err)
	}
	richDoc, err := attndoc.ParseStrict(fullRaw)
	if err != nil {
		t.Fatalf("parse full.attndoc: %v", err)
	}
	// Put a unique searchable phrase inside a td cell so FTS + textQuote over table cells is proven.
	for i := range richDoc.Blocks {
		if richDoc.Blocks[i].ID == "b_04" && len(richDoc.Blocks[i].Kids) > 1 && len(richDoc.Blocks[i].Kids[1].Kids) > 1 {
			richDoc.Blocks[i].Kids[1].Kids[1].C = []attndoc.Run{{Text: "Zirconium cell latency metric"}}
		}
	}
	richCanonical, err := attndoc.MarshalCanonical(richDoc)
	if err != nil {
		t.Fatal(err)
	}

	planted, err := cli.SeedPlant("", "Structured A1 Seed", "Initial placeholder.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	seedID := planted.ID

	seedDocViaBlockOT(t, app, seedID, richDoc)

	// 1. FTS & textQuote snippet accurately matches text inside a td table cell.
	searchRes, err := cli.SeedSearch("", "Zirconium cell latency", 10)
	if err != nil {
		t.Fatalf("seed search: %v", err)
	}
	var hit *protocol.SeedSearchHit
	for i := range searchRes.Hits {
		if searchRes.Hits[i].Seed.ID == seedID {
			hit = &searchRes.Hits[i]
			break
		}
	}
	if hit == nil {
		t.Fatalf("seed %s not found in td-cell FTS search hits: %+v", seedID, searchRes.Hits)
	}
	if !strings.Contains(hit.Snippet, "Zirconium cell latency metric") {
		t.Fatalf("td-cell search snippet = %q, want Zirconium cell latency metric", hit.Snippet)
	}
	if hit.Where != "body" {
		t.Fatalf("td-cell search hit.Where = %q, want body", hit.Where)
	}
	wsSearch := testworld.Request(app, protocol.GardenSearchMessage{
		Cmd:       protocol.CmdGardenSearch,
		RequestID: "search-td-1",
		Terms:     []string{"Zirconium", "cell", "latency"},
		Limit:     protocol.Ptr(10),
	}, protocol.EventGardenSearchResult, func(m protocol.GardenSearchResultMessage) bool {
		return m.RequestID == "search-td-1"
	})
	if !wsSearch.Success || len(wsSearch.Hits) == 0 {
		t.Fatalf("garden_search td-cell = %+v", wsSearch)
	}
	var wsHit *protocol.GardenSearchHit
	for i := range wsSearch.Hits {
		if wsSearch.Hits[i].Seed.ID == seedID {
			wsHit = &wsSearch.Hits[i]
			break
		}
	}
	if wsHit == nil || !strings.Contains(protocol.Deref(wsHit.Snippet), "Zirconium cell latency metric") || len(wsHit.SnippetRanges) == 0 {
		t.Fatalf("garden_search td-cell hit missing accurate textQuote snippet/ranges: %+v", wsHit)
	}

	// Capture the version number right after seeding the rich A1 layout.
	if got := editNoteVersions(t, cli, seedID); !slices.Equal(got, []int{2}) {
		t.Fatalf("edit versions after initial A1 write = %v, want [2]", got)
	}
	richVersion := 2

	// 2. Inline Block OT edits coalesce within one session/60s idle window into ONE BodyVersion + ONE BodyEdited log entry.
	snap := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-coalesce-1"),
		Path:      "seed:" + seedID,
		SeedID:    protocol.Ptr(seedID),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-coalesce-1"
	})
	if !snap.Success {
		t.Fatalf("open coalesce session: %+v", snap)
	}
	docID := protocol.Deref(snap.Doc)
	clientID := protocol.Deref(snap.Client)
	rev := protocol.Deref(snap.Rev)

	sendSplice := func(opID, ins string) {
		t.Helper()
		opsBytes, _ := json.Marshal([]attndoc.Op{{Op: attndoc.OpSplice, BlockID: "b_02", At: 0, Ins: ins}})
		app.Send(protocol.DocBlockOpMessage{
			Cmd:     protocol.CmdDocBlockOp,
			Doc:     docID,
			Client:  clientID,
			OpID:    opID,
			BaseRev: rev,
			OpsJson: string(opsBytes),
		})
		ack := testworld.Await(app, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
			return m.Doc == docID && m.Client == clientID && m.OpID == opID
		})
		rev = ack.Rev
	}

	sendSplice("coal-1", "[1] ")
	w.advance(5 * time.Second)
	sendSplice("coal-2", "[2] ")
	w.advance(5 * time.Second)
	sendSplice("coal-3", "[3] ")

	if got := editNoteVersions(t, cli, seedID); !slices.Equal(got, []int{2, 3}) {
		t.Fatalf("3 edits within 60s produced versions %v, want contiguous [2 3]", got)
	}

	// Advancing past the 60s idle window opens a new contiguous BodyVersion + BodyEdited entry (v4).
	w.advance(61 * time.Second)
	sendSplice("coal-after-idle", "[idle] ")
	if got := editNoteVersions(t, cli, seedID); !slices.Equal(got, []int{2, 3, 4}) {
		t.Fatalf("edit after >60s idle produced versions %v, want [2 3 4]", got)
	}

	// Closing the last Block OT client closes the coalescing window so the next session starts v5, also when the app
	// opens the seed again while the close still runs. An open of another seed does not wait for that close.
	otherSeed := plantSeedAs(t, cli, "", "opened meanwhile")
	closing, reopened := w.PauseAt(pausepoint.DocBlockClosing), w.PassesOf(pausepoint.DocBlockOpening+":"+seedID)
	app.Send(protocol.DocBlockCloseMessage{
		Cmd:    protocol.CmdDocBlockClose,
		Doc:    docID,
		Client: clientID,
	})
	closing.Await()
	app.Send(protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-coalesce-2"),
		Path:      "seed:" + seedID,
		SeedID:    protocol.Ptr(seedID),
	})
	testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-meanwhile"),
		Path:      "seed:" + otherSeed,
		SeedID:    protocol.Ptr(otherSeed),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-meanwhile"
	})
	select {
	case <-reopened:
		t.Error("the seed was opened again while the close sent before it still ran")
	default:
	}
	closing.Release()
	snap2 := testworld.Await(app, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-coalesce-2"
	})
	docID = protocol.Deref(snap2.Doc)
	clientID = protocol.Deref(snap2.Client)
	rev = protocol.Deref(snap2.Rev)
	sendSplice("coal-new-session", "[sess2] ")
	if got := editNoteVersions(t, cli, seedID); !slices.Equal(got, []int{2, 3, 4, 5}) {
		t.Fatalf("edit in new session after close produced versions %v, want [2 3 4 5]", got)
	}

	// Mutate page width, columns widths, and callout tone inside v5 (same window) before testing rollbacks.
	mutateOps, _ := json.Marshal([]attndoc.Op{
		{Op: attndoc.OpSetAttr, Key: "page.width", Value: json.RawMessage(`"normal"`)},
		{Op: attndoc.OpSetAttr, BlockID: "b_05", Key: "widths", Value: json.RawMessage(`[30,70]`)},
		{Op: attndoc.OpSetAttr, BlockID: "b_07", Key: "tone", Value: json.RawMessage(`"danger"`)},
	})
	app.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     docID,
		Client:  clientID,
		OpID:    "mutate-layout",
		BaseRev: rev,
		OpsJson: string(mutateOps),
	})
	mutateAck := testworld.Await(app, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.Client == clientID && m.OpID == "mutate-layout"
	})

	// 3a. Default rollback (no version arg) restores v4 (previous version, NOT v5 onto itself!) and broadcasts real block ops to live Block OT clients.
	rollbackMark := app.EventCount()
	defaultRolled, err := cli.SeedRollback(seedID, nil)
	if err != nil {
		t.Fatalf("default seed rollback: %v", err)
	}
	if defaultRolled.RestoredVersion != 4 || defaultRolled.BodyVersion != 6 {
		t.Fatalf("default rollback = v%d restoring v%d, want v6 restoring v4", defaultRolled.BodyVersion, defaultRolled.RestoredVersion)
	}
	rollbackOps := testworld.AwaitSince(app, rollbackMark, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.Client == clientID && m.Rev > mutateAck.Rev
	})
	if rollbackOps.OpsJson == "" || rollbackOps.OpsJson == "[]" {
		t.Fatalf("expected non-empty block ops after rollback, got %+v", rollbackOps)
	}

	// 3b. Rolling back to v3 restores all three coalesced splices updated in place inside v3.
	v3 := 3
	rolledV3, err := cli.SeedRollback(seedID, &v3)
	if err != nil {
		t.Fatalf("seed rollback to v3: %v", err)
	}
	if !strings.Contains(rolledV3.Seed.Body, "[3] [2] [1] ") || strings.Contains(rolledV3.Seed.Body, "[idle] ") {
		t.Fatalf("v3 rollback did not hold all 3 coalesced edits: %q", rolledV3.Seed.Body)
	}

	// 3c. Rolling back to v2 restores the exact full canonical A1 layout (page width, table col_order/cols, columns widths, callout tone, toggle, block IDs).
	rolled, err := cli.SeedRollback(seedID, &richVersion)
	if err != nil {
		t.Fatalf("seed rollback to v%d: %v", richVersion, err)
	}
	if rolled.RestoredVersion != richVersion {
		t.Fatalf("restored version = %d, want %d", rolled.RestoredVersion, richVersion)
	}
	restoredJSON := fetchSeedDocJSON(t, app, seedID, "doc-after-rollback")
	if restoredJSON != string(richCanonical) {
		t.Fatalf("rollback did not restore full canonical A1 layout:\ngot:\n%s\nwant:\n%s", restoredJSON, string(richCanonical))
	}
}

func TestLegacySeedLazyDecodeDeterministicIDsZeroWriteOnRead(t *testing.T) {
	w := newWorld(t)
	app, cli := w.TrustedApp(), w.Client()

	// Enable attn_docs_enabled so seed_document_get lazily decodes legacy seeds into memory.
	app.Send(protocol.SetSettingMessage{
		Cmd:   protocol.CmdSetSetting,
		Key:   "attn_docs_enabled",
		Value: "true",
	})
	testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings["attn_docs_enabled"] == "true"
	})

	const legacyMD = "# Legacy Spec\n\nPlain prose paragraph.\n\n<details><summary>Folded</summary>Kept verbatim</details>\n"
	planted, err := cli.SeedPlant("", "Legacy Seed", legacyMD, "", "")
	if err != nil {
		t.Fatal(err)
	}
	seedID := planted.ID
	initialRev := planted.Rev

	// Repeated --blocks reads, seed_document_get, and doc_block_open must yield identical deterministic IDs and preserve <details> in raw_md.
	var show1, show2 protocol.SeedShowResult
	if err := cli.RunCommand("seed show", "", map[string]any{"seed": seedID, "blocks": true}, &show1); err != nil {
		t.Fatalf("seed show --blocks #1: %v", err)
	}
	if err := cli.RunCommand("seed show", "", map[string]any{"seed": seedID, "blocks": true}, &show2); err != nil {
		t.Fatalf("seed show --blocks #2: %v", err)
	}
	if show1.Seed.Body != show2.Seed.Body {
		t.Fatalf("non-deterministic legacy block decode:\n1:\n%s\n2:\n%s", show1.Seed.Body, show2.Seed.Body)
	}
	if !strings.Contains(show1.Seed.Body, `type="raw_md"`) || !strings.Contains(show1.Seed.Body, "<details>") {
		t.Fatalf("legacy <details> block not preserved as raw_md:\n%s", show1.Seed.Body)
	}

	docJSON1 := fetchSeedDocJSON(t, app, seedID, "legacy-get-1")
	docJSON2 := fetchSeedDocJSON(t, app, seedID, "legacy-get-2")
	if docJSON1 == "" || docJSON1 != docJSON2 {
		t.Fatalf("seed_document_get lazy decode was empty or non-deterministic")
	}

	snap := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("legacy-open"),
		Path:      "seed:" + seedID,
		SeedID:    protocol.Ptr(seedID),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "legacy-open"
	})
	if !snap.Success || protocol.Deref(snap.DocJson) != docJSON1 {
		t.Fatalf("doc_block_open legacy snapshot mismatch:\ngot:\n%s\nwant:\n%s", protocol.Deref(snap.DocJson), docJSON1)
	}
	app.Send(protocol.DocBlockCloseMessage{
		Cmd:    protocol.CmdDocBlockClose,
		Doc:    protocol.Deref(snap.Doc),
		Client: protocol.Deref(snap.Client),
	})

	// Verify ZERO write-on-read in SQLite: seed_bodies has no "doc" key, seed rev is unchanged, and zero body-versions exist.
	w.stop()
	db, err := sql.Open("sqlite3", filepath.Join(w.Dir, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	tableOf := func(collection string) string {
		t.Helper()
		var id int64
		if err := db.QueryRow(`SELECT id FROM document_collections WHERE namespace = ? AND collection = ?`, garden.Namespace, collection).Scan(&id); err != nil {
			t.Fatal(err)
		}
		return docstore.TableName(id)
	}
	var rawBody string
	var bodyRev int64
	if err := db.QueryRow(`SELECT body, rev FROM `+tableOf(garden.CollectionSeedBodies)+` WHERE id = ?`, seedID).Scan(&rawBody, &bodyRev); err != nil {
		t.Fatalf("read seed_bodies row: %v", err)
	}
	if strings.Contains(rawBody, `"doc"`) {
		t.Fatalf("legacy seed read mutated seed_bodies to add doc field: %s", rawBody)
	}
	var seedRev int64
	if err := db.QueryRow(`SELECT rev FROM `+tableOf(garden.CollectionSeeds)+` WHERE id = ?`, seedID).Scan(&seedRev); err != nil {
		t.Fatalf("read seed rev: %v", err)
	}
	if seedRev != int64(initialRev) {
		t.Fatalf("legacy seed rev changed from %d to %d on read-only operations", initialRev, seedRev)
	}
	var versionCount int
	if err := db.QueryRow(`SELECT COUNT(*) FROM `+tableOf(garden.CollectionBodyVersions)+` WHERE json_extract(body, '$.seed') = ?`, seedID).Scan(&versionCount); err != nil {
		t.Fatalf("count body-versions: %v", err)
	}
	if versionCount != 0 {
		t.Fatalf("body-versions count = %d after read-only operations, want 0", versionCount)
	}
}

func TestSeedCLIBlockReadEditAndPatchGuards(t *testing.T) {
	w := newWorld(t)
	app, cli := w.TrustedApp(), w.Client()

	fullRaw, err := os.ReadFile(filepath.Join("..", "attndoc", "testdata", "golden", "full.attndoc"))
	if err != nil {
		t.Fatalf("read full.attndoc: %v", err)
	}
	initialDoc, err := attndoc.ParseStrict(fullRaw)
	if err != nil {
		t.Fatal(err)
	}
	beforeValues, err := attndoc.BlockCanonicalValues(initialDoc)
	if err != nil {
		t.Fatal(err)
	}

	planted, err := cli.SeedPlant("", "CLI Seed A1", "Placeholder.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	seedID := planted.ID
	seedDocViaBlockOT(t, app, seedID, initialDoc)

	// Keep a live Block OT client attached while CLI edits and patches run to prove live sync.
	liveSnap := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("cli-live-open"),
		Path:      "seed:" + seedID,
		SeedID:    protocol.Ptr(seedID),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "cli-live-open"
	})
	if !liveSnap.Success {
		t.Fatalf("open live seed watcher: %+v", liveSnap)
	}
	liveDocID := protocol.Deref(liveSnap.Doc)
	liveClientID := protocol.Deref(liveSnap.Client)
	liveRev := protocol.Deref(liveSnap.Rev)
	awaitCLISync := func() {
		t.Helper()
		ev := testworld.Await(app, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
			return m.Doc == liveDocID && m.Client == liveClientID && m.Rev > liveRev
		})
		liveRev = ev.Rev
	}

	// 1. seed show --blocks and --blocks --section
	var showBlocks protocol.SeedShowResult
	if err := cli.RunCommand("seed show", "", map[string]any{"seed": seedID, "blocks": true}, &showBlocks); err != nil {
		t.Fatalf("seed show --blocks: %v", err)
	}
	if !strings.Contains(showBlocks.Seed.Body, "[b_01] # Relay reconnect design") ||
		!strings.Contains(showBlocks.Seed.Body, `<attn-block id="b_04" type="table"`) {
		t.Fatalf("seed show --blocks = %s", showBlocks.Seed.Body)
	}

	var showSection string
	if err := cli.RunCommand("seed show", "", map[string]any{"seed": seedID, "blocks": true, "section": "Options"}, &showSection); err != nil {
		t.Fatalf("seed show --blocks --section: %v", err)
	}
	if !strings.Contains(showSection, "## Options") || strings.Contains(showSection, "# Relay reconnect design") {
		t.Fatalf("seed show --blocks --section = %s", showSection)
	}

	// Obtain canonical A1 stamp from seed export.
	var exported protocol.SeedExportResult
	if err := cli.RunCommand("seed export", "", map[string]any{"seed": seedID}, &exported); err != nil {
		t.Fatalf("seed export: %v", err)
	}
	exportText := protocol.Deref(exported.Text)
	firstLine, _, _ := strings.Cut(exportText, "\n")
	parts := strings.Fields(firstLine)
	if len(parts) < 5 {
		t.Fatalf("unexpected export stamp line: %q", firstLine)
	}
	stamp := parts[4]

	// 2. seed edit --old / --new with --dry-run, stale stamp refusal, and preserved rich blocks.
	var dryEdit protocol.SeedEditResult
	if err := cli.RunCommand("seed edit", "", map[string]any{
		"seed":    seedID,
		"old":     "Pings every 20 s",
		"new":     "Pings every 10 s",
		"stamp":   stamp,
		"dry_run": true,
	}, &dryEdit); err != nil {
		t.Fatalf("seed edit --old --dry-run: %v", err)
	}
	if !protocol.Deref(dryEdit.DryRun) || !strings.Contains(protocol.Deref(dryEdit.Preview), "Pings every 10 s") {
		t.Fatalf("seed edit --dry-run = %+v", dryEdit)
	}
	if got := fetchSeedDocJSON(t, app, seedID, "after-dry-edit"); got != string(fullRaw) {
		t.Fatalf("dry-run mutated seed body")
	}

	if err := cli.RunCommand("seed edit", "", map[string]any{
		"seed":  seedID,
		"old":   "Pings every 20 s",
		"new":   "Pings every 10 s",
		"stamp": strings.Repeat("0", 64),
	}, &protocol.SeedEditResult{}); err == nil {
		t.Fatalf("stale --stamp was accepted by seed edit --old")
	}

	var appliedEdit protocol.SeedEditResult
	if err := cli.RunCommand("seed edit", "", map[string]any{
		"seed":  seedID,
		"old":   "Pings every 20 s",
		"new":   "Pings every 10 s",
		"stamp": stamp,
	}, &appliedEdit); err != nil {
		t.Fatalf("seed edit --old: %v", err)
	}
	awaitCLISync()
	afterOldDoc, err := attndoc.ParseStrict([]byte(fetchSeedDocJSON(t, app, seedID, "after-old-edit")))
	if err != nil {
		t.Fatal(err)
	}
	afterOldValues, err := attndoc.BlockCanonicalValues(afterOldDoc)
	if err != nil {
		t.Fatal(err)
	}
	for _, untouchedID := range []string{"b_01", "b_02", "b_03", "b_05", "b_06", "b_07", "b_08", "b_09", "b_10"} {
		if afterOldValues[untouchedID] != beforeValues[untouchedID] {
			t.Fatalf("seed edit --old altered untouched block %s:\ngot:  %s\nwant: %s", untouchedID, afterOldValues[untouchedID], beforeValues[untouchedID])
		}
	}

	// 3. Guarded seed edit -m - (whole-body diff): preserves untouched rich blocks, refuses rich deletion without --allow-delete.
	var exp2 protocol.SeedExportResult
	if err := cli.RunCommand("seed export", "", map[string]any{"seed": seedID}, &exp2); err != nil {
		t.Fatal(err)
	}
	proseEdited := strings.Replace(protocol.Deref(exp2.Text), "Relay reconnect design", "Relay reconnect spec", 1)
	var wholeRes protocol.SeedEditResult
	if err := cli.RunCommand("seed edit", "", map[string]any{
		"seed": seedID,
		"body": proseEdited,
	}, &wholeRes); err != nil {
		t.Fatalf("seed edit -m - prose update: %v", err)
	}
	awaitCLISync()
	afterWholeDoc, err := attndoc.ParseStrict([]byte(fetchSeedDocJSON(t, app, seedID, "after-whole-edit")))
	if err != nil {
		t.Fatal(err)
	}
	afterWholeValues, err := attndoc.BlockCanonicalValues(afterWholeDoc)
	if err != nil {
		t.Fatal(err)
	}
	for _, richID := range []string{"b_04", "b_05", "b_06", "b_07", "b_08", "b_09"} {
		if afterWholeValues[richID] != afterOldValues[richID] {
			t.Fatalf("seed edit -m - altered untouched rich block %s:\ngot:  %s\nwant: %s", richID, afterWholeValues[richID], afterOldValues[richID])
		}
	}

	// Dropping rich blocks via -m - without --allow-delete is refused.
	var exp3 protocol.SeedExportResult
	if err := cli.RunCommand("seed export", "", map[string]any{"seed": seedID}, &exp3); err != nil {
		t.Fatal(err)
	}
	exp3Header, _, _ := strings.Cut(protocol.Deref(exp3.Text), "\n")
	strippedBody := exp3Header + "\n# Relay reconnect spec\n\nJust prose left.\n"
	if err := cli.RunCommand("seed edit", "", map[string]any{
		"seed": seedID,
		"body": strippedBody,
	}, &protocol.SeedEditResult{}); err == nil || !strings.Contains(err.Error(), "allow_delete") {
		t.Fatalf("dropping rich blocks without --allow-delete: err = %v", err)
	}

	// 4. seed patch --ops: strict unknown-key refusal, delete guard, --dry-run, targeted ops + layout-only stamp change.
	exp3Parts := strings.Fields(exp3Header)
	curStamp := exp3Parts[4]

	if err := cli.RunCommand("seed patch", "", map[string]any{
		"seed":  seedID,
		"stamp": curStamp,
		"ops":   `[{"op":"set_attr","id":"b_07","key":"tone","value":"warn","bogus":true}]`,
	}, &protocol.SeedEditResult{}); err == nil {
		t.Fatalf("seed patch accepted unknown JSON key")
	}

	if err := cli.RunCommand("seed patch", "", map[string]any{
		"seed":  seedID,
		"stamp": curStamp,
		"ops":   `[{"op":"delete","id":"b_04"}]`,
	}, &protocol.SeedEditResult{}); err == nil || !strings.Contains(err.Error(), "allow_delete") {
		t.Fatalf("seed patch deleted rich table without --allow-delete: err = %v", err)
	}

	var dryPatch protocol.SeedEditResult
	if err := cli.RunCommand("seed patch", "", map[string]any{
		"seed":    seedID,
		"stamp":   curStamp,
		"dry_run": true,
		"ops":     `[{"op":"insert_after","after":"b_01","block":{"id":"b_new","t":"p","c":["Inserted note"]}}]`,
	}, &dryPatch); err != nil {
		t.Fatalf("seed patch --dry-run: %v", err)
	}
	if !protocol.Deref(dryPatch.DryRun) || !strings.Contains(protocol.Deref(dryPatch.Preview), "Inserted note") {
		t.Fatalf("seed patch --dry-run = %+v", dryPatch)
	}

	// Layout-only patch (changing callout tone) invalidates curStamp so stale writes are rejected.
	var layoutPatch protocol.SeedEditResult
	if err := cli.RunCommand("seed patch", "", map[string]any{
		"seed":  seedID,
		"stamp": curStamp,
		"ops":   `[{"op":"set_attr","id":"b_07","key":"tone","value":"danger"}]`,
	}, &layoutPatch); err != nil {
		t.Fatalf("seed patch set_attr: %v", err)
	}
	awaitCLISync()
	if protocol.Deref(layoutPatch.Stamp) == "" || protocol.Deref(layoutPatch.Stamp) == curStamp {
		t.Fatalf("layout-only patch did not advance canonical A1 stamp: before=%s after=%s", curStamp, protocol.Deref(layoutPatch.Stamp))
	}
	if err := cli.RunCommand("seed patch", "", map[string]any{
		"seed":  seedID,
		"stamp": curStamp,
		"ops":   `[{"op":"set_attr","id":"b_07","key":"tone","value":"info"}]`,
	}, &protocol.SeedEditResult{}); err == nil {
		t.Fatalf("stale stamp after layout-only patch was accepted")
	}

	// Explicit --allow-delete permits deleting a rich block.
	var deletePatch protocol.SeedEditResult
	if err := cli.RunCommand("seed patch", "", map[string]any{
		"seed":         seedID,
		"stamp":        protocol.Deref(layoutPatch.Stamp),
		"allow_delete": true,
		"ops":          `[{"op":"delete","id":"b_04"}]`,
	}, &deletePatch); err != nil {
		t.Fatalf("seed patch delete with --allow-delete: %v", err)
	}
	awaitCLISync()

	// A follow-up Block OT edit from the live client at the synced rev succeeds cleanly.
	followUpOps, _ := json.Marshal([]attndoc.Op{{Op: attndoc.OpSplice, BlockID: "b_01", At: 0, Ins: "Live: "}})
	app.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     liveDocID,
		Client:  liveClientID,
		OpID:    "after-cli-sync",
		BaseRev: liveRev,
		OpsJson: string(followUpOps),
	})
	testworld.Await(app, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == liveDocID && m.Client == liveClientID && m.OpID == "after-cli-sync"
	})

	finalDoc, err := attndoc.ParseStrict([]byte(fetchSeedDocJSON(t, app, seedID, "after-delete-patch")))
	if err != nil {
		t.Fatal(err)
	}
	finalValues, err := attndoc.BlockCanonicalValues(finalDoc)
	if err != nil {
		t.Fatal(err)
	}
	if _, stillHasTable := finalValues["b_04"]; stillHasTable {
		t.Fatalf("b_04 table still present after explicit --allow-delete patch")
	}
	for _, untouchedID := range []string{"b_08", "b_09"} {
		if finalValues[untouchedID] != afterWholeValues[untouchedID] {
			t.Fatalf("seed patch altered untouched block %s", untouchedID)
		}
	}

	// Legacy seed whole-body edit (-m -) while a Block OT client is attached broadcasts canonical block ops instead of forcing resync.
	legacy, err := cli.SeedPlant("", "Legacy Live Sync", "Old legacy line.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	legSnap := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("legacy-live-open"),
		Path:      "seed:" + legacy.ID,
		SeedID:    protocol.Ptr(legacy.ID),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "legacy-live-open"
	})
	if !legSnap.Success {
		t.Fatalf("open legacy seed live: %+v", legSnap)
	}
	var legDoc attndoc.Doc
	if err := json.Unmarshal([]byte(protocol.Deref(legSnap.DocJson)), &legDoc); err != nil {
		t.Fatalf("unmarshal legacy snapshot doc: %v", err)
	}
	var legExp protocol.SeedExportResult
	if err := cli.RunCommand("seed export", "", map[string]any{"seed": legacy.ID}, &legExp); err != nil {
		t.Fatal(err)
	}
	legMark := app.EventCount()
	updatedLegacy := strings.Replace(protocol.Deref(legExp.Text), "Old legacy line.", "Updated legacy line.", 1)
	if err := cli.RunCommand("seed edit", "", map[string]any{"seed": legacy.ID, "body": updatedLegacy}, &protocol.SeedEditResult{}); err != nil {
		t.Fatalf("legacy seed edit -m -: %v", err)
	}
	legOps := testworld.AwaitSince(app, legMark, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == protocol.Deref(legSnap.Doc) && m.Client == protocol.Deref(legSnap.Client)
	})
	if !strings.Contains(legOps.OpsJson, "Updated legacy line.") {
		t.Fatalf("legacy seed edit broadcast unexpected ops: %+v", legOps)
	}
	legFollowUpOps, _ := json.Marshal([]attndoc.Op{{Op: attndoc.OpSplice, BlockID: legDoc.Blocks[0].ID, At: len("Updated legacy line."), Ins: " More."}})
	app.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     protocol.Deref(legSnap.Doc),
		Client:  protocol.Deref(legSnap.Client),
		OpID:    "legacy-follow-up",
		BaseRev: legOps.Rev,
		OpsJson: string(legFollowUpOps),
	})
	testworld.AwaitSince(app, legMark, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == protocol.Deref(legSnap.Doc) && m.Client == protocol.Deref(legSnap.Client) && m.OpID == "legacy-follow-up"
	})
	for _, ev := range app.Received()[legMark:] {
		if ev.Event == protocol.EventDocBlockRefused {
			t.Fatalf("unexpected doc_block_refused during live legacy seed edit: %+v", ev)
		}
	}
}

func TestSeedBlockOTCrossProfileRefusalAndProfileSwitchDrop(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	appA := w.TrustedApp()
	profA := createProfile(appA, "Alpha")
	profB := createProfile(appA, "Beta")
	selectProfile(appA, string(profA.ID))
	appB := w.TrustedApp()
	selectProfile(appB, string(profB.ID))
	cli := w.Client()

	sessA := protocol.SessionID(w.Spawn(appA, fakeagent.Claude, w.Path("alpha"), func(m *protocol.SpawnSessionMessage) {
		m.ProfileID = profA.ID
	}))
	planted, err := cli.SeedPlant(sessA, "Alpha Secret Plan", "Only Alpha can read this.", "", "")
	if err != nil {
		t.Fatalf("plant Alpha seed: %v", err)
	}

	// Profile B client cannot open Profile A's seed by seed_id or seed:<id> path.
	for i, msg := range []protocol.DocBlockOpenMessage{
		{Cmd: protocol.CmdDocBlockOpen, RequestID: protocol.Ptr("xprof-id"), Path: "seed:" + planted.ID, SeedID: protocol.Ptr(planted.ID)},
		{Cmd: protocol.CmdDocBlockOpen, RequestID: protocol.Ptr("xprof-path"), Path: "seed:" + planted.ID},
	} {
		reqID := protocol.Deref(msg.RequestID)
		res := testworld.Request(appB, msg, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
			return protocol.Deref(m.RequestID) == reqID
		})
		if res.Success {
			t.Fatalf("cross-profile doc_block_open #%d succeeded unexpectedly: %+v", i, res)
		}
	}

	// Profile A client opens the seed, then switches to Profile B: daemon drops it and refuses subsequent ops.
	snapA := testworld.Request(appA, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("profA-open"),
		Path:      "seed:" + planted.ID,
		SeedID:    protocol.Ptr(planted.ID),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "profA-open"
	})
	if !snapA.Success {
		t.Fatalf("profA open failed: %+v", snapA)
	}
	selectProfile(appA, string(profB.ID))

	opsBytes, _ := json.Marshal([]attndoc.Op{{Op: attndoc.OpSplice, BlockID: "b_01", At: 0, Ins: "leak"}})
	appA.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     protocol.Deref(snapA.Doc),
		Client:  protocol.Deref(snapA.Client),
		OpID:    "op-after-profile-switch",
		BaseRev: protocol.Deref(snapA.Rev),
		OpsJson: string(opsBytes),
	})
	refused := testworld.Await(appA, protocol.EventDocBlockRefused, func(m protocol.DocBlockRefusedMessage) bool {
		return m.Doc == protocol.Deref(snapA.Doc) && protocol.Deref(m.OpID) == "op-after-profile-switch"
	})
	if refused.Error == "" {
		t.Fatalf("expected refusal after switching profile, got %+v", refused)
	}
}

func TestPassageEditPutsANewListItemAfterTheItemItEdits(t *testing.T) {
	const listDoc = `{"v":1,"blocks":[
  {"id":"h","t":"h2","c":["Decisions"]},
  {"id":"list","t":"ul","kids":[
    {"id":"d42","t":"li","c":[["D42. One seam.",[["color","red"]]]]},
    {"id":"d43","t":"li","c":["D43. Read ",["seed_edit",[["code"]]]," first. It holds."]},
    {"id":"d45","t":"li","c":[["D45. Time it.",[["color","blue"]]]],"kids":[
      {"id":"times","t":"table","attrs":{"col_order":["c1"],"cols":{"c1":{"w":70}}},"kids":[
        {"id":"row","t":"tr","attrs":{"header":true},"kids":[{"id":"cell","t":"td","attrs":{"col":"c1"},"c":["Time"]}]}
      ]},
      {"id":"note","t":"p","c":["Taken on oma."]}
    ]}
  ]},
  {"id":"steps","t":"ol","kids":[
    {"id":"s1","t":"li","c":["Build it."]}
  ]}
]}`
	const body = "## Decisions\n\n- D42. One seam.\n- D43. Read `seed_edit` first. It holds.\n- D45. Time it.\n  | Time |\n  | --- |\n  Taken on oma.\n\n1. Build it.\n"
	longItem := "D44. " + strings.Repeat("The `tile` keeps **every** word of this decision. ", 32) + "End."

	for _, tc := range []struct{ name, old, new string }{
		{"a long item with code and bold", "It holds.", "It holds.\n- " + longItem},
		{"a plain item", "It holds.", "It holds.\n- D44. A test item."},
		{"a numbered item", "Build it.", "Build it.\n2. Ship it."},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := newWorld(t)
			app, cli := w.TrustedApp(), w.Client()
			doc, err := attndoc.ParseStrict([]byte(listDoc))
			if err != nil {
				t.Fatal(err)
			}
			before, err := attndoc.BlockCanonicalValues(doc)
			if err != nil {
				t.Fatal(err)
			}
			planted, err := cli.SeedPlant("", "Plan", "Placeholder.", "", "")
			if err != nil {
				t.Fatal(err)
			}
			seedDocViaBlockOT(t, app, planted.ID, doc)
			want := strings.Replace(body, tc.old, tc.new, 1)

			var preview protocol.SeedEditResult
			if err := cli.RunCommand("seed edit", "", map[string]any{"seed": planted.ID, "old": tc.old, "new": tc.new, "dry_run": true}, &preview); err != nil {
				t.Fatal(err)
			}
			if got := protocol.Deref(preview.Preview); got != want {
				t.Errorf("dry run:\ngot  %q\nwant %q", got, want)
			}
			if err := cli.RunCommand("seed edit", "", map[string]any{"seed": planted.ID, "old": tc.old, "new": tc.new}, &protocol.SeedEditResult{}); err != nil {
				t.Fatal(err)
			}
			shown, err := cli.SeedShow("", planted.ID)
			if err != nil {
				t.Fatal(err)
			}
			if shown.Seed.Body != want {
				t.Errorf("saved body:\ngot  %q\nwant %q", shown.Seed.Body, want)
			}
			saved, err := attndoc.ParseStrict([]byte(protocol.Deref(shown.Seed.BodyDocJson)))
			if err != nil {
				t.Fatal(err)
			}
			after, err := attndoc.BlockCanonicalValues(saved)
			if err != nil {
				t.Fatal(err)
			}
			for _, id := range []string{"h", "d42", "d45"} {
				if after[id] != before[id] {
					t.Errorf("block %s changed from %s to %q", id, before[id], after[id])
				}
			}
		})
	}
}

func TestOldNewEditOfALegacySeedChangesOnlyThePassage(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()

	const legacy = "Intro line EDITME here.\n\nJudge: the <br> to line-break conversion, see https://example.com/x and an email <noreply@example.com>.\n\nSee https://example.com/y\" quoted.\n\n- one\n- two\n\n> quoted a\n> quoted b\n\n| a | b |\n|---|---|\n| 1 | |\n"
	planted, err := cli.SeedPlant("", "Legacy", legacy, "", "")
	if err != nil {
		t.Fatal(err)
	}
	want := strings.Replace(legacy, "EDITME", "EDITED", 1)

	var preview protocol.SeedEditResult
	if err := cli.RunCommand("seed edit", "", map[string]any{"seed": planted.ID, "old": "EDITME", "new": "EDITED", "dry_run": true}, &preview); err != nil {
		t.Fatal(err)
	}
	if protocol.Deref(preview.Preview) != want {
		t.Fatalf("dry-run preview changed untouched text:\ngot  %q\nwant %q", protocol.Deref(preview.Preview), want)
	}

	var edited protocol.SeedEditResult
	if err := cli.RunCommand("seed edit", "", map[string]any{"seed": planted.ID, "old": "EDITME", "new": "EDITED"}, &edited); err != nil {
		t.Fatal(err)
	}
	shown, err := cli.SeedShow("", planted.ID)
	if err != nil {
		t.Fatal(err)
	}
	if shown.Seed.Body != want {
		t.Fatalf("--old/--new rewrote untouched text:\ngot  %q\nwant %q", shown.Seed.Body, want)
	}
	if shown.Seed.BodyDocJson != nil {
		t.Fatalf("--old/--new converted a markdown-only seed to a doc: %s", protocol.Deref(shown.Seed.BodyDocJson))
	}

	err = cli.RunCommand("seed edit", "", map[string]any{"seed": planted.ID, "old": "quoted", "new": "x"}, &edited)
	if err == nil || !strings.Contains(err.Error(), "appears more than once") {
		t.Fatalf("a passage that appears twice was not refused as passage_not_unique: %v", err)
	}
	err = cli.RunCommand("seed edit", "", map[string]any{"seed": planted.ID, "old": "absent text", "new": "x"}, &edited)
	if err == nil || !strings.Contains(err.Error(), "passage not found") {
		t.Fatalf("a missing passage was not refused as passage_not_found: %v", err)
	}
}

const legacySeedSource = "---\ntitle: x\n---\n\nIntro line EDITME here.\n\nJudge: the <br> to line-break conversion, see https://example.com/x and an email <noreply@example.com>.\n\nSee https://example.com/y\" quoted.\n\n**`code`** is bold.\n\n> quoted a\n> quoted b\n\n| a | b |\n|---|---|\n| 1 | |\n"

func plantLegacySeedWithDocs(t *testing.T, w *world) (*testworld.Peer, *client.Client, string, string) {
	t.Helper()
	app, cli := w.TrustedApp(), w.Client()
	app.Send(protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: "attn_docs_enabled", Value: "true"})
	testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings["attn_docs_enabled"] == "true"
	})
	planted, err := cli.SeedPlant("", "Legacy", legacySeedSource, "", "")
	if err != nil {
		t.Fatal(err)
	}
	doc, err := attndoc.ParseStrict([]byte(fetchSeedDocJSON(t, app, planted.ID, "legacy-doc")))
	if err != nil {
		t.Fatal(err)
	}
	var introID string
	for _, blk := range doc.Blocks {
		if strings.Contains(attndoc.RunsPlainText(blk.C), "EDITME") {
			introID = blk.ID
		}
	}
	if introID == "" {
		t.Fatalf("no block holds EDITME in %+v", doc.Blocks)
	}
	return app, cli, planted.ID, introID
}

func TestPatchOfALegacySeedPreservesStructureAndUpdatesOnlyTargetBlock(t *testing.T) {
	w := newWorld(t)
	app, cli, seedID, introID := plantLegacySeedWithDocs(t, w)

	beforeDoc, err := attndoc.ParseStrict([]byte(fetchSeedDocJSON(t, app, seedID, "before-patch")))
	if err != nil {
		t.Fatal(err)
	}

	ops := fmt.Sprintf(`[{"op":"splice","id":%q,"at":11,"del":6,"ins":"EDITED"}]`, introID)
	var patched protocol.SeedEditResult
	if err := cli.RunCommand("seed patch", "", map[string]any{"seed": seedID, "ops": ops}, &patched); err != nil {
		t.Fatal(err)
	}
	afterDoc, err := attndoc.ParseStrict([]byte(fetchSeedDocJSON(t, app, seedID, "after-patch")))
	if err != nil {
		t.Fatal(err)
	}
	if len(afterDoc.Blocks) != len(beforeDoc.Blocks) {
		t.Fatalf("block count changed: got %d want %d", len(afterDoc.Blocks), len(beforeDoc.Blocks))
	}
	for i := range beforeDoc.Blocks {
		if afterDoc.Blocks[i].ID != beforeDoc.Blocks[i].ID {
			t.Fatalf("block[%d] ID changed: %q -> %q", i, beforeDoc.Blocks[i].ID, afterDoc.Blocks[i].ID)
		}
		if beforeDoc.Blocks[i].ID != introID && attndoc.PlainText(attndoc.Doc{V: attndoc.SchemaVersion, Blocks: []attndoc.Block{afterDoc.Blocks[i]}}) != attndoc.PlainText(attndoc.Doc{V: attndoc.SchemaVersion, Blocks: []attndoc.Block{beforeDoc.Blocks[i]}}) {
			t.Fatalf("untouched block %s changed", beforeDoc.Blocks[i].ID)
		}
	}
	shown, err := cli.SeedShow("", seedID)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(shown.Seed.Body, "Intro line EDITED here.") || strings.Contains(shown.Seed.Body, "EDITME") {
		t.Fatalf("seed patch did not update intro block:\n%s", shown.Seed.Body)
	}
}

func TestFirstEditorAndCLISeedEditsBroadcastCanonicalBlockOps(t *testing.T) {
	w := newWorld(t)
	app, cli, seedID, introID := plantLegacySeedWithDocs(t, w)

	snap := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("legacy-editor-open"),
		Path:      "seed:" + seedID,
		SeedID:    protocol.Ptr(seedID),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "legacy-editor-open"
	})
	if !snap.Success {
		t.Fatalf("open legacy seed in the editor: %+v", snap)
	}
	docID := protocol.Deref(snap.Doc)
	clientID := protocol.Deref(snap.Client)

	mark := app.EventCount()
	var edited protocol.SeedEditResult
	if err := cli.RunCommand("seed edit", "", map[string]any{
		"seed": seedID,
		"old":  "EDITME",
		"new":  "FROM_CLI",
	}, &edited); err != nil {
		t.Fatalf("cli seed edit --old/--new on open block seed: %v", err)
	}
	cliOps := testworld.AwaitSince(app, mark, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.Client == clientID
	})
	if !strings.Contains(cliOps.OpsJson, introID) || !strings.Contains(cliOps.OpsJson, "FROM_CLI") {
		t.Fatalf("cli seed edit did not broadcast block splice op: %+v", cliOps)
	}

	var exported protocol.SeedExportResult
	if err := cli.RunCommand("seed export", "", map[string]any{"seed": seedID}, &exported); err != nil {
		t.Fatalf("seed export: %v", err)
	}
	mark2 := app.EventCount()
	nextBody := strings.Replace(protocol.Deref(exported.Text), "FROM_CLI", "FROM_BODY", 1)
	if err := cli.RunCommand("seed edit", "", map[string]any{
		"seed": seedID,
		"body": nextBody,
	}, &edited); err != nil {
		t.Fatalf("cli seed edit --body on open block seed: %v", err)
	}
	bodyOps := testworld.AwaitSince(app, mark2, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.Client == clientID
	})
	if !strings.Contains(bodyOps.OpsJson, "FROM_BODY") {
		t.Fatalf("cli seed edit --body did not broadcast block ops: %+v", bodyOps)
	}

	shown, err := cli.SeedShow("", seedID)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(shown.Seed.Body, "Intro line FROM_BODY here.") {
		t.Fatalf("seed show after canonical edits = %q", shown.Seed.Body)
	}

	rawBody := "First wrapped line\nsecond wrapped line.\n\n* star item with _em_\n"
	planted, err := cli.SeedPlant("", "Verbatim Raw Markdown", rawBody, "", "")
	if err != nil {
		t.Fatalf("plant raw markdown seed: %v", err)
	}
	rawShown, err := cli.SeedShow("", planted.ID)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(rawShown.Seed.Body, "First wrapped line\nsecond wrapped line.") {
		t.Fatalf("seed show did not return verbatim raw markdown: %q", rawShown.Seed.Body)
	}
	if err := cli.RunCommand("seed edit", "", map[string]any{
		"seed": planted.ID,
		"old":  "First wrapped line\nsecond wrapped line.",
		"new":  "Updated wrapped paragraph.",
	}, &edited); err != nil {
		t.Fatalf("seed edit --old/--new on verbatim seed show excerpt failed: %v", err)
	}
	afterRaw, err := cli.SeedShow("", planted.ID)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(afterRaw.Seed.Body, "Updated wrapped paragraph.") || !strings.Contains(afterRaw.Seed.Body, "star item") {
		t.Fatalf("seed show after verbatim fallback edit = %q", afterRaw.Seed.Body)
	}
}
