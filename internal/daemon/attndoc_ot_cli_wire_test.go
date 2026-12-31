package daemon_test

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestReadingANoteThatIsNotUTF8ShowsItAndLeavesItsBytes(t *testing.T) {
	w := newWorld(t)
	path := filepath.Join(fsNotebookRoot(t, w), "cafe.md")
	latin1 := []byte("Caf\xe9 at noon.\n")
	fsWriteFile(t, path, latin1)

	var read protocol.DocReadResult
	if err := w.Client().RunCommand("doc read", "", map[string]any{"path": "cafe.md"}, &read); err != nil {
		t.Fatalf("doc read of a Latin-1 note: %v", err)
	}
	if read.Content != "Caf� at noon.\n" || read.Stamp != attndoc.StampBytes(latin1) {
		t.Errorf("doc read of a Latin-1 note = %q stamped %s, want its text with the odd byte marked and the stamp of its bytes", read.Content, read.Stamp)
	}
	if kept, err := os.ReadFile(path); err != nil || !bytes.Equal(kept, latin1) {
		t.Errorf("after doc read the note holds %q (%v), want its own bytes", kept, err)
	}
}

func TestAttnDocBlockOTSidecarAndConcurrentCells(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app1 := w.App()
	app2 := w.App()

	fullRaw, err := os.ReadFile(filepath.Join("..", "attndoc", "testdata", "golden", "full.attndoc"))
	if err != nil {
		t.Fatalf("read full.attndoc: %v", err)
	}
	root := fsNotebookRoot(t, w)
	docPath := filepath.Join(root, "knowledge", "collab.attndoc")
	fsWriteFile(t, docPath, fullRaw)

	snap1 := testworld.Request(app1, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-1"),
		Path:      "knowledge/collab.attndoc",
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-1"
	})
	if !snap1.Success || protocol.Deref(snap1.DocJson) != string(fullRaw) {
		t.Fatalf("snap1 = %+v", snap1)
	}
	snap2 := testworld.Request(app2, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-2"),
		Path:      "knowledge/collab.attndoc",
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-2"
	})
	if !snap2.Success || protocol.Deref(snap2.Doc) != protocol.Deref(snap1.Doc) {
		t.Fatalf("snap2 = %+v", snap2)
	}

	docID := protocol.Deref(snap1.Doc)
	c1 := protocol.Deref(snap1.Client)
	c2 := protocol.Deref(snap2.Client)
	baseRev := protocol.Deref(snap1.Rev)

	op1 := `[{"op":"splice","block_id":"c_04","at":9,"ins":" v2"}]`
	op2 := `[{"op":"splice","block_id":"c_06","at":16,"ins":" now"}]`
	app1.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     docID,
		Client:  c1,
		OpID:    "op-cell-1",
		BaseRev: baseRev,
		OpsJson: op1,
	})
	ev1 := testworld.Await(app1, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.Client == c1 && m.OpID == "op-cell-1"
	})
	if ev1.Rev != baseRev+1 {
		t.Fatalf("ev1 rev = %d, want %d", ev1.Rev, baseRev+1)
	}
	ev1OnApp2 := testworld.Await(app2, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.Client == c2 && m.OpID == "op-cell-1"
	})
	if ev1OnApp2.Rev != ev1.Rev || ev1OnApp2.Stamp != ev1.Stamp {
		t.Fatalf("broadcast op-cell-1 to app2 = %+v, want rev=%d stamp=%s", ev1OnApp2, ev1.Rev, ev1.Stamp)
	}

	app2.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     docID,
		Client:  c2,
		OpID:    "op-cell-2",
		BaseRev: baseRev,
		OpsJson: op2,
	})
	ev2 := testworld.Await(app2, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.Client == c2 && m.OpID == "op-cell-2"
	})
	if ev2.Rev != baseRev+2 {
		t.Fatalf("ev2 rev = %d, want %d", ev2.Rev, baseRev+2)
	}
	ev2OnApp1 := testworld.Await(app1, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.Client == c1 && m.OpID == "op-cell-2"
	})
	if ev2OnApp1.Rev != ev2.Rev || ev2OnApp1.Stamp != ev2.Stamp {
		t.Fatalf("broadcast op-cell-2 to app1 = %+v, want rev=%d stamp=%s", ev2OnApp1, ev2.Rev, ev2.Stamp)
	}

	app2.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     docID,
		Client:  c2,
		OpID:    "op-cell-2",
		BaseRev: baseRev,
		OpsJson: op2,
	})
	dedup := testworld.Await(app2, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.Client == c2 && m.OpID == "op-cell-2"
	})
	if dedup.Rev != ev2.Rev {
		t.Fatalf("duplicate op_id rev = %d, want %d", dedup.Rev, ev2.Rev)
	}

	app1.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     docID,
		Client:  c1,
		OpID:    "op-cycle",
		BaseRev: ev2.Rev,
		OpsJson: `[{"op":"move","block_id":"b_05","parent_id":"b_06","index":0}]`,
	})
	refused := testworld.Await(app1, protocol.EventDocBlockRefused, func(m protocol.DocBlockRefusedMessage) bool {
		return m.Doc == docID && protocol.Deref(m.OpID) == "op-cycle"
	})
	if !strings.Contains(strings.ToLower(refused.Error), "cycle") {
		t.Fatalf("cycle refusal = %q, want substring cycle", refused.Error)
	}

	diskBeforeComment, err := os.ReadFile(docPath)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(diskBeforeComment), "Keepalive v2") || !strings.Contains(string(diskBeforeComment), "Pings every 20 s now") {
		t.Fatalf("concurrent td cell edits did not both persist:\n%s", diskBeforeComment)
	}

	commentRes := testworld.Request(app1, protocol.DocBlockCommentMessage{
		Cmd:       protocol.CmdDocBlockComment,
		RequestID: "cmt-1",
		Doc:       docID,
		Client:    c1,
		BlockID:   protocol.Ptr("c_06"),
		Start:     protocol.Ptr(0),
		End:       protocol.Ptr(16),
		Quote:     protocol.Ptr("Pings every 20 s"),
		Kind:      protocol.Ptr("question"),
		Text:      "Should this be 15 s?",
	}, protocol.EventDocBlockThreadResult, func(m protocol.DocBlockThreadResultMessage) bool {
		return m.RequestID == "cmt-1"
	})
	if !commentRes.Ok || protocol.Deref(commentRes.ThreadID) == "" {
		t.Fatalf("doc_block_comment = %+v", commentRes)
	}

	replyRes := testworld.Request(app1, protocol.DocBlockReplyMessage{
		Cmd:       protocol.CmdDocBlockReply,
		RequestID: "rep-1",
		Doc:       docID,
		Client:    c1,
		ThreadID:  protocol.Deref(commentRes.ThreadID),
		Text:      "Yes, 15 s works.",
		Resolve:   protocol.Ptr(true),
	}, protocol.EventDocBlockThreadResult, func(m protocol.DocBlockThreadResultMessage) bool {
		return m.RequestID == "rep-1"
	})
	if !replyRes.Ok {
		t.Fatalf("doc_block_reply = %+v", replyRes)
	}

	diskAfterComment, err := os.ReadFile(docPath)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(diskBeforeComment, diskAfterComment) {
		t.Fatalf("sidecar comment mutated .attndoc file on disk")
	}
	if strings.Contains(string(diskAfterComment), "Should this be 15 s?") {
		t.Fatalf("sidecar thread text leaked into .attndoc file")
	}

	w.restart()

	app3 := w.App()
	reopened := testworld.Request(app3, protocol.DocBlockOpenMessage{
		Cmd:         protocol.CmdDocBlockOpen,
		RequestID:   protocol.Ptr("open-3"),
		Path:        "knowledge/collab.attndoc",
		SinceRev:    protocol.Ptr(baseRev),
		PendingOpID: protocol.Ptr("op-cell-2"),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-3"
	})
	if !reopened.Success || protocol.Deref(reopened.Rev) != ev2.Rev || !strings.Contains(protocol.Deref(reopened.SidecarJson), "Should this be 15 s?") || !strings.Contains(protocol.Deref(reopened.SidecarJson), "Yes, 15 s works.") {
		t.Fatalf("reopened sidecar after restart did not persist rev/threads in SQLite: %+v", reopened)
	}
	if !protocol.Deref(reopened.PendingOpApplied) {
		t.Fatalf("reopened after restart reported pending_op_applied=%v, want true for op-cell-2", reopened.PendingOpApplied)
	}
	if len(reopened.SinceOps) != 2 || reopened.SinceOps[0].OpID != "op-cell-1" || reopened.SinceOps[1].OpID != "op-cell-2" {
		t.Fatalf("reopened since_ops = %+v, want [op-cell-1, op-cell-2]", reopened.SinceOps)
	}
	unseen := testworld.Request(app3, protocol.DocBlockOpenMessage{
		Cmd:         protocol.CmdDocBlockOpen,
		RequestID:   protocol.Ptr("open-3-unseen"),
		Path:        "knowledge/collab.attndoc",
		PendingOpID: protocol.Ptr("op-never-sent"),
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-3-unseen"
	})
	if !unseen.Success || unseen.PendingOpApplied == nil || *unseen.PendingOpApplied {
		t.Fatalf("unseen op reported pending_op_applied=%v, want false", unseen.PendingOpApplied)
	}

	externalDoc, err := attndoc.ParseStrict(diskAfterComment)
	if err != nil {
		t.Fatal(err)
	}
	externalDoc.Blocks[0].C = []attndoc.Run{{Text: "External edit title"}}
	externalRaw, err := attndoc.MarshalCanonical(externalDoc)
	if err != nil {
		t.Fatal(err)
	}
	fsWriteFile(t, docPath, externalRaw)

	app3.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     protocol.Deref(reopened.Doc),
		Client:  protocol.Deref(reopened.Client),
		OpID:    "op-after-external-write",
		BaseRev: protocol.Deref(reopened.Rev),
		OpsJson: `[{"op":"splice","block_id":"c_04","at":0,"ins":"!"}]`,
	})
	conflictRefused := testworld.Await(app3, protocol.EventDocBlockRefused, func(m protocol.DocBlockRefusedMessage) bool {
		return m.Doc == protocol.Deref(reopened.Doc) && protocol.Deref(m.OpID) == "op-after-external-write"
	})
	if !strings.Contains(strings.ToLower(conflictRefused.Error), "disk") {
		t.Fatalf("external disk conflict refusal = %q, want mention of disk change", conflictRefused.Error)
	}
	stillExternal, err := os.ReadFile(docPath)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(stillExternal, externalRaw) {
		t.Fatalf("stale doc_block_op clobbered external disk edit")
	}
}

