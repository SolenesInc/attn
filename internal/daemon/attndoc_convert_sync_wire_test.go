package daemon_test

import (
	"bytes"
	"database/sql"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	_ "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func mustRawAttr(t *testing.T, v any) json.RawMessage {
	t.Helper()
	b, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return json.RawMessage(b)
}

func requestDocConvert(app *testworld.Peer, reqID, path, host string, target protocol.DocConvertTarget) protocol.DocConvertResultMessage {
	msg := protocol.DocConvertMessage{
		Cmd:       protocol.CmdDocConvert,
		RequestID: reqID,
		Path:      path,
		Target:    target,
	}
	if host != "" {
		msg.Host = protocol.Ptr(host)
	}
	return testworld.Request(app, msg, protocol.EventDocConvertResult, func(m protocol.DocConvertResultMessage) bool {
		return m.RequestID == reqID
	})
}

func requestDocCopyToNotebook(app *testworld.Peer, reqID, path, host, nbPath string) protocol.DocCopyToNotebookResultMessage {
	msg := protocol.DocCopyToNotebookMessage{
		Cmd:       protocol.CmdDocCopyToNotebook,
		RequestID: reqID,
		Path:      path,
	}
	if host != "" {
		msg.Host = protocol.Ptr(host)
	}
	if nbPath != "" {
		msg.NotebookPath = protocol.Ptr(nbPath)
	}
	return testworld.Request(app, msg, protocol.EventDocCopyToNotebookResult, func(m protocol.DocCopyToNotebookResultMessage) bool {
		return m.RequestID == reqID
	})
}

func requestDocCopyBack(app *testworld.Peer, reqID, nbPath string, confirmFull bool) protocol.DocCopyBackResultMessage {
	msg := protocol.DocCopyBackMessage{
		Cmd:          protocol.CmdDocCopyBack,
		RequestID:    reqID,
		NotebookPath: nbPath,
	}
	if confirmFull {
		msg.ConfirmFullExport = protocol.Ptr(true)
	}
	return testworld.Request(app, msg, protocol.EventDocCopyBackResult, func(m protocol.DocCopyBackResultMessage) bool {
		return m.RequestID == reqID
	})
}

func convertDocToEditedMarkdown(t *testing.T, app *testworld.Peer, root, name, docJSON string, edit func(md string) string) (protocol.DocConvertResultMessage, string, string) {
	t.Helper()
	attnPath := filepath.Join(root, "notes", name+".attndoc")
	mdPath := filepath.Join(root, "notes", name+".md")
	fsWriteFile(t, attnPath, []byte(docJSON))
	if res := requestDocConvert(app, name+"-md", "notes/"+name+".attndoc", "", protocol.DocConvertTargetMarkdown); !res.Success {
		t.Fatalf("convert %s to markdown: %s", name, protocol.Deref(res.Error))
	}
	exported, err := os.ReadFile(mdPath)
	if err != nil {
		t.Fatal(err)
	}
	edited := edit(string(exported))
	fsWriteFile(t, mdPath, []byte(edited))
	return requestDocConvert(app, name+"-back", "notes/"+name+".md", "", protocol.DocConvertTargetAttndoc), string(exported), edited
}

func assertConvertRefusedUntouched(t *testing.T, root, name, edited string, res protocol.DocConvertResultMessage, reason string) {
	t.Helper()
	if res.Success || !strings.Contains(protocol.Deref(res.Error), reason) {
		t.Fatalf("convert %s back = success %v %q, want a refusal naming %q", name, res.Success, protocol.Deref(res.Error), reason)
	}
	if got, err := os.ReadFile(filepath.Join(root, "notes", name+".md")); err != nil || string(got) != edited {
		t.Fatalf("refused convert touched %s.md: err=%v got %q", name, err, got)
	}
	if _, err := os.Stat(filepath.Join(root, "notes", name+".attndoc")); !os.IsNotExist(err) {
		t.Fatalf("refused convert left %s.attndoc: %v", name, err)
	}
}

func convertedDoc(t *testing.T, root, name string) attndoc.Doc {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join(root, "notes", name+".attndoc"))
	if err != nil {
		t.Fatal(err)
	}
	doc, err := attndoc.ParseStrict(raw)
	if err != nil {
		t.Fatal(err)
	}
	return doc
}

