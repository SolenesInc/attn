package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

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

func TestAttnDocOneWayImportAndExport(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	root := fsNotebookRoot(t, w)

	nonCanonicalMD := "---\ntitle: Weekly plan\ntags: [a, b]\n---\nSetext Title\n============\n\n# Tight heading\nbody right under the heading\n\n* item one\n  wrapped line\n\nno final newline"
	mdPath := filepath.Join(root, "notes", "plan.md")
	adPath := filepath.Join(root, "notes", "plan.attndoc")
	fsWriteFile(t, mdPath, []byte(nonCanonicalMD))

	open := liveOpen(t, app, "notes/plan.md")
	open.send("typed", insertAt(len(nonCanonicalMD), " added"))
	open.confirm("typed")

	mark := app.EventCount()
	toAttn := requestDocConvert(app, "imp-1", "notes/plan.md", "", protocol.DocConvertTargetAttndoc)
	if !toAttn.Success || protocol.Deref(toAttn.Path) != "notes/plan.attndoc" {
		t.Fatalf("one-way import of non-canonical markdown failed: %+v", toAttn)
	}
	testworld.AwaitSince(app, mark, protocol.EventLiveDocRefused, func(m protocol.LiveDocRefusedMessage) bool { return m.Doc == open.doc })
	if _, err := os.Stat(mdPath); !os.IsNotExist(err) {
		t.Fatalf("old plan.md still exists after convert")
	}
	rawDoc, err := os.ReadFile(adPath)
	if err != nil {
		t.Fatal(err)
	}
	importedDoc, err := attndoc.ParseStrict(rawDoc)
	if err != nil {
		t.Fatalf("ParseStrict imported doc: %v", err)
	}
	plain := attndoc.PlainText(importedDoc)
	for _, want := range []string{"Setext Title", "Tight heading", "body right under the heading", "item one", "no final newline added"} {
		if !strings.Contains(plain, want) {
			t.Fatalf("imported doc missing %q:\n%s", want, plain)
		}
	}

	exportedRes := testworld.Request(app, protocol.DocExportMarkdownMessage{
		Cmd:       protocol.CmdDocExportMarkdown,
		RequestID: "exp-1",
		Path:      "notes/plan.attndoc",
	}, protocol.EventDocExportMarkdownResult, func(m protocol.DocExportMarkdownResultMessage) bool {
		return m.RequestID == "exp-1"
	})
	if !exportedRes.Success || !strings.Contains(protocol.Deref(exportedRes.Markdown), "# Setext Title") || strings.Contains(protocol.Deref(exportedRes.Markdown), "<!--") {
		t.Fatalf("doc_export_markdown = %+v", exportedRes)
	}
	if _, err := os.Stat(adPath); err != nil {
		t.Fatalf("doc_export_markdown should leave .attndoc untouched: %v", err)
	}

	openBeforeConv := testworld.Request(app, protocol.DocBlockOpenMessage{
		Cmd:       protocol.CmdDocBlockOpen,
		RequestID: protocol.Ptr("open-before-conv"),
		Path:      "notes/plan.attndoc",
	}, protocol.EventDocBlockSnapshot, func(m protocol.DocBlockSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == "open-before-conv"
	})
	if !openBeforeConv.Success {
		t.Fatalf("open before convert = %+v", openBeforeConv)
	}
	convMark := app.EventCount()

	toMD := requestDocConvert(app, "conv-md-1", "notes/plan.attndoc", "", protocol.DocConvertTargetMarkdown)
	if !toMD.Success || protocol.Deref(toMD.Path) != "notes/plan.md" {
		t.Fatalf("convert to markdown = %+v", toMD)
	}
	refusedOnConv := testworld.AwaitSince(app, convMark, protocol.EventDocBlockRefused, func(m protocol.DocBlockRefusedMessage) bool {
		return m.Doc == protocol.Deref(openBeforeConv.Doc)
	})
	if !strings.Contains(refusedOnConv.Error, "converted") {
		t.Fatalf("expected doc_block_refused on convert, got %+v", refusedOnConv)
	}
	if _, err := os.Stat(adPath); !os.IsNotExist(err) {
		t.Fatalf("old plan.attndoc still exists after convert")
	}
	exportedBytes, err := os.ReadFile(mdPath)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(exportedBytes), "title: Weekly plan") || !strings.Contains(string(exportedBytes), "# Setext Title") || strings.Contains(string(exportedBytes), "<!--") {
		t.Fatalf("exported markdown unexpected:\n%s", string(exportedBytes))
	}
}