func TestTypingInAKidReachesDiskWhenAnotherClientRetypesItsParent(t *testing.T) {
	w := newWorld(t)
	path := filepath.Join(fsNotebookRoot(t, w), "toggle.attndoc")
	fsWriteFile(t, path, []byte(`{"v":1,"blocks":[
  {"id":"b1","t":"toggle","c":["Title"],"kids":[
    {"id":"k1","t":"p","c":["Kid"]}
  ]}
]}
`))
	typist, agent := w.App(), w.App()
	open := func(app *testworld.Peer) protocol.DocBlockSnapshotMessage {
		snap := testworld.Request(app, protocol.DocBlockOpenMessage{
			Cmd:       protocol.CmdDocBlockOpen,
			RequestID: protocol.Ptr("open"),
			Path:      "toggle.attndoc",
		}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
			return protocol.Deref(m.RequestID) == "open"
		})
		if !snap.Success {
			t.Fatalf("open toggle.attndoc = %+v", snap)
		}
		return snap
	}
	typistSnap, agentSnap := open(typist), open(agent)
	change := func(app *testworld.Peer, snap protocol.DocBlockSnapshotMessage, opID, ops string) {
		app.Send(protocol.DocBlockOpMessage{
			Cmd:     protocol.CmdDocBlockOp,
			Doc:     protocol.Deref(snap.Doc),
			Client:  protocol.Deref(snap.Client),
			OpID:    opID,
			BaseRev: protocol.Deref(snap.Rev),
			OpsJson: ops,
		})
		testworld.Await(app, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
			return m.OpID == opID
		})
	}
	change(typist, typistSnap, "type", `[{"op":"splice","block_id":"k1","at":3,"ins":" typed"}]`)
	change(agent, agentSnap, "retype", `[{"op":"replace","block_id":"b1","block":{"id":"b1","t":"h2","c":["Title"],"kids":[{"id":"k1","t":"p","c":["Kid"]}]}}]`)

	want := `{"v":1,"blocks":[
  {"id":"b1","t":"h2","c":["Title"],"kids":[
    {"id":"k1","t":"p","c":["Kid typed"]}
  ]}
]}
`
	if got, err := os.ReadFile(path); err != nil || string(got) != want {
		t.Errorf("disk holds (%v)\n%s\nwant\n%s", err, got, want)
	}
}