func TestAttnDocConvertBackKeepsTheLayoutOrLeavesTheEditedNoteAlone(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	root := fsNotebookRoot(t, w)

	laidOut := `{"v":1,"page":{"width":"wide"},"frontmatter":"---\ntitle: Plan\n---\n","blocks":[
{"id":"tbl","t":"table","attrs":{"col_order":["c1","c2"],"cols":{"c1":{"w":80},"c2":{"w":20}}},"kids":[{"id":"r0","t":"tr","attrs":{"header":true},"kids":[{"id":"c00","t":"td","attrs":{"col":"c1"},"c":["Item"]},{"id":"c01","t":"td","attrs":{"col":"c2"},"c":["Owner"]}]}]},
{"id":"tog","t":"toggle","c":["Details"],"kids":[{"id":"inside","t":"p","c":["Inside the toggle"]}]}]}`

	appended := map[string]string{
		"wrapped": "\nA new note that wraps\nonto a second line.\n",
		"starred": "\n* a bullet\n",
	}
	for name, added := range appended {
		res, exported, edited := convertDocToEditedMarkdown(t, app, root, name, laidOut, func(md string) string { return md + added })
		assertConvertRefusedUntouched(t, root, name, edited, res, fmt.Sprintf("line %d", strings.Count(exported, "\n")+2))

		fsWriteFile(t, filepath.Join(root, "notes", name+".md"), []byte(strings.Replace(exported, "title: Plan", "title: Renamed", 1)+"\n- a bullet\n"))
		if res := requestDocConvert(app, name+"-fixed", "notes/"+name+".md", "", protocol.DocConvertTargetAttndoc); !res.Success {
			t.Fatalf("convert %s back once it reads as attn writes it: %s", name, protocol.Deref(res.Error))
		}
		doc := convertedDoc(t, root, name)
		if doc.Page == nil || doc.Page.Width != "wide" || !strings.Contains(string(doc.Blocks[0].Attrs["cols"]), "80") || doc.Blocks[1].T != attndoc.BlockToggle {
			t.Fatalf("convert %s back lost the layout: page=%+v blocks=%+v", name, doc.Page, doc.Blocks)
		}
		if !strings.Contains(attndoc.ExportMarkdown(doc), "title: Renamed") {
			t.Fatalf("convert %s back kept the old front matter:\n%s", name, attndoc.ExportMarkdown(doc))
		}
	}

	starred := attndoc.ImportMarkdownKeepingSource("* one\n* two\n\nA wrapped\nparagraph.\n")
	starred.Page = &attndoc.Page{Width: "wide"}
	starredJSON, err := attndoc.MarshalCanonical(starred)
	if err != nil {
		t.Fatal(err)
	}
	tidied, _, tidy := convertDocToEditedMarkdown(t, app, root, "tidied", string(starredJSON), func(md string) string { return strings.ReplaceAll(md, "* ", "- ") })
	if !tidied.Success {
		t.Fatalf("convert a tidied note back: %s", protocol.Deref(tidied.Error))
	}
	if doc := convertedDoc(t, root, "tidied"); doc.Page == nil || attndoc.ExportMarkdown(doc) != tidy {
		t.Fatalf("tidied note came back as page=%+v %q, want %q", doc.Page, attndoc.ExportMarkdown(doc), tidy)
	}

	plain := `{"v":1,"blocks":[{"id":"only","t":"p","c":["Just words"]}]}`
	res, _, edited := convertDocToEditedMarkdown(t, app, root, "plain", plain, func(md string) string { return md + appended["wrapped"] })
	if !res.Success {
		t.Fatalf("convert a doc with no layout back: %s", protocol.Deref(res.Error))
	}
	if got := attndoc.ExportMarkdown(convertedDoc(t, root, "plain")); got != edited {
		t.Fatalf("convert back changed the note: got %q want %q", got, edited)
	}
}

func TestAttnDocConvertBackKeepsNestedAndFoldedContainersOrRefuses(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	root := fsNotebookRoot(t, w)
	appendLine := func(md string) string { return md + "\nAppended later.\n" }

	nested := map[string]string{
		"toggle-in-column": `{"v":1,"blocks":[{"id":"cols","t":"columns","kids":[
{"id":"c1","t":"col","kids":[{"id":"tog","t":"toggle","c":["Nested"],"kids":[{"id":"in","t":"p","c":["Inside"]}]}]},
{"id":"c2","t":"col","kids":[{"id":"right","t":"p","c":["Right side"]}]}]}]}`,
		"toggle-in-toggle": `{"v":1,"blocks":[{"id":"outer","t":"toggle","c":["Outer"],"kids":[{"id":"tog","t":"toggle","c":["Nested"],"kids":[{"id":"in","t":"p","c":["Inside"]}]}]}]}`,
	}
	for name, doc := range nested {
		res, exported, edited := convertDocToEditedMarkdown(t, app, root, name, doc, appendLine)
		assertConvertRefusedUntouched(t, root, name, edited, res, "inside another block")

		fsWriteFile(t, filepath.Join(root, "notes", name+".md"), []byte(exported))
		if res := requestDocConvert(app, name+"-undone", "notes/"+name+".md", "", protocol.DocConvertTargetAttndoc); !res.Success {
			t.Fatalf("convert %s back after undoing the edit: %s", name, protocol.Deref(res.Error))
		}
		want, err := attndoc.ParseStrict([]byte(doc))
		if err != nil {
			t.Fatal(err)
		}
		got, err := attndoc.MarshalCanonical(convertedDoc(t, root, name))
		if err != nil {
			t.Fatal(err)
		}
		if canonical, err := attndoc.MarshalCanonical(want); err != nil || !bytes.Equal(got, canonical) {
			t.Fatalf("convert %s back changed the doc: err=%v\n%s", name, err, got)
		}
	}

	inCallout := `{"v":1,"blocks":[{"id":"call","t":"callout","attrs":{"tone":"note"},"kids":[{"id":"tog","t":"toggle","c":["Nested"],"kids":[{"id":"in","t":"p","c":["Inside"]}]}]}]}`
	kept, _, _ := convertDocToEditedMarkdown(t, app, root, "callout-untouched", inCallout, appendLine)
	if !kept.Success {
		t.Fatalf("convert back with the callout untouched: %s", protocol.Deref(kept.Error))
	}
	if doc := convertedDoc(t, root, "callout-untouched"); len(doc.Blocks[0].Kids) != 1 || doc.Blocks[0].Kids[0].T != attndoc.BlockToggle {
		t.Fatalf("untouched callout lost its toggle: %+v", doc.Blocks[0])
	}
	res, _, edited := convertDocToEditedMarkdown(t, app, root, "callout-edited", inCallout, func(md string) string { return strings.Replace(md, "Inside", "Changed inside", 1) })
	assertConvertRefusedUntouched(t, root, "callout-edited", edited, res, "inside another block")

	folded := `{"v":1,"blocks":[{"id":"tog","t":"toggle","attrs":{"collapsed":true},"c":["Folded"],"kids":[{"id":"in","t":"p","c":["Hidden"]}]}]}`
	res, _, _ = convertDocToEditedMarkdown(t, app, root, "folded", folded, appendLine)
	if !res.Success {
		t.Fatalf("convert an edited folded toggle back: %s", protocol.Deref(res.Error))
	}
	if doc := convertedDoc(t, root, "folded"); doc.Blocks[0].T != attndoc.BlockToggle || string(doc.Blocks[0].Attrs["collapsed"]) != "true" {
		t.Fatalf("folded toggle came back open: %+v", doc.Blocks[0])
	}
}

