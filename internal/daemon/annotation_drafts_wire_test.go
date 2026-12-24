package daemon_test

import (
	"reflect"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestMarkdownAnnotationDraftsKeepEveryFieldAndRefuseADraftWithoutADocument(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	nowhere := fileAnnotatedDocument("   ")
	nowhere.uri = "attn://file/workspace-notes"

	requestID := uuid.NewString()
	if got := testworld.Request(app, protocol.MarkdownAnnotationsGetMessage{
		Cmd: protocol.CmdMarkdownAnnotationsGet, RequestID: requestID, DocumentUri: nowhere.uri, SourceKind: "file", Path: nowhere.path,
	}, protocol.EventMarkdownAnnotationsGetResult, func(r protocol.MarkdownAnnotationsGetResultMessage) bool { return r.RequestID == requestID }); got.Success || got.Error == nil {
		t.Errorf("get without a document = %+v, want an error result", got)
	}
	if got := saveDocumentAnnotations(app, nowhere, nil); got.Success || got.Error == nil {
		t.Errorf("save without a document = %+v, want an error result", got)
	}

	plan := fileAnnotatedDocument("/notes/plan.md")
	if got := getDocumentAnnotations(app, plan); !got.Success || len(got.Annotations) != 0 || got.Generation != 0 {
		t.Fatalf("a never-annotated file = %+v, want an empty draft at generation 0", got)
	}
	marks := []protocol.MarkdownAnnotation{
		{ID: "a1", Type: "comment", Text: protocol.Ptr("tighten this"), CreatedAt: 1752494400000, Anchor: &protocol.MarkdownAnnotationAnchor{
			BlockID: "b-3", StartLine: 10, EndLine: 12, Exact: "the exact text", Prefix: "pre", Suffix: "post", Start: 4, End: 18, ContentHash: "abc123",
		}},
		{ID: "a2", Type: "comment", QuickLabelID: protocol.Ptr("verify-this"), QuickLabelTip: protocol.Ptr("Verify by reading the code."), CreatedAt: 1752494401000},
		{ID: "a3", Type: "global", Text: protocol.Ptr("overall: solid"), CreatedAt: 1752494402000},
	}
	padded := plan
	padded.path = protocol.Ptr("  /notes/plan.md  ")
	saved := saveDocumentAnnotations(app, padded, marks)
	if !saved.Success || !reflect.DeepEqual(saved.Annotations, marks) || protocol.Deref(saved.Path) != "/notes/plan.md" || saved.Generation != 1 {
		t.Fatalf("save = %+v, want success on the trimmed path at generation 1", saved)
	}
	if got := getDocumentAnnotations(app, plan); !reflect.DeepEqual(got.Annotations, marks) || got.Generation != 1 {
		t.Errorf("draft = %+v, want every saved field back at generation 1", got)
	}
}

func TestSessionAnnotationsSurviveARestartWithTheirSessionAndGoWhenItIsPruned(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	talked := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := w.Launched(talked)
	app.TypeLine(talked, "add a discount field to checkout")
	agent.Prompted()
	agent.Reply("Before or after tax? <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, talked, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	untouched := w.Spawn(app, fakeagent.Claude, w.Path("blog"))
	w.Launched(untouched)
	marks := []protocol.SessionAnnotation{
		{ID: "a1", MessageKey: "msg-old", End: 15, Quote: "an earlier turn", QuickLabelID: protocol.Ptr("consider-alternatives")},
		{ID: "a2", MessageKey: "msg-new", End: 15, Quote: "the newest turn", QuickLabelID: protocol.Ptr("consider-alternatives")},
	}
	written := annotationsDraft(talked, 1, marks, "Split this into two PRs.")
	for _, draft := range []protocol.Draft{written, annotationsDraft(untouched, 1, marks, "Never read again.")} {
		if saved := keepDraft(app, draft); !saved.Success {
			t.Fatalf("saving %+v = %+v", draft, saved)
		}
	}

	w.restart()
	if drafts := w.App().Initial.Drafts; !reflect.DeepEqual(drafts, []protocol.Draft{written}) {
		t.Fatalf("after a restart that pruned %s the app reads %+v, want only %+v", untouched, drafts, written)
	}
}