func TestAttnDocCLIReadEditPatchPreservesBlocksAndGuardsDeletes(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	writer := protocol.SessionID(w.Spawn(app, fakeagent.Claude, w.Path("shop")))

	fullRaw, err := os.ReadFile(filepath.Join("..", "attndoc", "testdata", "golden", "full.attndoc"))
	if err != nil {
		t.Fatalf("read full.attndoc: %v", err)
	}
	root := fsNotebookRoot(t, w)
	docPath := filepath.Join(root, "knowledge", "spec.attndoc")
	fsWriteFile(t, docPath, fullRaw)

	initialDoc, err := attndoc.ParseStrict(fullRaw)
	if err != nil {
		t.Fatal(err)
	}
	beforeValues, err := attndoc.BlockCanonicalValues(initialDoc)
	if err != nil {
		t.Fatal(err)
	}

	var readPlain protocol.DocReadResult
	if err := cli.RunCommand("doc read", writer, map[string]any{"path": docPath}, &readPlain); err != nil {
		t.Fatalf("doc read: %v", err)
	}
	if readPlain.Format != "attndoc" || strings.Contains(readPlain.Content, "<!--") || !strings.Contains(readPlain.Content, "# Relay reconnect design") {
		t.Fatalf("doc read = %+v", readPlain)
	}

	var readBlocks protocol.DocReadResult
	if err := cli.RunCommand("doc read", writer, map[string]any{"path": docPath, "blocks": true}, &readBlocks); err != nil {
		t.Fatalf("doc read --blocks: %v", err)
	}
	if !strings.Contains(readBlocks.Content, `[b_01] # Relay reconnect design`) || !strings.Contains(readBlocks.Content, `<attn-block id="b_04" type="table"`) {
		t.Fatalf("doc read --blocks = %s", readBlocks.Content)
	}

	var readSection protocol.DocReadResult
	if err := cli.RunCommand("doc read", writer, map[string]any{"path": docPath, "section": "Options"}, &readSection); err != nil {
		t.Fatalf("doc read --section: %v", err)
	}
	if !strings.Contains(readSection.Content, "## Options") || strings.Contains(readSection.Content, "# Relay reconnect design") {
		t.Fatalf("doc read --section = %s", readSection.Content)
	}

	var dryEdit protocol.DocEditResult
	if err := cli.RunCommand("doc edit", writer, map[string]any{
		"path":    docPath,
		"old":     "Pings every 20 s",
		"new":     "Pings every 10 s",
		"stamp":   readPlain.Stamp,
		"dry_run": true,
	}, &dryEdit); err != nil {
		t.Fatalf("doc edit --dry-run: %v", err)
	}
	if !protocol.Deref(dryEdit.DryRun) || !strings.Contains(protocol.Deref(dryEdit.Preview), "Pings every 10 s") {
		t.Fatalf("doc edit --dry-run = %+v", dryEdit)
	}
	diskAfterDry, err := os.ReadFile(docPath)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(diskAfterDry, fullRaw) {
		t.Fatalf("doc edit --dry-run modified file on disk")
	}

	var dummy protocol.DocEditResult
	assertRefusalCode(t, cli.RunCommand("doc edit", writer, map[string]any{
		"path":  docPath,
		"old":   "Pings every 20 s",
		"new":   "Pings every 10 s",
		"stamp": "stale-stamp-value",
	}, &dummy), command.CodeStaleStamp)

	var appliedEdit protocol.DocEditResult
	if err := cli.RunCommand("doc edit", writer, map[string]any{
		"path":  docPath,
		"old":   "Pings every 20 s",
		"new":   "Pings every 10 s",
		"stamp": readPlain.Stamp,
	}, &appliedEdit); err != nil {
		t.Fatalf("doc edit: %v", err)
	}
	if appliedEdit.Outcome != "applied" || !slices.Contains(appliedEdit.AffectedBlocks, "c_06") {
		t.Fatalf("doc edit = %+v", appliedEdit)
	}

	editedBytes, err := os.ReadFile(docPath)
	if err != nil {
		t.Fatal(err)
	}
	editedDoc, err := attndoc.ParseStrict(editedBytes)
	if err != nil {
		t.Fatalf("ParseStrict(after doc edit): %v", err)
	}
	afterValues, err := attndoc.BlockCanonicalValues(editedDoc)
	if err != nil {
		t.Fatal(err)
	}
	for id, wantRaw := range beforeValues {
		if id == "b_04" || id == "r_02" || id == "c_06" {
			continue
		}
		if gotRaw := afterValues[id]; gotRaw != wantRaw {
			t.Fatalf("doc edit mutated untouched block %s:\ngot:  %s\nwant: %s", id, gotRaw, wantRaw)
		}
	}

	var markEdit protocol.DocEditResult
	if err := cli.RunCommand("doc edit", writer, map[string]any{
		"path":  docPath,
		"old":   "**two** fixes",
		"new":   "**three** fixes",
		"stamp": protocol.Deref(appliedEdit.Stamp),
	}, &markEdit); err != nil {
		t.Fatalf("doc edit(mark-preserving): %v", err)
	}
	markEditedBytes, err := os.ReadFile(docPath)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(markEditedBytes), `["seed","s-7k3f9m"]`) || !strings.Contains(string(markEditedBytes), `["doc","knowledge/relay.attndoc"]`) {
		t.Fatalf("doc edit dropped seed/doc chip marks in b_02:\n%s", markEditedBytes)
	}

	var dummyPatch protocol.DocPatchResult
	assertRefusalCode(t, cli.RunCommand("doc patch", writer, map[string]any{
		"path":  docPath,
		"ops":   `[{"op":"delete","id":"b_04"}]`,
		"stamp": protocol.Deref(markEdit.Stamp),
	}, &dummyPatch), command.CodeRichBlockDeleteRefused)

	assertRefusalCode(t, cli.RunCommand("doc patch", writer, map[string]any{
		"path":  docPath,
		"ops":   `[{"op":"move","id":"b_05","parent":"b_06","index":0}]`,
		"stamp": protocol.Deref(markEdit.Stamp),
	}, &dummyPatch), command.CodeInvalidPatch)

	assertRefusalCode(t, cli.RunCommand("doc patch", writer, map[string]any{
		"path":  docPath,
		"ops":   `[{"op":"move","id":"b_18","parent":"","index":1}]`,
		"stamp": readPlain.Stamp,
	}, &dummyPatch), command.CodeStaleStamp)

	var dryPatch protocol.DocPatchResult
	if err := cli.RunCommand("doc patch", writer, map[string]any{
		"path":    docPath,
		"ops":     `[{"op":"move","id":"b_18","parent":"","index":1},{"op":"set_attr","id":"b_07","key":"tone","value":"caution"}]`,
		"stamp":   protocol.Deref(markEdit.Stamp),
		"dry_run": true,
	}, &dryPatch); err != nil {
		t.Fatalf("doc patch --dry-run: %v", err)
	}
	if !protocol.Deref(dryPatch.DryRun) || dryPatch.AppliedOps != 2 {
		t.Fatalf("doc patch --dry-run = %+v", dryPatch)
	}

	var appliedPatch protocol.DocPatchResult
	if err := cli.RunCommand("doc patch", writer, map[string]any{
		"path":  docPath,
		"ops":   `[{"op":"move","id":"b_18","parent":"","index":1},{"op":"set_attr","id":"b_07","key":"tone","value":"caution"}]`,
		"stamp": protocol.Deref(markEdit.Stamp),
	}, &appliedPatch); err != nil {
		t.Fatalf("doc patch(move+set_attr): %v", err)
	}
	if appliedPatch.AppliedOps != 2 {
		t.Fatalf("doc patch = %+v", appliedPatch)
	}

	patchedBytes, err := os.ReadFile(docPath)
	if err != nil {
		t.Fatal(err)
	}
	patchedDoc, err := attndoc.ParseStrict(patchedBytes)
	if err != nil {
		t.Fatal(err)
	}
	if patchedDoc.Blocks[1].ID != "b_18" {
		t.Fatalf("move did not place b_18 at index 1: got %s", patchedDoc.Blocks[1].ID)
	}
	patchedValues, err := attndoc.BlockCanonicalValues(patchedDoc)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(patchedValues["b_07"], `"tone":"caution"`) {
		t.Fatalf("set_attr did not persist tone=caution on b_07: %s", patchedValues["b_07"])
	}
	var rawCheck map[string]any
	if err := json.Unmarshal(patchedBytes, &rawCheck); err != nil {
		t.Fatal(err)
	}
	if _, leaked := rawCheck["edits"]; leaked {
		t.Fatalf("attribution metadata leaked into .attndoc file")
	}

	var deletedPatch protocol.DocPatchResult
	if err := cli.RunCommand("doc patch", writer, map[string]any{
		"path":         docPath,
		"ops":          `[{"op":"delete","id":"b_04"}]`,
		"stamp":        appliedPatch.Stamp,
		"allow_delete": true,
	}, &deletedPatch); err != nil {
		t.Fatalf("doc patch(delete with allow_delete): %v", err)
	}
	if deletedPatch.AppliedOps != 1 {
		t.Fatalf("deletedPatch = %+v", deletedPatch)
	}
	afterDeleteBytes, err := os.ReadFile(docPath)
	if err != nil {
		t.Fatal(err)
	}
	afterDeleteDoc, err := attndoc.ParseStrict(afterDeleteBytes)
	if err != nil {
		t.Fatal(err)
	}
	afterDeleteValues, err := attndoc.BlockCanonicalValues(afterDeleteDoc)
	if err != nil {
		t.Fatal(err)
	}
	if _, exists := afterDeleteValues["b_04"]; exists {
		t.Fatalf("deleted block b_04 still present after allow_delete patch")
	}

	mdPath := filepath.Join(root, "knowledge", "collab-dry.md")
	mdInitial := "# Notes\n\nOriginal markdown line.\n"
	fsWriteFile(t, mdPath, []byte(mdInitial))
	startDocCollab(t, app, "knowledge/collab-dry.md", "", []protocol.SessionID{writer}, "apply_all")

	var mdRead protocol.DocReadResult
	if err := cli.RunCommand("doc read", writer, map[string]any{"path": mdPath}, &mdRead); err != nil {
		t.Fatalf("doc read (.md): %v", err)
	}
	assertRefusalCode(t, cli.RunCommand("doc edit", writer, map[string]any{
		"path":  mdPath,
		"old":   "Original markdown line.",
		"new":   "Updated markdown line.",
		"stamp": "wrong-md-stamp",
	}, &dummy), command.CodeStaleStamp)

	var mdDry protocol.DocEditResult
	if err := cli.RunCommand("doc edit", writer, map[string]any{
		"path":    mdPath,
		"old":     "Original markdown line.",
		"new":     "Updated markdown line.",
		"stamp":   mdRead.Stamp,
		"dry_run": true,
	}, &mdDry); err != nil {
		t.Fatalf("doc edit --dry-run (.md): %v", err)
	}
	if !protocol.Deref(mdDry.DryRun) || !strings.Contains(protocol.Deref(mdDry.Preview), "Updated markdown line.") {
		t.Fatalf("md dry_run = %+v", mdDry)
	}
	mdAfterDry, err := os.ReadFile(mdPath)
	if err != nil {
		t.Fatal(err)
	}
	if string(mdAfterDry) != mdInitial {
		t.Fatalf("doc edit --dry-run mutated .md file on disk:\ngot:  %q\nwant: %q", string(mdAfterDry), mdInitial)
	}
}

