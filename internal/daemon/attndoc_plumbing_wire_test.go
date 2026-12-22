package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAttnDocPlumbingWorksAcrossF3SitesWithFlagOff(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	w.closeWatchWindows()
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	writer := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(writer))}

	if val := app.Initial.Settings["attn_docs_enabled"]; val == "true" {
		t.Fatalf("attn_docs_enabled defaulted to %q, want off", val)
	}

	root := fsNotebookRoot(t, w)
	docPath := filepath.Join(root, "knowledge", "plan.attndoc")
	notePath := filepath.Join(root, "knowledge", "index.md")
	brokenPath := filepath.Join(root, "knowledge", "broken.attndoc")
	docContent := `{"v":1,"blocks":[
  {"id":"b_01","t":"h1","c":["Plan"]},
  {"id":"b_02","t":"p","c":["See ",["index",[["doc","/knowledge/index.md"]]]]}
]}
`
	updatedDocContent := `{"v":1,"blocks":[
  {"id":"b_01","t":"h1","c":["Plan"]},
  {"id":"b_02","t":"p","c":["See ",["index",[["doc","/knowledge/index.md"]]]," updated"]}
]}
`
	fsWriteFile(t, docPath, []byte(docContent))
	fsWriteFile(t, notePath, []byte("# Index\n\nSee [plan](/knowledge/plan.attndoc).\n"))
	fsWriteFile(t, brokenPath, []byte(`{"v":1,"blocks":[broken`))

	opened := narrowed[protocol.OpenResult](t, agent.mustCall(t, "open", map[string]any{"path": docPath}).StructuredContent)
	if opened.Opened != docPath {
		t.Fatalf("open(%s) = %+v", docPath, opened)
	}

	sentDoc := filepath.Join(w.Path("shop"), "sent.attndoc")
	if err := os.WriteFile(sentDoc, []byte(docContent), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := cli.OpenSentFiles(protocol.SessionID(writer), []string{sentDoc}); err != nil {
		t.Fatalf("OpenSentFiles(.attndoc): %v", err)
	}
	var tilePaths []string
	for _, tile := range desktopTree(t, currentDesktop(t, w)).tiles() {
		if tile.TileKind == "markdown" {
			tilePaths = append(tilePaths, tile.TileParams)
		}
	}
	for _, want := range []string{docPath, sentDoc} {
		if !slices.Contains(tilePaths, want) {
			t.Fatalf("open tiles = %v, want %s", tilePaths, want)
		}
	}

	editor := liveOpen(t, app, "knowledge/plan.attndoc")
	if editor.confirmed.Text != docContent {
		t.Fatalf("liveOpen(knowledge/plan.attndoc) = %q, want %q", editor.confirmed.Text, docContent)
	}
	editFiles(t, w, cli, writer, docPath)
	liveWrite(t, docPath, updatedDocContent)
	write := editor.next()
	edit := editor.confirmed.Edits[write.Edit.ID]
	if edit.Author.Kind != livedoc.AuthorAgent || edit.Author.SessionID != writer || editor.confirmed.Text != updatedDocContent {
		t.Fatalf("liveDocEdited(.attndoc) edit = %+v, text = %q, want agent %s and updated content", edit, editor.confirmed.Text, writer)
	}
	editor.close()

	editedOnlyDoc := filepath.Join(w.Path("shop"), "edited-only.attndoc")
	if err := os.WriteFile(editedOnlyDoc, []byte(docContent), 0o644); err != nil {
		t.Fatal(err)
	}
	editFiles(t, w, cli, writer, editedOnlyDoc)
	if got := paths(recentFiles(app, 10)); !slices.Contains(got, editedOnlyDoc) {
		t.Fatalf("recent files after RecordFilesEdited(%s) = %v, want edited-only .attndoc", editedOnlyDoc, got)
	}

	indexed := fsAskIndex(app, "", "md", "attndoc")
	if !indexed.Success || !slices.Contains(indexed.Files, "knowledge/plan.attndoc") || !slices.Contains(indexed.Files, "knowledge/index.md") {
		t.Fatalf("fs_index(md, attndoc) = %+v (err=%q), want both knowledge/plan.attndoc and knowledge/index.md", indexed, protocol.Deref(indexed.Error))
	}

	backToDoc := notebookAskBacklinks(app, "/knowledge/plan.attndoc")
	if len(backToDoc.Entries) != 1 || backToDoc.Entries[0].Path != "knowledge/index.md" {
		t.Fatalf("backlinks to plan.attndoc = %+v, want [knowledge/index.md]", backToDoc.Entries)
	}
	backToMD := notebookAskBacklinks(app, "/knowledge/index.md")
	if len(backToMD.Entries) != 1 || backToMD.Entries[0].Path != "knowledge/plan.attndoc" {
		t.Fatalf("backlinks to index.md = %+v, want [knowledge/plan.attndoc]", backToMD.Entries)
	}
	if gotTitle := protocol.Deref(backToMD.Entries[0].Title); gotTitle != "Plan" {
		t.Fatalf("backlink title for plan.attndoc = %q, want %q", gotTitle, "Plan")
	}
	if gotType := protocol.Deref(backToMD.Entries[0].Type); gotType != "attndoc" {
		t.Fatalf("backlink type for plan.attndoc = %q, want %q", gotType, "attndoc")
	}

	asked, err := cli.AskOpen(protocol.SessionID(writer), "", "Read [the plan]("+docPath+").\n\n"+cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatalf("AskOpen with .attndoc reference: %v", err)
	}
	if !slices.ContainsFunc(asked.References, func(r protocol.AskReference) bool {
		return r.Text == docPath && r.Kind == protocol.AskReferenceKindFile
	}) {
		t.Fatalf("ask references for .attndoc = %+v, want file", asked.References)
	}

	planted, err := cli.SeedPlant(protocol.SessionID(writer), "Seed with attndoc file", "See attached doc.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	seedFilePath := filepath.Join(root, "seeds", planted.ID, "spec.attndoc")
	fsWriteFile(t, seedFilePath, []byte(docContent))
	targetRes := testworld.Request(app, protocol.SeedFileTargetMessage{
		Cmd:            protocol.CmdSeedFileTarget,
		RequestID:      "sft-attndoc",
		SeedID:         planted.ID,
		RelativeTarget: "spec.attndoc",
		Purpose:        "link",
	}, protocol.EventSeedFileTargetResult, func(r protocol.SeedFileTargetResultMessage) bool {
		return r.RequestID == "sft-attndoc"
	})
	if targetRes.Error != nil || targetRes.Result == nil || protocol.Deref(targetRes.Result.Path) != seedFilePath {
		t.Fatalf("seed_file_target(spec.attndoc) = %+v, want path %s", targetRes, seedFilePath)
	}
}