func TestAttnDocConvertKeepsTheNoteByteForByteOrLeavesItAlone(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	root := fsNotebookRoot(t, w)

	note := "---\ntitle: Weekly plan\ntags: [a, b]\n---\n# Plan\n\nRun **bold `code`** now.\n\n> quote one\n> quote two\n\n* item one\n  wrapped line\n"
	md := filepath.Join(root, "notes", "plan.md")
	ad := filepath.Join(root, "notes", "plan.attndoc")
	fsWriteFile(t, md, []byte(note))
	open := liveOpen(t, app, "notes/plan.md")
	open.send("typed", insertAt(len(note), "\nTyped last.\n"))
	open.confirm("typed")
	note += "\nTyped last.\n"

	mark := app.EventCount()
	if res := requestDocConvert(app, "exact-there", "notes/plan.md", "", protocol.DocConvertTargetAttndoc); !res.Success {
		t.Fatalf("convert to attn doc: %s", protocol.Deref(res.Error))
	}
	testworld.AwaitSince(app, mark, protocol.EventLiveDocRefused, func(m protocol.LiveDocRefusedMessage) bool { return m.Doc == open.doc })
	if res := requestDocConvert(app, "exact-back", "notes/plan.attndoc", "", protocol.DocConvertTargetMarkdown); !res.Success {
		t.Fatalf("convert back to markdown: %s", protocol.Deref(res.Error))
	}
	if got, err := os.ReadFile(md); err != nil || string(got) != note {
		t.Fatalf("round trip changed the note: err=%v\ngot:  %q\nwant: %q", err, got, note)
	}

	for i, changed := range []string{"# Title\nbody right under the heading\n", "no final newline"} {
		fsWriteFile(t, md, []byte(changed))
		res := requestDocConvert(app, fmt.Sprintf("inexact-%d", i), "notes/plan.md", "", protocol.DocConvertTargetAttndoc)
		if res.Success || !strings.Contains(protocol.Deref(res.Error), "without changing its text") {
			t.Fatalf("convert %q = %+v, want a refusal", changed, res)
		}
		if got, err := os.ReadFile(md); err != nil || string(got) != changed {
			t.Fatalf("refused convert touched the note: err=%v got %q want %q", err, got, changed)
		}
		if _, err := os.Stat(ad); !os.IsNotExist(err) {
			t.Fatalf("refused convert of %q left an .attndoc: %v", changed, err)
		}
	}
}

func TestAttnDocConvertRefusesANoteHoldingReviewState(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	repo := t.TempDir()
	const note = "Keep retry bounded here.\n"

	commented := filepath.Join(repo, "commented.md")
	fsWriteFile(t, commented, []byte(note))
	editor := liveOpen(t, app, commented)
	opened := testworld.Request(app, protocol.DocThreadActMessage{
		Cmd: protocol.CmdDocThreadAct, Doc: editor.doc, Client: editor.client, Act: "open",
		Quote: protocol.Ptr("retry bounded"), Start: protocol.Ptr(5), End: protocol.Ptr(18), Text: protocol.Ptr("Cap it?"),
	}, protocol.EventDocThreadActResult, func(protocol.DocThreadActResultMessage) bool { return true })
	if !opened.Ok {
		t.Fatalf("open thread: %s", protocol.Deref(opened.Error))
	}
	res := requestDocConvert(app, "commented", commented, "", protocol.DocConvertTargetAttndoc)
	if res.Success || !strings.Contains(protocol.Deref(res.Error), "comment thread") {
		t.Fatalf("convert with a thread = %+v, want a refusal", res)
	}
	if threads := liveOpen(t, app, commented).confirmed.Threads; len(threads) != 1 {
		t.Fatalf("threads after the refused convert = %+v", threads)
	}

	suggested := filepath.Join(repo, "suggested.md")
	fsWriteFile(t, suggested, []byte(note))
	writer := protocol.SessionID(w.Spawn(app, fakeagent.Claude, repo))
	writerRun := w.Launched(string(writer))
	startDocCollab(t, app, suggested, "", []protocol.SessionID{writer}, "suggest_all")
	writerRun.Prompted()
	writerRun.Reply("ready")
	var edit protocol.DocEditResult
	if err := cli.RunCommand("doc edit", writer, map[string]any{"path": suggested, "old": "bounded", "new": "capped"}, &edit); err != nil {
		t.Fatalf("doc edit: %v", err)
	}
	res = requestDocConvert(app, "suggested", suggested, "", protocol.DocConvertTargetAttndoc)
	if res.Success || !strings.Contains(protocol.Deref(res.Error), "pending suggestion") {
		t.Fatalf("convert with a suggestion = %+v, want a refusal", res)
	}
	review := liveOpen(t, app, suggested)
	app.Send(protocol.LiveDocSuggestionMessage{Cmd: protocol.CmdLiveDocSuggestion, Doc: review.doc, Client: review.client, Suggestion: protocol.Deref(edit.Suggestion), Act: protocol.LiveDocSuggestionActDismiss})
	review.next()

	startDocCollab(t, app, suggested, "", []protocol.SessionID{writer}, "apply_all")
	if err := cli.RunCommand("doc edit", writer, map[string]any{"path": suggested, "old": " bounded", "new": ""}, &edit); err != nil {
		t.Fatalf("doc edit: %v", err)
	}
	removal := review.next()
	for removal.Kind != "splices" {
		removal = review.next()
	}
	res = requestDocConvert(app, "removed", suggested, "", protocol.DocConvertTargetAttndoc)
	if res.Success || !strings.Contains(protocol.Deref(res.Error), "removed text") {
		t.Fatalf("convert with an unreviewed removal = %+v, want a refusal", res)
	}
	app.Send(protocol.LiveDocReviewMessage{Cmd: protocol.CmdLiveDocReview, Doc: review.doc, Client: review.client, Edits: []string{removal.Edit.ID}})
	review.next()
	if res = requestDocConvert(app, "reviewed", suggested, "", protocol.DocConvertTargetAttndoc); !res.Success {
		t.Fatalf("convert after keeping the edit: %s", protocol.Deref(res.Error))
	}
}