func TestAttnDocAgentEditsKeepContentBetweenDividers(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()

	docPath := filepath.Join(fsNotebookRoot(t, w), "knowledge", "status.attndoc")
	raw, err := attndoc.MarshalCanonical(attndoc.ImportMarkdown("Intro\n\n---\n\nStatus: open\n\n---\n\nOutro"))
	if err != nil {
		t.Fatal(err)
	}
	fsWriteFile(t, docPath, raw)
	if err := cli.RunCommand("doc edit", "", map[string]any{
		"path": docPath,
		"old":  "---\n\nStatus: open\n\n---",
		"new":  "---\n\nStatus: done\n\n---",
	}, &protocol.DocEditResult{}); err != nil {
		t.Fatalf("doc edit: %v", err)
	}
	var read protocol.DocReadResult
	if err := cli.RunCommand("doc read", "", map[string]any{"path": docPath}, &read); err != nil {
		t.Fatal(err)
	}
	if want := "Intro\n\n---\n\nStatus: done\n\n---\n\nOutro"; strings.TrimSpace(read.Content) != want {
		t.Fatalf("doc edit of a passage between dividers = %q, want %q", read.Content, want)
	}

	planted, err := cli.SeedPlant("", "Status", "---\ntitle: x\n---\n\nIntro\n\nOutro\n", "", "")
	if err != nil {
		t.Fatal(err)
	}
	if err := cli.RunCommand("seed patch", "", map[string]any{
		"seed": planted.ID,
		"ops":  `[{"op":"insert","index":0,"markdown":"---\n\nStatus: open\n\n---"}]`,
	}, &protocol.SeedEditResult{}); err != nil {
		t.Fatalf("seed patch: %v", err)
	}
	want := "---\ntitle: x\n---\n\n---\n\nStatus: open\n\n---\n\nIntro\n\nOutro"
	if got := lifeShow(t, cli, planted.ID).Seed.Body; strings.TrimSpace(got) != want {
		t.Fatalf("seed patch inserting a delimited section = %q, want %q", got, want)
	}

	var exported protocol.SeedExportResult
	if err := cli.RunCommand("seed export", "", map[string]any{"seed": planted.ID}, &exported); err != nil {
		t.Fatal(err)
	}
	body := strings.Replace(protocol.Deref(exported.Text), "Outro", "---\n\nOwner: me\n\n---\n\nOutro", 1)
	if err := cli.RunCommand("seed edit", "", map[string]any{"seed": planted.ID, "body": body}, &protocol.SeedEditResult{}); err != nil {
		t.Fatalf("whole-body seed edit: %v", err)
	}
	want = strings.Replace(want, "Outro", "---\n\nOwner: me\n\n---\n\nOutro", 1)
	if got := lifeShow(t, cli, planted.ID).Seed.Body; strings.TrimSpace(got) != want {
		t.Fatalf("whole-body edit adding a delimited section = %q, want %q", got, want)
	}

	shown := lifeShow(t, cli, planted.ID)
	doc, err := attndoc.ParseStrict([]byte(protocol.Deref(shown.Seed.BodyDocJson)))
	if err != nil {
		t.Fatal(err)
	}
	ops := fmt.Sprintf(`[{"op":"replace","id":%q,"markdown":"---\n\nStatus: done\n\n---\n\nX"}]`, doc.Blocks[len(doc.Blocks)-1].ID)
	assertRefusalCode(t, cli.RunCommand("seed patch", "", map[string]any{"seed": planted.ID, "ops": ops}, &protocol.SeedEditResult{}), command.CodeInvalidPatch)

	exportBody := func() string {
		var res protocol.SeedExportResult
		if err := cli.RunCommand("seed export", "", map[string]any{"seed": planted.ID}, &res); err != nil {
			t.Fatal(err)
		}
		return protocol.Deref(res.Text)
	}
	retitled := strings.Replace(exportBody(), "title: x", "title: y", 1)
	assertRefusalCode(t, cli.RunCommand("seed edit", "", map[string]any{"seed": planted.ID, "body": retitled}, &protocol.SeedEditResult{}), command.CodeInvalidPatch)
	if got := lifeShow(t, cli, planted.ID).Seed.Body; strings.TrimSpace(got) != want {
		t.Fatalf("refused edits changed the body to %q", got)
	}

	without := strings.Replace(exportBody(), "---\ntitle: x\n---\n\n", "", 1) + "\n\nAdded"
	if err := cli.RunCommand("seed edit", "", map[string]any{"seed": planted.ID, "body": without}, &protocol.SeedEditResult{}); err != nil {
		t.Fatalf("whole-body edit without front matter: %v", err)
	}
	if got := lifeShow(t, cli, planted.ID).Seed.Body; strings.TrimSpace(got) != want+"\n\nAdded" {
		t.Fatalf("whole-body edit without front matter = %q, want %q", got, want+"\n\nAdded")
	}
}