func TestConvertingANoteWhoseTypingCouldNotBeWrittenKeepsTheTyping(t *testing.T) {
	w, root := liveWorld(t)
	app := w.App()
	full := "kept\n" + strings.Repeat("\n", fsdoc.MaxFileSize-10)
	fsWriteFile(t, filepath.Join(root, "full.md"), []byte(full))
	editor := liveOpen(t, app, "full.md")
	typed := strings.Repeat("b", 60)
	editor.send("typed", insertAt(0, typed))
	editor.confirm("typed")

	res := requestDocConvert(app, "full", "full.md", "", protocol.DocConvertTargetAttndoc)
	if res.Success {
		t.Fatalf("a note whose typing is not in its file converted: %+v", res)
	}
	if got := liveOpen(t, app, "full.md").confirmed.Text; got != typed+full {
		t.Fatalf("after the refused convert the document holds %d bytes, want the %d with the typing", len(got), len(typed+full))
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

func TestAttnDocCopyToNotebookCreatesStandaloneCanonicalCopy(t *testing.T) {
	w := newFsWorld(t)
	app := pickerApp(w)
	nbRoot := fsNotebookRoot(t, w)

	repoDir := fsDir(t, "team-repo")
	repoFile := filepath.Join(repoDir, "docs", "architecture.md")
	origMD := "System Architecture\n===================\n\n" +
		"See [API guide](./api.md) and [external][ext].\n\n" +
		"![System diagram](./diagram.png)\n\n" +
		"First editable paragraph.\n\n" +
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
	doc, err := attndoc.ParseStrict(nbBytes)
	if err != nil {
		t.Fatalf("copied notebook doc failed ParseStrict: %v", err)
	}
	if !strings.Contains(attndoc.PlainText(doc), "System Architecture") || !strings.Contains(attndoc.PlainText(doc), "First editable paragraph.") {
		t.Fatalf("copied doc missing content: %s", attndoc.PlainText(doc))
	}

	dotted := filepath.Join(repoDir, "docs", "İstanbul Trip.md")
	fsWriteFile(t, dotted, []byte("Pack light.\n"))
	if copied := requestDocCopyToNotebook(app, "copy-2", dotted, "", ""); protocol.Deref(copied.NotebookPath) != "imported/istanbul-trip.attndoc" {
		t.Fatalf("copying İstanbul Trip.md landed at %q (%s), want imported/istanbul-trip.attndoc", protocol.Deref(copied.NotebookPath), protocol.Deref(copied.Error))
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

func TestConvertingAFileMovesTheTileThatShowsIt(t *testing.T) {
	w := newWorld(t)
	app, cli := w.TrustedApp(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	root := fsNotebookRoot(t, w)
	for _, place := range []struct{ name, dir string }{{"a note", filepath.Join(root, "notes")}, {"a repository file", t.TempDir()}} {
		t.Run(place.name, func(t *testing.T) {
			markdown, attnDoc := filepath.Join(place.dir, "plan.md"), filepath.Join(place.dir, "plan.attndoc")
			writeMarkdownFile(t, markdown)
			opened := requestOpenMarkdown(app, "s1", markdown)
			if !opened.Success {
				t.Fatalf("opening %s failed: %s", markdown, protocol.Deref(opened.Error))
			}
			tileID := protocol.Deref(opened.TileID)
			for i, step := range []struct {
				from, to string
				target   protocol.DocConvertTarget
			}{
				{markdown, attnDoc, protocol.DocConvertTargetAttndoc},
				{attnDoc, markdown, protocol.DocConvertTargetMarkdown},
				{markdown, attnDoc, protocol.DocConvertTargetAttndoc},
			} {
				mark := app.EventCount()
				converted := requestDocConvert(app, fmt.Sprintf("%s-%d", place.name, i), step.from, "", step.target)
				if !converted.Success {
					t.Fatalf("converting %s failed: %s", step.from, protocol.Deref(converted.Error))
				}
				if got := desktopTree(t, currentDesktop(t, w)).tiles()[tileID].TileParams; got != step.to {
					t.Fatalf("after converting %s its tile shows %s, want %s", step.from, got, step.to)
				}
				if got := protocol.Deref(converted.Path); got != step.to {
					t.Fatalf("converting %s by its absolute path answered %s, want %s", step.from, got, step.to)
				}
				shown := testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(e protocol.WebSocketEvent) bool {
					return protocol.Deref(e.TileID) == tileID && protocol.Deref(e.Path) == step.to
				})
				if shown.Error != nil || protocol.Deref(shown.Content) == "" {
					t.Fatalf("after converting %s its tile got content %q with error %q", step.from, protocol.Deref(shown.Content), protocol.Deref(shown.Error))
				}
			}

			writeMarkdownFile(t, markdown)
			again := requestOpenMarkdown(app, "s1", markdown)
			if !again.Success || protocol.Deref(again.TileID) == tileID {
				t.Fatalf("opening a new file under the converted file's old name = %+v (%s), want a tile of its own", again, protocol.Deref(again.Error))
			}
		})
	}
}