func TestAttnDocConvertLRURenameEditFailureAndProfileIsolation(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	root := fsNotebookRoot(t, w)

	richDoc := attndoc.Doc{
		V:    attndoc.SchemaVersion,
		Page: &attndoc.Page{Width: "wide"},
		Blocks: []attndoc.Block{
			{ID: "b_h1", T: attndoc.BlockHeading1, C: []attndoc.Run{{Text: "Architecture"}}},
			{
				ID: "b_cols",
				T:  attndoc.BlockColumns,
				Kids: []attndoc.Block{
					{
						ID:    "b_col1",
						T:     attndoc.BlockColumn,
						Attrs: map[string]json.RawMessage{"w": mustRawAttr(t, 60)},
						Kids: []attndoc.Block{
							{ID: "b_left", T: attndoc.BlockParagraph, C: []attndoc.Run{{Text: "Left column survives"}}},
						},
					},
					{
						ID:    "b_col2",
						T:     attndoc.BlockColumn,
						Attrs: map[string]json.RawMessage{"w": mustRawAttr(t, 40)},
						Kids: []attndoc.Block{
							{ID: "b_right", T: attndoc.BlockParagraph, C: []attndoc.Run{{Text: "Right column removed"}}},
						},
					},
				},
			},
			{
				ID: "b_tbl",
				T:  attndoc.BlockTable,
				Attrs: map[string]json.RawMessage{
					"col_order": mustRawAttr(t, []string{"c1", "c2"}),
					"cols": mustRawAttr(t, map[string]any{
						"c1": map[string]any{"w": 30, "align": "left", "bg": "blue"},
						"c2": map[string]any{"w": 70, "align": "right"},
					}),
				},
				Kids: []attndoc.Block{
					{
						ID:    "b_r0",
						T:     attndoc.BlockTableRow,
						Attrs: map[string]json.RawMessage{"header": mustRawAttr(t, true)},
						Kids: []attndoc.Block{
							{ID: "b_c00", T: attndoc.BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawAttr(t, "c1")}, C: []attndoc.Run{{Text: "Service"}}},
							{ID: "b_c01", T: attndoc.BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawAttr(t, "c2")}, C: []attndoc.Run{{Text: "Owner"}}},
						},
					},
					{
						ID: "b_r1",
						T:  attndoc.BlockTableRow,
						Kids: []attndoc.Block{
							{ID: "b_c10", T: attndoc.BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawAttr(t, "c1")}, C: []attndoc.Run{{Text: "Gateway"}}},
							{ID: "b_c11", T: attndoc.BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawAttr(t, "c2")}, C: []attndoc.Run{{Text: "Alice"}}},
						},
					},
					{
						ID: "b_r2",
						T:  attndoc.BlockTableRow,
						Kids: []attndoc.Block{
							{ID: "b_c20", T: attndoc.BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawAttr(t, "c1")}, C: []attndoc.Run{{Text: "Legacy"}}},
							{ID: "b_c21", T: attndoc.BlockTableCell, Attrs: map[string]json.RawMessage{"col": mustRawAttr(t, "c2")}, C: []attndoc.Run{{Text: "Ghost"}}},
						},
					},
				},
			},
			{
				ID:    "b_tog",
				T:     attndoc.BlockToggle,
				Attrs: map[string]json.RawMessage{"open": mustRawAttr(t, false)},
				C:     []attndoc.Run{{Text: "Extra notes"}},
				Kids: []attndoc.Block{
					{ID: "b_tog_p", T: attndoc.BlockParagraph, C: []attndoc.Run{{Text: "Hidden detail"}}},
				},
			},
		},
	}

	origRaw, err := attndoc.MarshalCanonical(richDoc)
	if err != nil {
		t.Fatal(err)
	}
	specAttn := filepath.Join(root, "notes", "spec.attndoc")
	specMD := filepath.Join(root, "notes", "spec.md")
	fsWriteFile(t, specAttn, origRaw)

	compactPrefix := `{"v":1,"blocks":[`
	var compactBlocks []string
	for i := range 300 {
		compactBlocks = append(compactBlocks, fmt.Sprintf(`{"id":"b_%03d","t":"p","c":["x"]}`, i))
	}
	padNeeded := fsdoc.MaxFileSize - len(compactPrefix) - len(strings.Join(compactBlocks, ",")) - len(`,{"id":"b_pad","t":"p","c":[""]}]}`)
	compactHuge := compactPrefix + strings.Join(compactBlocks, ",") + `,{"id":"b_pad","t":"p","c":["` + strings.Repeat("a", padNeeded) + `"]}]}`
	if len(compactHuge) != fsdoc.MaxFileSize {
		t.Fatalf("compactHuge len = %d, want %d", len(compactHuge), fsdoc.MaxFileSize)
	}
	hugeAttn := filepath.Join(root, "notes", "huge.attndoc")
	hugeMD := filepath.Join(root, "notes", "huge.md")
	fsWriteFile(t, hugeAttn, []byte(compactHuge))

	hugeRes := requestDocConvert(app, "conv-huge", "notes/huge.attndoc", "", protocol.DocConvertTargetMarkdown)
	if hugeRes.Success {
		t.Fatalf("expected oversized LRU write failure to abort conversion, got %+v", hugeRes)
	}
	if _, err := os.Stat(hugeAttn); err != nil {
		t.Fatalf("source .attndoc should remain untouched after LRU write failure: %v", err)
	}
	if _, err := os.Stat(hugeMD); !os.IsNotExist(err) {
		t.Fatalf("target .md should not exist after LRU write failure")
	}

	exportedRes := testworld.Request(app, protocol.DocExportMarkdownMessage{
		Cmd:       protocol.CmdDocExportMarkdown,
		RequestID: "exp-1",
		Path:      "notes/spec.attndoc",
	}, protocol.EventDocExportMarkdownResult, func(m protocol.DocExportMarkdownResultMessage) bool {
		return m.RequestID == "exp-1"
	})
	if !exportedRes.Success || !strings.Contains(protocol.Deref(exportedRes.Markdown), "# Architecture") || strings.Contains(protocol.Deref(exportedRes.Markdown), "<!--") {
		t.Fatalf("doc_export_markdown = %+v", exportedRes)
	}
	if _, err := os.Stat(specAttn); err != nil {
		t.Fatalf("doc_export_markdown should leave .attndoc untouched: %v", err)
	}

	openBeforeConv := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-before-conv"),
		Path:      "notes/spec.attndoc",
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-before-conv"
	})
	if !openBeforeConv.Success {
		t.Fatalf("open before convert = %+v", openBeforeConv)
	}
	convMark := app.EventCount()

	toMD := requestDocConvert(app, "conv-md-1", "notes/spec.attndoc", "", protocol.DocConvertTargetMarkdown)
	if !toMD.Success || protocol.Deref(toMD.Path) != "notes/spec.md" {
		t.Fatalf("convert to markdown = %+v", toMD)
	}
	refusedOnConv := testworld.AwaitSince(app, convMark, protocol.EventDocBlockRefused, func(m protocol.DocBlockRefusedMessage) bool {
		return m.Doc == protocol.Deref(openBeforeConv.Doc)
	})
	if !strings.Contains(refusedOnConv.Error, "converted") {
		t.Fatalf("expected doc_block_refused on convert, got %+v", refusedOnConv)
	}
	if _, err := os.Stat(specAttn); !os.IsNotExist(err) {
		t.Fatalf("old spec.attndoc still exists after convert")
	}
	exportedBytes, err := os.ReadFile(specMD)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(exportedBytes), "<!--") || strings.Contains(string(exportedBytes), "b_tbl") {
		t.Fatalf("exported markdown contains vendor comments or block IDs:\n%s", string(exportedBytes))
	}

	toAttn := requestDocConvert(app, "conv-attn-1", "notes/spec.md", "", protocol.DocConvertTargetAttndoc)
	if !toAttn.Success || protocol.Deref(toAttn.Path) != "notes/spec.attndoc" || !protocol.Deref(toAttn.RestoredFromLru) {
		t.Fatalf("round-trip restore = %+v", toAttn)
	}
	restoredRaw, err := os.ReadFile(specAttn)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(restoredRaw, origRaw) {
		t.Fatalf("unedited round-trip did not restore layout verbatim:\ngot:\n%s\nwant:\n%s", string(restoredRaw), string(origRaw))
	}

	toMD2 := requestDocConvert(app, "conv-md-2", "notes/spec.attndoc", "", protocol.DocConvertTargetMarkdown)
	if !toMD2.Success {
		t.Fatalf("second convert to markdown = %+v", toMD2)
	}
	renamedMD := filepath.Join(root, "notes", "renamed-spec.md")
	renamedAttn := filepath.Join(root, "notes", "renamed-spec.attndoc")
	if err := os.Rename(specMD, renamedMD); err != nil {
		t.Fatal(err)
	}
	toAttnRenamed := requestDocConvert(app, "conv-attn-rename", "notes/renamed-spec.md", "", protocol.DocConvertTargetAttndoc)
	if !toAttnRenamed.Success || !protocol.Deref(toAttnRenamed.RestoredFromLru) {
		t.Fatalf("rename hash-fallback restore = %+v", toAttnRenamed)
	}
	renamedRaw, err := os.ReadFile(renamedAttn)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(renamedRaw, origRaw) {
		t.Fatalf("rename fallback did not preserve layout verbatim")
	}

	toMD3 := requestDocConvert(app, "conv-md-3", "notes/renamed-spec.attndoc", "", protocol.DocConvertTargetMarkdown)
	if !toMD3.Success {
		t.Fatalf("third convert to markdown = %+v", toMD3)
	}
	editedMD := string(exportedBytes)
	editedMD = strings.Replace(editedMD, "Right column removed\n\n", "", 1)
	editedMD = strings.Replace(editedMD, "| Legacy | Ghost |\n", "", 1)
	editedMD = strings.Replace(editedMD, "| Gateway | Alice |", "| Gateway | Bob |", 1)
	editedMD += "\nAdded after export\n"
	if err := os.WriteFile(renamedMD, []byte(editedMD), 0o644); err != nil {
		t.Fatal(err)
	}

	toAttnEdited := requestDocConvert(app, "conv-attn-edited", "notes/renamed-spec.md", "", protocol.DocConvertTargetAttndoc)
	if !toAttnEdited.Success || !protocol.Deref(toAttnEdited.RestoredFromLru) {
		t.Fatalf("edited restore = %+v", toAttnEdited)
	}
	editedAttnBytes, err := os.ReadFile(renamedAttn)
	if err != nil {
		t.Fatal(err)
	}
	editedDoc, err := attndoc.ParseStrict(editedAttnBytes)
	if err != nil {
		t.Fatalf("ParseStrict edited restored doc: %v", err)
	}
	plain := attndoc.PlainText(editedDoc)
	if strings.Contains(plain, "Right column removed") || strings.Contains(plain, "Legacy") || strings.Contains(plain, "Ghost") {
		t.Fatalf("deleted markdown text was resurrected:\n%s", plain)
	}
	if !strings.Contains(plain, "Bob") || strings.Contains(plain, "Alice") || !strings.Contains(plain, "Added after export") {
		t.Fatalf("markdown edits did not win:\n%s", plain)
	}
	if editedDoc.Page == nil || editedDoc.Page.Width != "wide" {
		t.Fatalf("page width not restored after edit: %+v", editedDoc.Page)
	}

	work := createProfile(app, "Work")
	workApp := w.AppOn(work.ID)
	workRoot := filepath.Join(w.Dir, "work-notebook")
	if saved := notebookSetting(workApp, "notebook.root", workRoot); !protocol.Deref(saved.Success) {
		t.Fatalf("set work notebook root: %+v", saved)
	}
	notebookEffectiveRoot(workApp, workRoot)
	fsWriteFile(t, filepath.Join(workRoot, "notes", "spec.md"), exportedBytes)

	workConv := requestDocConvert(workApp, "conv-work", "notes/spec.md", "", protocol.DocConvertTargetAttndoc)
	if !workConv.Success {
		t.Fatalf("work profile convert = %+v", workConv)
	}
	if protocol.Deref(workConv.RestoredFromLru) {
		t.Fatalf("LRU entry leaked across profiles: %+v", workConv)
	}
	workDocBytes, err := os.ReadFile(filepath.Join(workRoot, "notes", "spec.attndoc"))
	if err != nil {
		t.Fatal(err)
	}
	workDoc, err := attndoc.ParseStrict(workDocBytes)
	if err != nil {
		t.Fatal(err)
	}
	if workDoc.Page != nil {
		t.Fatalf("work profile doc inherited default profile page layout: %+v", workDoc.Page)
	}
}