func TestAttnDocCLIPatchRefusesUnknownKeysAndHonorsInsertAfterAndFormatMode(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	writer := protocol.SessionID(w.Spawn(app, fakeagent.Claude, w.Path("shop")))

	seeded := attndoc.ImportMarkdown("first\n\nsecond\n\nthird")
	seededRaw, err := attndoc.MarshalCanonical(seeded)
	if err != nil {
		t.Fatal(err)
	}
	docPath := filepath.Join(fsNotebookRoot(t, w), "knowledge", "patch-keys.attndoc")
	fsWriteFile(t, docPath, seededRaw)
	firstID, secondID := seeded.Blocks[0].ID, seeded.Blocks[1].ID
	markdownOnDisk := func() string {
		t.Helper()
		raw, err := os.ReadFile(docPath)
		if err != nil {
			t.Fatal(err)
		}
		doc, err := attndoc.ParseStrict(raw)
		if err != nil {
			t.Fatal(err)
		}
		return attndoc.ExportMarkdown(doc)
	}

	var refused protocol.DocPatchResult
	assertRefusalCode(t, cli.RunCommand("doc patch", writer, map[string]any{
		"path": docPath,
		"ops":  `[{"op":"insert_after","after_id":"` + secondID + `","markdown":"NEW"}]`,
	}, &refused), command.CodeInvalidPatch)
	if got := markdownOnDisk(); got != attndoc.ExportMarkdown(seeded) {
		t.Fatalf("a refused patch changed the file:\n%s", got)
	}

	assertRefusalCode(t, cli.RunCommand("doc patch", writer, map[string]any{
		"path": docPath,
		"ops":  `[{"op":"insert_after","after":"` + secondID + `","markdown":"NEW"}] []`,
	}, &refused), command.CodeInvalidPatch)
	if got := markdownOnDisk(); got != attndoc.ExportMarkdown(seeded) {
		t.Fatalf("a patch with trailing data changed the file:\n%s", got)
	}

	var inserted protocol.DocPatchResult
	if err := cli.RunCommand("doc patch", writer, map[string]any{
		"path": docPath,
		"ops":  `[{"op":"insert_after","after":"` + secondID + `","markdown":"NEW"}]`,
	}, &inserted); err != nil {
		t.Fatalf("doc patch insert_after: %v", err)
	}
	if got := markdownOnDisk(); got != "first\n\nsecond\n\nNEW\n\nthird\n" {
		t.Fatalf("insert_after placed the block wrongly:\n%s", got)
	}

	var bolded protocol.DocPatchResult
	if err := cli.RunCommand("doc patch", writer, map[string]any{
		"path": docPath,
		"ops":  `[{"op":"format","id":"` + firstID + `","start":0,"end":3,"mark":["b"]}]`,
	}, &bolded); err != nil {
		t.Fatalf("doc patch format add: %v", err)
	}
	if got := markdownOnDisk(); !strings.HasPrefix(got, "**fir**st") {
		t.Fatalf("format add did not bold the span:\n%s", got)
	}

	var unbolded protocol.DocPatchResult
	if err := cli.RunCommand("doc patch", writer, map[string]any{
		"path": docPath,
		"ops":  `[{"op":"format","id":"` + firstID + `","start":0,"end":3,"mark":["b"],"mode":"remove"}]`,
	}, &unbolded); err != nil {
		t.Fatalf("doc patch format remove: %v", err)
	}
	if got := markdownOnDisk(); strings.Contains(got, "**") {
		t.Fatalf("format mode remove left the mark:\n%s", got)
	}
}