func TestAttnDocLinkedCopyZeroEditPartialEditChainedDriftAndMissingSlices(t *testing.T) {
	w := newFsWorld(t)
	app := pickerApp(w)
	nbRoot := fsNotebookRoot(t, w)

	repoDir := fsDir(t, "team-repo")
	repoFile := filepath.Join(repoDir, "docs", "architecture.md")
	origMD := "System Architecture\n===================\n\n" +
		"See [API guide](./api.md) and [external][ext].\n\n" +
		"![System diagram](./diagram.png)\n\n" +
		"First editable paragraph.\n\n" +
		"Second editable paragraph stays *italic*.\n\n" +
		"[ext]: https://example.com/ext\n"
	fsWriteFile(t, repoFile, []byte(origMD))

	copied := requestDocCopyToNotebook(app, "copy-1", repoFile, "", "")
	if !copied.Success {
		t.Fatalf("doc_copy_to_notebook failed: %s (%+v)", protocol.Deref(copied.Error), copied)
	}
	nbRel := protocol.Deref(copied.NotebookPath)
	if nbRel == "" || !attndoc.IsAttnDocPath(nbRel) {
		t.Fatalf("unexpected notebook_path %q", nbRel)
	}

	repoAfterCopy, err := os.ReadFile(repoFile)
	if err != nil || string(repoAfterCopy) != origMD {
		t.Fatalf("repo file modified during copy-to-notebook: err=%v", err)
	}

	nbBytes, err := os.ReadFile(filepath.Join(nbRoot, filepath.FromSlash(nbRel)))
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(nbBytes), repoDir) || strings.Contains(string(nbBytes), "team-repo") {
		t.Fatalf("local machine path leaked into synced .attndoc:\n%s", string(nbBytes))
	}
	if !strings.Contains(string(nbBytes), "./api.md") || !strings.Contains(string(nbBytes), "./diagram.png") {
		t.Fatalf("relative links/images should stay relative in .attndoc:\n%s", string(nbBytes))
	}

	snap := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-linked"),
		Path:      nbRel,
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-linked"
	})
	if !snap.Success || protocol.Deref(snap.LinkedSourcePath) != repoFile {
		t.Fatalf("open linked snapshot = %+v, want linked_source_path=%s", snap, repoFile)
	}

	zeroEdit := requestDocCopyBack(app, "cb-zero", nbRel, false)
	if !zeroEdit.Success {
		t.Fatalf("zero-edit copy-back = %+v", zeroEdit)
	}
	repoAfterZero, err := os.ReadFile(repoFile)
	if err != nil || string(repoAfterZero) != origMD {
		t.Fatalf("zero-edit copy-back not whole-file byte-identical:\ngot:\n%q\nwant:\n%q", string(repoAfterZero), origMD)
	}

	parsedDoc, err := attndoc.ParseStrict([]byte(protocol.Deref(snap.DocJson)))
	if err != nil {
		t.Fatal(err)
	}
	firstEditID := parsedDoc.Blocks[3].ID
	secondEditID := parsedDoc.Blocks[4].ID
	docID := protocol.Deref(snap.Doc)
	clientID := protocol.Deref(snap.Client)
	rev := protocol.Deref(snap.Rev)

	app.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     docID,
		Client:  clientID,
		OpID:    "op-edit-1",
		BaseRev: rev,
		OpsJson: fmt.Sprintf(`[{"op":"splice","block_id":%q,"at":24,"ins":" v2"}]`, firstEditID),
	})
	ev1 := testworld.Await(app, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.OpID == "op-edit-1"
	})

	cb1 := requestDocCopyBack(app, "cb-edit-1", nbRel, false)
	if !cb1.Success {
		t.Fatalf("first partial copy-back = %+v", cb1)
	}
	afterCB1, err := os.ReadFile(repoFile)
	if err != nil {
		t.Fatal(err)
	}
	wantCB1 := strings.Replace(origMD, "First editable paragraph.", "First editable paragraph v2.", 1)
	if string(afterCB1) != wantCB1 {
		t.Fatalf("first partial copy-back mismatch:\ngot:\n%s\nwant:\n%s", string(afterCB1), wantCB1)
	}

	app.Send(protocol.DocBlockOpMessage{
		Cmd:     protocol.CmdDocBlockOp,
		Doc:     docID,
		Client:  clientID,
		OpID:    "op-edit-2",
		BaseRev: ev1.Rev,
		OpsJson: fmt.Sprintf(`[{"op":"splice","block_id":%q,"at":0,"ins":"Updated: "}]`, secondEditID),
	})
	_ = testworld.Await(app, protocol.EventDocBlockOps, func(m protocol.DocBlockOpsMessage) bool {
		return m.Doc == docID && m.OpID == "op-edit-2"
	})

	cb2 := requestDocCopyBack(app, "cb-edit-2", nbRel, false)
	if !cb2.Success {
		t.Fatalf("second chained copy-back failed: %+v", cb2)
	}
	afterCB2, err := os.ReadFile(repoFile)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(afterCB2), "System Architecture\n===================") ||
		!strings.Contains(string(afterCB2), "Updated: Second editable paragraph") ||
		!strings.Contains(string(afterCB2), "[ext]: https://example.com/ext") {
		t.Fatalf("second chained copy-back lost untouched formatting or edit:\n%s", string(afterCB2))
	}

	drifted := string(afterCB2) + "\nExternal teammate change.\n"
	if err := os.WriteFile(repoFile, []byte(drifted), 0o644); err != nil {
		t.Fatal(err)
	}
	cbDrift := requestDocCopyBack(app, "cb-drift", nbRel, false)
	if cbDrift.Success || !protocol.Deref(cbDrift.Conflict) || !strings.Contains(protocol.Deref(cbDrift.Diff), "External teammate change.") {
		t.Fatalf("expected drift refusal with diff, got %+v", cbDrift)
	}
	stillDrifted, err := os.ReadFile(repoFile)
	if err != nil || string(stillDrifted) != drifted {
		t.Fatalf("drifted repo file was overwritten")
	}

	work := createProfile(app, "Work")
	workApp := pickerAppOn(w, work.ID)
	workRoot := filepath.Join(w.Dir, "work-notebook")
	if saved := notebookSetting(workApp, "notebook.root", workRoot); !protocol.Deref(saved.Success) {
		t.Fatalf("set work notebook root: %+v", saved)
	}
	notebookEffectiveRoot(workApp, workRoot)
	fsWriteFile(t, filepath.Join(workRoot, filepath.FromSlash(nbRel)), nbBytes)
	workSnap := testworld.Request(workApp, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-work-linked"),
		Path:      nbRel,
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-work-linked"
	})
	if !workSnap.Success || protocol.Deref(workSnap.LinkedSourcePath) != "" {
		t.Fatalf("cross-profile linked_source_path leaked: %+v", workSnap)
	}
	workCB := requestDocCopyBack(workApp, "cb-work-isolated", nbRel, false)
	if workCB.Success {
		t.Fatalf("cross-profile doc_copy_back should fail, got %+v", workCB)
	}

	w.stop()
	db, err := sql.Open("sqlite3", filepath.Join(w.Dir, "attn.db"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`UPDATE attndoc_linked_copies SET slices_json = '[]', base_sha256 = ? WHERE notebook_path = ?`, attndoc.StampBytes([]byte(drifted)), nbRel); err != nil {
		db.Close()
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	w.start()
	w.closeWatchWindows()
	app = pickerApp(w)

	cbNeedConfirm := requestDocCopyBack(app, "cb-missing-slices", nbRel, false)
	if cbNeedConfirm.Success || !protocol.Deref(cbNeedConfirm.NeedsConfirmation) || protocol.Deref(cbNeedConfirm.Diff) == "" {
		t.Fatalf("expected missing-slices confirmation + diff, got %+v", cbNeedConfirm)
	}
	stillUnchanged, err := os.ReadFile(repoFile)
	if err != nil || string(stillUnchanged) != drifted {
		t.Fatalf("repo file modified before full-export confirmation")
	}

	cbConfirmed := requestDocCopyBack(app, "cb-confirm", nbRel, true)
	if !cbConfirmed.Success {
		t.Fatalf("confirmed full-export copy-back failed: %+v", cbConfirmed)
	}
	finalRepo, err := os.ReadFile(repoFile)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(finalRepo), "# System Architecture") || strings.Contains(string(finalRepo), "External teammate change.") {
		t.Fatalf("confirmed full-export did not write clean GFM:\n%s", string(finalRepo))
	}
}

func TestAttnDocSyncConflictTwoWayMerge(t *testing.T) {
	w := newFsWorld(t)
	app := pickerApp(w)
	root := fsNotebookRoot(t, w)

	primaryDoc := attndoc.Doc{
		V: attndoc.SchemaVersion,
		Blocks: []attndoc.Block{
			{ID: "b_h1", T: attndoc.BlockHeading1, C: []attndoc.Run{{Text: "Sync Note"}}},
			{ID: "b_p_only", T: attndoc.BlockParagraph, C: []attndoc.Run{{Text: "Primary-only block"}}},
			{ID: "b_shared", T: attndoc.BlockParagraph, C: []attndoc.Run{{Text: "Edited on desktop"}}},
			{
				ID: "b_ul",
				T:  attndoc.BlockBullet,
				Kids: []attndoc.Block{
					{ID: "b_li1", T: attndoc.BlockListItem, C: []attndoc.Run{{Text: "Shared bullet"}}},
					{ID: "b_li_p", T: attndoc.BlockListItem, C: []attndoc.Run{{Text: "Desktop bullet"}}},
				},
			},
		},
	}
	conflictDoc := attndoc.Doc{
		V: attndoc.SchemaVersion,
		Blocks: []attndoc.Block{
			{ID: "b_h1", T: attndoc.BlockHeading1, C: []attndoc.Run{{Text: "Sync Note"}}},
			{ID: "b_c_only", T: attndoc.BlockParagraph, C: []attndoc.Run{{Text: "Outpost-only block"}}},
			{ID: "b_shared", T: attndoc.BlockParagraph, C: []attndoc.Run{{Text: "Edited on outpost"}}},
			{
				ID: "b_ul",
				T:  attndoc.BlockBullet,
				Kids: []attndoc.Block{
					{ID: "b_li1", T: attndoc.BlockListItem, C: []attndoc.Run{{Text: "Shared bullet"}}},
					{ID: "b_li_c", T: attndoc.BlockListItem, C: []attndoc.Run{{Text: "Outpost bullet"}}},
				},
			},
		},
	}

	primaryRaw, err := attndoc.MarshalCanonical(primaryDoc)
	if err != nil {
		t.Fatal(err)
	}
	conflictRaw, err := attndoc.MarshalCanonical(conflictDoc)
	if err != nil {
		t.Fatal(err)
	}

	origPath := filepath.Join(root, "notes", "shared.attndoc")
	conflictPath := filepath.Join(root, "notes", "shared.sync-conflict-20261219-050000-ABCDEFG.attndoc")
	fsWriteFile(t, origPath, primaryRaw)

	_ = fsAskList(app, "", "")
	if watched := testworld.Request(app, protocol.FsWatchMessage{
		Cmd:       protocol.CmdFsWatch,
		RequestID: protocol.Ptr("watch-nb"),
	}, protocol.EventFsWatchResult, func(m protocol.FsWatchResultMessage) bool {
		return m.RequestID == "watch-nb"
	}); !watched.Success {
		t.Fatalf("fs_watch notebook failed: %+v", watched)
	}

	openBeforeMerge := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-before-merge"),
		Path:      "notes/shared.attndoc",
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-before-merge"
	})
	if !openBeforeMerge.Success {
		t.Fatalf("open before merge = %+v", openBeforeMerge)
	}

	mark := app.EventCount()
	fsWriteFile(t, conflictPath, conflictRaw)

	_ = testworld.AwaitSince(app, mark, protocol.EventNotificationsUpdated, func(m protocol.NotificationsUpdatedMessage) bool {
		return m.UnreadCount > 0
	})
	_ = testworld.AwaitSince(app, mark, protocol.EventDocBlockRefused, func(m protocol.DocBlockRefusedMessage) bool {
		return m.Doc == protocol.Deref(openBeforeMerge.Doc)
	})

	if _, err := os.Stat(conflictPath); !os.IsNotExist(err) {
		t.Fatalf("conflict copy should be removed after auto-merge, stat err=%v", err)
	}
	mergedRaw, err := os.ReadFile(origPath)
	if err != nil {
		t.Fatal(err)
	}
	mergedDoc, err := attndoc.ParseStrict(mergedRaw)
	if err != nil {
		t.Fatalf("merged doc failed ParseStrict: %v\n%s", err, string(mergedRaw))
	}
	if !attndoc.HasSyncConflict(mergedDoc) {
		t.Fatalf("merged doc missing sync_conflict flag:\n%s", string(mergedRaw))
	}

	plain := attndoc.PlainText(mergedDoc)
	for _, want := range []string{
		"Sync Note",
		"Primary-only block",
		"Outpost-only block",
		"Edited on desktop",
		"Edited on outpost",
		"Shared bullet",
		"Desktop bullet",
		"Outpost bullet",
	} {
		if !strings.Contains(plain, want) {
			t.Fatalf("auto-merge dropped %q:\n%s", want, plain)
		}
	}

	snap := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-merged"),
		Path:      "notes/shared.attndoc",
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-merged"
	})
	if !snap.Success || !protocol.Deref(snap.SyncConflict) {
		t.Fatalf("reopened merged doc should flag sync_conflict=true: %+v", snap)
	}

	notifs := testworld.Request(app, protocol.NotificationListMessage{
		Cmd:       protocol.CmdNotificationList,
		RequestID: protocol.Ptr("list-notifs"),
	}, protocol.EventNotificationListResult, func(m protocol.NotificationListResultMessage) bool {
		return m.RequestID == "list-notifs"
	})
	foundConflictNotif := false
	for _, n := range notifs.Notifications {
		if n.Kind == "notebook_sync_conflict" && n.SourceID == "notes/shared.attndoc" {
			foundConflictNotif = true
			break
		}
	}
	if !foundConflictNotif {
		t.Fatalf("expected notebook_sync_conflict notification for notes/shared.attndoc, got %+v", notifs.Notifications)
	}

	cleanPrimary := attndoc.Doc{
		V: attndoc.SchemaVersion,
		Blocks: []attndoc.Block{
			{ID: "b_h1", T: attndoc.BlockHeading1, C: []attndoc.Run{{Text: "Clean Note"}}},
			{ID: "b_p1", T: attndoc.BlockParagraph, C: []attndoc.Run{{Text: "Desktop block"}}},
		},
	}
	cleanConflict := attndoc.Doc{
		V: attndoc.SchemaVersion,
		Blocks: []attndoc.Block{
			{ID: "b_h1", T: attndoc.BlockHeading1, C: []attndoc.Run{{Text: "Clean Note"}}},
			{ID: "b_c1", T: attndoc.BlockParagraph, C: []attndoc.Run{{Text: "Outpost block"}}},
		},
	}
	cleanOrigRaw, _ := attndoc.MarshalCanonical(cleanPrimary)
	cleanConfRaw, _ := attndoc.MarshalCanonical(cleanConflict)
	cleanOrigPath := filepath.Join(root, "notes", "clean.attndoc")
	cleanConfRel := "notes/clean.sync-conflict-20261219-051000-ABCDEFG.attndoc"
	cleanConfPath := filepath.Join(root, filepath.FromSlash(cleanConfRel))
	if saved := fsAskWrite(app, "", "notes/clean.attndoc", string(cleanOrigRaw), ""); !saved.Success {
		t.Fatalf("write notes/clean.attndoc: %+v", saved)
	}
	cleanMark := app.EventCount()
	fsWriteFile(t, cleanConfPath, cleanConfRaw)
	_ = testworld.AwaitSince(app, cleanMark, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		hasOrig, hasConf := false, false
		for _, p := range m.Paths {
			if p == "notes/clean.attndoc" {
				hasOrig = true
			}
			if p == cleanConfRel {
				hasConf = true
			}
		}
		return hasOrig && hasConf
	})
	if _, err := os.Stat(cleanConfPath); !os.IsNotExist(err) {
		t.Fatalf("clean conflict copy should be removed after merge")
	}
	cleanMergedBytes, err := os.ReadFile(cleanOrigPath)
	if err != nil {
		t.Fatal(err)
	}
	cleanMergedDoc, err := attndoc.ParseStrict(cleanMergedBytes)
	if err != nil {
		t.Fatal(err)
	}
	if attndoc.HasSyncConflict(cleanMergedDoc) {
		t.Fatalf("clean disjoint merge should not flag sync_conflict")
	}
	cleanPlain := attndoc.PlainText(cleanMergedDoc)
	if !strings.Contains(cleanPlain, "Desktop block") || !strings.Contains(cleanPlain, "Outpost block") {
		t.Fatalf("clean disjoint merge dropped content:\n%s", cleanPlain)
	}
	notifsAfterClean := testworld.Request(app, protocol.NotificationListMessage{
		Cmd:       protocol.CmdNotificationList,
		RequestID: protocol.Ptr("list-notifs-clean"),
	}, protocol.EventNotificationListResult, func(m protocol.NotificationListResultMessage) bool {
		return m.RequestID == "list-notifs-clean"
	})
	for _, n := range notifsAfterClean.Notifications {
		if n.Kind == "notebook_sync_conflict" && n.SourceID == "notes/clean.attndoc" {
			t.Fatalf("clean 0-conflict merge should not emit a conflict notification: %+v", n)
		}
	}
}