func TestAttnDocTwoProfileIsolation(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	appA := w.TrustedApp()
	profA := createProfile(appA, "Alpha")
	profB := createProfile(appA, "Beta")
	selectProfile(appA, string(profA.ID))
	appB := w.TrustedApp()
	selectProfile(appB, string(profB.ID))
	cli := w.Client()

	sharedDir := t.TempDir()
	withProfile := func(id string) func(*protocol.SpawnSessionMessage) {
		return func(m *protocol.SpawnSessionMessage) { m.ProfileID = protocol.ProfileID(id) }
	}
	sessA := protocol.SessionID(w.Spawn(appA, fakeagent.Claude, sharedDir, withProfile(string(profA.ID))))
	sessB := protocol.SessionID(w.Spawn(appB, fakeagent.Claude, sharedDir, withProfile(string(profB.ID))))

	planted, err := cli.SeedPlant(sessA, "Secret Alpha Roadmap", "Private Alpha body", "", "")
	if err != nil {
		t.Fatalf("seed plant in Alpha: %v", err)
	}

	sharedDoc := filepath.Join(sharedDir, "shared.attndoc")
	raw := []byte(fmt.Sprintf(
		"{\"v\":1,\"blocks\":[\n  {\"id\":\"b_01\",\"t\":\"p\",\"c\":[\"See \",[\"Fallback seed\",[[\"seed\",%q]]],\" and \",[\"Fallback doc\",[[\"doc\",\"knowledge/secret.attndoc\"]]]]}\n]}\n",
		planted.ID,
	))
	fsWriteFile(t, sharedDoc, raw)

	snapA := testworld.Request(appA, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-a"),
		Path:      sharedDoc,
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-a"
	})
	if !snapA.Success {
		t.Fatalf("open-a failed: %+v", snapA)
	}

	cmt := testworld.Request(appA, protocol.DocBlockCommentMessage{
		Cmd:       protocol.CmdDocBlockComment,
		RequestID: "cmt-a",
		Doc:       protocol.Deref(snapA.Doc),
		Client:    protocol.Deref(snapA.Client),
		BlockID:   protocol.Ptr("b_01"),
		Text:      "Alpha private thread",
	}, protocol.EventDocBlockThreadResult, func(m protocol.DocBlockThreadResultMessage) bool {
		return m.RequestID == "cmt-a"
	})
	if !cmt.Ok {
		t.Fatalf("comment-a failed: %+v", cmt)
	}

	snapB := testworld.Request(appB, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-b"),
		Path:      sharedDoc,
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-b"
	})
	if !snapB.Success {
		t.Fatalf("open-b failed: %+v", snapB)
	}
	if strings.Contains(protocol.Deref(snapB.SidecarJson), "Alpha private thread") {
		t.Fatalf("profile A sidecar thread leaked into profile B snapshot: %s", protocol.Deref(snapB.SidecarJson))
	}
	if protocol.Deref(snapB.Doc) == protocol.Deref(snapA.Doc) {
		t.Fatalf("profile B reused profile A blockDoc instance id %s", protocol.Deref(snapA.Doc))
	}

	alphaNb := w.Path("nb-alpha")
	betaNb := w.Path("nb-beta")
	testworld.Request(appA, protocol.SetSettingMessage{
		Cmd:   protocol.CmdSetSetting,
		Key:   "notebook.root",
		Value: alphaNb,
	}, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings["notebook.root"] == alphaNb
	})
	testworld.Request(appB, protocol.SetSettingMessage{
		Cmd:   protocol.CmdSetSetting,
		Key:   "notebook.root",
		Value: betaNb,
	}, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings["notebook.root"] == betaNb
	})

	secretRaw := []byte("{\"v\":1,\"blocks\":[\n  {\"id\":\"b_01\",\"t\":\"h1\",\"c\":[\"Alpha Private Plan\"]}\n]}\n")
	fsWriteFile(t, filepath.Join(alphaNb, "knowledge", "secret.attndoc"), secretRaw)

	var sharedReadB protocol.DocReadResult
	if err := cli.RunCommand("doc read", sessB, map[string]any{
		"path": sharedDoc,
	}, &sharedReadB); err != nil {
		t.Fatalf("doc read shared from Beta: %v", err)
	}
	if !strings.Contains(sharedReadB.Content, "Fallback seed") || !strings.Contains(sharedReadB.Content, "Fallback doc") {
		t.Fatalf("Beta doc read should preserve static fallback labels, got %q", sharedReadB.Content)
	}
	if strings.Contains(sharedReadB.Content, "Secret Alpha Roadmap") || strings.Contains(sharedReadB.Content, "Alpha Private Plan") {
		t.Fatalf("Beta doc read leaked Alpha entity data: %q", sharedReadB.Content)
	}

	var readRes protocol.DocReadResult
	assertRefusalCode(t, cli.RunCommand("doc read", sessB, map[string]any{
		"path": "knowledge/secret.attndoc",
	}, &readRes), command.CodeNotFound)

	if _, err := cli.SeedShow(sessB, planted.ID); err == nil {
		t.Fatalf("profile B should not be able to read profile A seed %s", planted.ID)
	}
}

func TestAttnDocExternalRewriteRefusesStaleEditorOpsAndTellsAttachedClients(t *testing.T) {
	t.Run("diffable-external-rewrite-records-history-and-transforms-concurrent-op", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		editor := w.App()
		other := w.App()

		original := "{\"v\":1,\"blocks\":[\n  {\"id\":\"b_01\",\"t\":\"p\",\"c\":[\"Keepalive\"]},\n  {\"id\":\"b_02\",\"t\":\"toggle\",\"c\":[\"Untouched toggle\"],\"kids\":[\n    {\"id\":\"k_01\",\"t\":\"p\",\"c\":[\"Inside\"]}\n  ]},\n  {\"id\":\"b_03\",\"t\":\"p\",\"c\":[\"Footer\"]}\n]}\n"
		rewritten := "{\"v\":1,\"blocks\":[\n  {\"id\":\"b_01\",\"t\":\"p\",\"c\":[\"Heartbeat Keepalive\"]},\n  {\"id\":\"b_02\",\"t\":\"toggle\",\"c\":[\"Untouched toggle\"],\"kids\":[\n    {\"id\":\"k_01\",\"t\":\"p\",\"c\":[\"Inside\"]}\n  ]},\n  {\"id\":\"b_03\",\"t\":\"p\",\"c\":[\"Footer v2\"]}\n]}\n"
		root := fsNotebookRoot(t, w)
		docPath := filepath.Join(root, "knowledge", "diffable.attndoc")
		fsWriteFile(t, docPath, []byte(original))

		open := func(app *testworld.Peer, requestID string, sinceRev *int) protocol.DocBlockSnapshotMessage {
			return testworld.Request(app, protocol.DocBlockOpenMessage{
				Cmd:       protocol.CmdDocBlockOpen,
				RequestID: protocol.Ptr(requestID),
				Path:      "knowledge/diffable.attndoc",
				SinceRev:  sinceRev,
			}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
				return protocol.Deref(m.RequestID) == requestID
			})
		}
		editorSnap := open(editor, "open-editor", nil)
		if !editorSnap.Success {
			t.Fatalf("editor open = %+v", editorSnap)
		}
		docID := protocol.Deref(editorSnap.Doc)
		editorClient := protocol.Deref(editorSnap.Client)
		editorRev := protocol.Deref(editorSnap.Rev)

		fsWriteFile(t, docPath, []byte(rewritten))
		otherSnap := open(other, "open-other", protocol.Ptr(editorRev))
		if !otherSnap.Success || protocol.Deref(otherSnap.DocJson) != rewritten {
			t.Fatalf("other open = %+v", otherSnap)
		}
		if protocol.Deref(otherSnap.Rev) != editorRev+1 {
			t.Fatalf("rev after diffable external rewrite = %d, want %d", protocol.Deref(otherSnap.Rev), editorRev+1)
		}
		if len(otherSnap.SinceOps) != 1 || otherSnap.SinceOps[0].Rev != editorRev+1 {
			t.Fatalf("since_ops after diffable external rewrite = %+v, want 1 contiguous op at rev %d", otherSnap.SinceOps, editorRev+1)
		}

		broadcast := testworld.Await(editor, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
			return m.Doc == docID && m.Client == editorClient && m.Rev == editorRev+1
		})
		if !strings.Contains(broadcast.OpsJson, "Heartbeat ") || !strings.Contains(broadcast.OpsJson, " v2") {
			t.Fatalf("broadcast diff ops = %s, want splices for b_01 and b_03", broadcast.OpsJson)
		}
		if strings.Contains(broadcast.OpsJson, `"b_02"`) {
			t.Fatalf("broadcast diff ops touched unchanged middle block b_02: %s", broadcast.OpsJson)
		}
		if strings.Contains(protocol.Deref(broadcast.SidecarJson), `"b_02"`) {
			t.Fatalf("sidecar attributed unchanged middle block b_02: %s", protocol.Deref(broadcast.SidecarJson))
		}

		editor.Send(protocol.DocBlockOpMessage{
			Cmd:     protocol.CmdDocBlockOp,
			Doc:     docID,
			Client:  editorClient,
			OpID:    "concurrent-splice",
			BaseRev: editorRev,
			OpsJson: `[{"op":"splice","block_id":"b_01","at":9,"ins":"X"}]`,
		})
		applied := testworld.Await(editor, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
			return m.Doc == docID && m.Client == editorClient && m.OpID == "concurrent-splice"
		})
		if applied.Rev != editorRev+2 {
			t.Fatalf("concurrent splice landed at rev %d, want %d", applied.Rev, editorRev+2)
		}
		onDisk, err := os.ReadFile(docPath)
		if err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(string(onDisk), "Heartbeat KeepaliveX") {
			t.Fatalf("concurrent splice did not OT-rebase cleanly after external rewrite:\n%s", onDisk)
		}
	})

	t.Run("undiffable-external-rewrite-refuses-stale-editor-ops-and-tells-attached-clients", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		editor := w.App()
		other := w.App()

		original := "{\"v\":1,\"blocks\":[\n  {\"id\":\"b_01\",\"t\":\"p\",\"c\":[\"Keepalive\"]}\n]}\n"
		rewritten := "{\"v\":1,\"custom_meta\":true,\"blocks\":[\n  {\"id\":\"b_01\",\"t\":\"p\",\"c\":[\"Heartbeat Keepalive\"]}\n]}\n"
		root := fsNotebookRoot(t, w)
		docPath := filepath.Join(root, "knowledge", "stale.attndoc")
		fsWriteFile(t, docPath, []byte(original))

		open := func(app *testworld.Peer, requestID string) protocol.DocBlockSnapshotMessage {
			return testworld.Request(app, protocol.DocBlockOpenMessage{
				Cmd:       protocol.CmdDocBlockOpen,
				RequestID: protocol.Ptr(requestID),
				Path:      "knowledge/stale.attndoc",
			}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
				return protocol.Deref(m.RequestID) == requestID
			})
		}
		editorSnap := open(editor, "open-editor")
		if !editorSnap.Success {
			t.Fatalf("editor open = %+v", editorSnap)
		}
		docID := protocol.Deref(editorSnap.Doc)
		editorClient := protocol.Deref(editorSnap.Client)

		fsWriteFile(t, docPath, []byte(rewritten))
		otherSnap := open(other, "open-other")
		if !otherSnap.Success || !strings.Contains(protocol.Deref(otherSnap.DocJson), "Heartbeat Keepalive") {
			t.Fatalf("other open = %+v", otherSnap)
		}
		if protocol.Deref(otherSnap.Rev) <= protocol.Deref(editorSnap.Rev) {
			t.Fatalf("rev after an external rewrite = %d, want above %d", protocol.Deref(otherSnap.Rev), protocol.Deref(editorSnap.Rev))
		}

		told := testworld.Await(editor, protocol.EventDocBlockRefused, func(m protocol.DocBlockRefusedMessage) bool {
			return m.Doc == docID && m.Client == editorClient && m.OpID == nil
		})
		if !strings.Contains(told.Error, "reopen to resync") {
			t.Fatalf("resync notice = %q", told.Error)
		}

		editor.Send(protocol.DocBlockOpMessage{
			Cmd:     protocol.CmdDocBlockOp,
			Doc:     docID,
			Client:  editorClient,
			OpID:    "stale-splice",
			BaseRev: protocol.Deref(editorSnap.Rev),
			OpsJson: `[{"op":"splice","block_id":"b_01","at":9,"ins":"X"}]`,
		})
		refused := testworld.Await(editor, protocol.EventDocBlockRefused, func(m protocol.DocBlockRefusedMessage) bool {
			return m.Doc == docID && protocol.Deref(m.OpID) == "stale-splice"
		})
		if !strings.Contains(refused.Error, "reopen") {
			t.Fatalf("stale splice refusal = %q", refused.Error)
		}
		onDisk, err := os.ReadFile(docPath)
		if err != nil {
			t.Fatal(err)
		}
		if string(onDisk) != rewritten {
			t.Fatalf("a refused stale splice changed the file:\n%s", onDisk)
		}

		resynced := open(editor, "open-editor-again")
		if !resynced.Success || !strings.Contains(protocol.Deref(resynced.DocJson), "Heartbeat Keepalive") {
			t.Fatalf("resynced open = %+v", resynced)
		}
		editor.Send(protocol.DocBlockOpMessage{
			Cmd:     protocol.CmdDocBlockOp,
			Doc:     protocol.Deref(resynced.Doc),
			Client:  protocol.Deref(resynced.Client),
			OpID:    "fresh-splice",
			BaseRev: protocol.Deref(resynced.Rev),
			OpsJson: `[{"op":"splice","block_id":"b_01","at":19,"ins":"!"}]`,
		})
		testworld.Await(editor, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
			return m.OpID == "fresh-splice"
		})
		onDisk, err = os.ReadFile(docPath)
		if err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(string(onDisk), "Heartbeat Keepalive!") {
			t.Fatalf("splice after resync did not land in the new text:\n%s", onDisk)
		}
	})
}

func TestABlockChangeSentAfterAProfileSwitchIsWrittenOnlyForTheApp(t *testing.T) {
	const typed = "{\"v\":1,\"blocks\":[\n  {\"id\":\"b_01\",\"t\":\"p\",\"c\":[%q]}\n]}\n"
	w := newWorld(t, fakeagent.Claude)
	side := createProfile(w.TrustedApp(), "Side")
	root := fsNotebookRoot(t, w)
	for _, tc := range []struct {
		name string
		peer *testworld.Peer
		want string
	}{
		{"the app", w.TrustedApp(), "start more"},
		{"a client that is not the app", w.App(), "start"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join("knowledge", uuid.NewString()+".attndoc")
			fsWriteFile(t, filepath.Join(root, path), fmt.Appendf(nil, typed, "start"))
			snap := testworld.Request(tc.peer, protocol.DocBlockOpenMessage{
				Cmd: protocol.CmdDocBlockOpen, RequestID: protocol.Ptr(path), Path: path,
			}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
				return protocol.Deref(m.RequestID) == path
			})
			if !snap.Success {
				t.Fatalf("open: %s", protocol.Deref(snap.Error))
			}

			selectProfile(tc.peer, string(side.ID))
			op := protocol.DocBlockOpMessage{
				Cmd: protocol.CmdDocBlockOp, Doc: protocol.Deref(snap.Doc), Client: protocol.Deref(snap.Client),
				OpID: "late", BaseRev: protocol.Deref(snap.Rev), OpsJson: `[{"op":"splice","block_id":"b_01","at":5,"ins":" more"}]`,
			}
			tc.peer.Send(op)
			if tc.want == "start" {
				testworld.Await(tc.peer, protocol.EventDocBlockRefused, func(m protocol.DocBlockRefusedMessage) bool {
					return protocol.Deref(m.OpID) == op.OpID
				})
			} else {
				testworld.Await(tc.peer, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
					return m.OpID == op.OpID && m.Client == op.Client
				})
			}

			got, err := os.ReadFile(filepath.Join(root, path))
			if err != nil {
				t.Fatal(err)
			}
			if want := fmt.Sprintf(typed, tc.want); string(got) != want {
				t.Errorf("the file holds %s, want %s", got, want)
			}
		})
	}
}
