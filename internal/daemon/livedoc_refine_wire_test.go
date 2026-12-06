package daemon_test

import (
	"fmt"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const refineNote = "# Queue\n\nIn order to do that, it really needs to know which agents are waiting.\n\nThe queue moves you on.\n"

func refineWorld(t *testing.T, headlessTasks string) (*world, *liveEditor) {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	t.Setenv("ATTN_HEADLESS_TASKS", headlessTasks)
	root := fsNotebookRoot(t, w)
	app := w.App()
	setSetting(t, app, "model_calls.agent", "claude")
	fsWriteFile(t, filepath.Join(root, "queue.md"), []byte(refineNote))
	return w, liveOpen(t, app, "queue.md")
}

// refine asks for action on the first occurrence of passage, as the app does once the daemon holds
// all the user typed.
func (e *liveEditor) refine(id string, action protocol.LiveDocRefineAction, passage string) {
	e.t.Helper()
	start := strings.Index(e.confirmed.Text, passage)
	if start < 0 {
		e.t.Fatalf("no %q in %q", passage, e.confirmed.Text)
	}
	e.p.Send(protocol.LiveDocRefineMessage{Cmd: protocol.CmdLiveDocRefine, Doc: e.doc, Client: e.client, Suggestion: id, Base: e.rev, Start: start, End: start + len(passage), Action: action})
}

func (e *liveEditor) act(id string, act protocol.LiveDocSuggestionAct, alternative int) {
	e.p.Send(protocol.LiveDocSuggestionMessage{Cmd: protocol.CmdLiveDocSuggestion, Doc: e.doc, Client: e.client, Suggestion: id, Act: act, Alternative: protocol.Ptr(alternative)})
}

// suggestion follows the document until suggestion id is in state, and answers it.
func (e *liveEditor) suggestion(id string, state livedoc.SuggestionState) livedoc.Suggestion {
	e.t.Helper()
	for {
		if s, ok := e.confirmed.Suggestion(id); ok && s.State == state {
			return s
		}
		e.next()
	}
}

func (e *liveEditor) refused(id string) string {
	e.t.Helper()
	return testworld.Await(e.p, protocol.EventLiveDocRefused, func(m protocol.LiveDocRefusedMessage) bool {
		return m.Doc == e.doc && m.Client == e.client && protocol.Deref(m.Suggestion) == id
	}).Error
}

func TestARefinementIsPendingThenReadyAndAcceptingItIsAReviewedEditByTheRefinement(t *testing.T) {
	w, editor := refineWorld(t, "on")
	passage := "In order to do that, it really needs to know which agents are waiting."

	editor.refine("s1", protocol.LiveDocRefineActionTighten, passage)
	pending := editor.suggestion("s1", livedoc.SuggestionPending)
	if pending.Asked != passage || pending.Author.Kind != livedoc.AuthorRefine {
		t.Fatalf("the pending suggestion asked %q by %+v, want the passage by the refinement", pending.Asked, pending.Author)
	}
	task := w.HeadlessTask()
	for _, want := range []string{passage, "Tighten the passage", "# Queue", "The queue moves you on."} {
		if !strings.Contains(task.Prompt, want) {
			t.Errorf("the model was not given %q:\n%s", want, task.Prompt)
		}
	}
	task.Answer(`{"alternatives":["To do that, it needs to know which agents wait.","It needs to know which agents wait."]}`)
	ready := editor.suggestion("s1", livedoc.SuggestionReady)
	if len(ready.Alternatives) != 2 || ready.Author.ModelCall == "" {
		t.Fatalf("the ready suggestion is %+v, want two alternatives and its model call", ready)
	}

	editor.act("s1", protocol.LiveDocSuggestionActAccept, 1)
	accepted := editor.next()
	if accepted.Kind != "splices" || accepted.Edit == nil || accepted.Edit.ID != ready.Edit || !accepted.Edit.Reviewed || accepted.Edit.Author.Kind != livedoc.AuthorRefine || accepted.Edit.Activity != "Tighten" {
		t.Fatalf("accepting answered %+v, want the suggestion's edit, reviewed, by the refinement, for Tighten", accepted.Edit)
	}
	want := strings.Replace(refineNote, passage, "It needs to know which agents wait.", 1)
	if editor.confirmed.Text != want || len(editor.confirmed.Suggestions) != 0 {
		t.Fatalf("after accepting the text is %q with suggestions %+v, want %q and none", editor.confirmed.Text, editor.confirmed.Suggestions, want)
	}
	if calls := modelCallLog(t, w, "editor-refine"); len(calls) != 1 || calls[0].Outcome != protocol.ModelCallOutcomeAnswered {
		t.Errorf("the model call log holds %+v, want one answered editor-refine call", calls)
	}
}

func TestARefinementFailsWithItsReasonWhenHeadlessTasksAreOffOrTheModelRefuses(t *testing.T) {
	w, editor := refineWorld(t, "off")
	passage := "The queue moves you on."

	editor.refine("s1", protocol.LiveDocRefineActionClarify, passage)
	editor.suggestion("s1", livedoc.SuggestionPending)
	off := editor.suggestion("s1", livedoc.SuggestionFailed)
	if !strings.Contains(off.Error, "headless tasks are off") {
		t.Errorf("with headless tasks off the card says %q", off.Error)
	}

	t.Setenv("ATTN_HEADLESS_TASKS", "on")
	editor.act("s1", protocol.LiveDocSuggestionActRetry, 0)
	editor.suggestion("s1", livedoc.SuggestionPending)
	w.HeadlessTask().Fail("the model is overloaded")
	refused := editor.suggestion("s1", livedoc.SuggestionFailed)
	if !strings.Contains(refused.Error, "overloaded") {
		t.Errorf("after the model refused the card says %q", refused.Error)
	}
	editor.act("s1", protocol.LiveDocSuggestionActAccept, 0)
	if got := editor.refused("s1"); !strings.Contains(got, "not ready") {
		t.Errorf("accepting a failed suggestion was refused with %q", got)
	}
}

func TestAnOpInsideARefinementsPassageMakesItStaleAndARetryAsksForTheTextNow(t *testing.T) {
	w, editor := refineWorld(t, "on")
	passage := "The queue moves you on."

	editor.refine("s1", protocol.LiveDocRefineActionTighten, passage)
	editor.suggestion("s1", livedoc.SuggestionPending)
	task := w.HeadlessTask()
	inside := strings.Index(editor.confirmed.Text, "moves")
	editor.send("typed", insertAt(inside, "always "))
	editor.confirm("typed")
	if s, _ := editor.confirmed.Suggestion("s1"); s.State != livedoc.SuggestionStale {
		t.Fatalf("after typing inside its passage the suggestion is %s, want stale", s.State)
	}
	task.Answer(`{"alternatives":["The queue moves on."]}`)
	answered := editor.next()
	if answered.Suggestion == nil || answered.Suggestion.State != livedoc.SuggestionStale || len(answered.Suggestion.Alternatives) != 1 {
		t.Fatalf("the model's answer to a stale suggestion is %+v, want it kept stale with its alternative", answered.Suggestion)
	}
	editor.act("s1", protocol.LiveDocSuggestionActAccept, 0)
	if got := editor.refused("s1"); !strings.Contains(got, "stale") {
		t.Errorf("accepting a stale suggestion was refused with %q", got)
	}

	editor.act("s1", protocol.LiveDocSuggestionActRetry, 0)
	retried := editor.suggestion("s1", livedoc.SuggestionPending)
	if retried.Asked != "The queue always moves you on." {
		t.Errorf("the retry asked about %q, want the passage as it reads now", retried.Asked)
	}
	w.HeadlessTask().Answer(`{"alternatives":["The queue moves you on."]}`)
	editor.suggestion("s1", livedoc.SuggestionReady)
	editor.act("s1", protocol.LiveDocSuggestionActDismiss, 0)
	if dismissed := editor.next(); dismissed.Kind != "dismiss" || len(editor.confirmed.Suggestions) != 0 {
		t.Errorf("dismissing answered %+v and left %+v", dismissed, editor.confirmed.Suggestions)
	}
}

func TestClosingTheNoteStopsItsRunningRefinementAndTheCardSaysSoOnReopen(t *testing.T) {
	w, editor := refineWorld(t, "on")
	editor.refine("s1", protocol.LiveDocRefineActionDiagram, "The queue moves you on.")
	editor.suggestion("s1", livedoc.SuggestionPending)
	task := w.HeadlessTask()

	editor.close()
	task.AwaitExited()
	reopened := liveOpen(t, w.App(), "queue.md")
	s, ok := reopened.confirmed.Suggestion("s1")
	if !ok || s.State != livedoc.SuggestionFailed || !strings.Contains(s.Error, "closed") {
		t.Fatalf("after reopening the suggestion is %+v, want failed because the note closed", s)
	}
}

func TestClosingTheNoteStopsTheCallOfARefinementTypingMadeStaleAndTheCardSaysSoOnReopen(t *testing.T) {
	w, editor := refineWorld(t, "on")
	editor.refine("s1", protocol.LiveDocRefineActionTighten, "The queue moves you on.")
	editor.suggestion("s1", livedoc.SuggestionPending)
	task := w.HeadlessTask()
	editor.send("typed", insertAt(strings.Index(editor.confirmed.Text, "moves"), "always "))
	editor.confirm("typed")
	if s, _ := editor.confirmed.Suggestion("s1"); s.State != livedoc.SuggestionStale {
		t.Fatalf("after typing inside its passage the suggestion is %s, want stale", s.State)
	}

	editor.close()
	task.AwaitExited()
	reopened := liveOpen(t, w.App(), "queue.md")
	s, ok := reopened.confirmed.Suggestion("s1")
	if !ok || s.State != livedoc.SuggestionFailed || !strings.Contains(s.Error, "closed") {
		t.Fatalf("after reopening the suggestion is %+v, want failed because the note closed", s)
	}
}

func TestARefinementPastTheRunningModelCallsTripwireIsRefusedAndAddsNoCard(t *testing.T) {
	w, editor := refineWorld(t, "on")
	const running = 8
	var tasks []*fakeagent.HeadlessTask
	for i := range running {
		id := fmt.Sprintf("s%d", i)
		editor.refine(id, protocol.LiveDocRefineActionTighten, "The queue moves you on.")
		editor.suggestion(id, livedoc.SuggestionPending)
		tasks = append(tasks, w.HeadlessTask())
	}

	editor.refine("one-too-many", protocol.LiveDocRefineActionTighten, "The queue moves you on.")
	if got := editor.refused("one-too-many"); !strings.Contains(got, "8 model calls are already running") {
		t.Errorf("the refinement past the tripwire was refused with %q", got)
	}
	if _, ok := editor.confirmed.Suggestion("one-too-many"); ok {
		t.Error("a refused refinement added a card")
	}

	tasks[0].Answer(`{"alternatives":["The queue moves on."]}`)
	editor.suggestion("s0", livedoc.SuggestionReady)
	editor.refine("after-one-answered", protocol.LiveDocRefineActionTighten, "The queue moves you on.")
	editor.suggestion("after-one-answered", livedoc.SuggestionPending)
	tasks = append(tasks[1:], w.HeadlessTask())
	editor.close()
	for _, task := range tasks {
		task.AwaitExited()
	}
}
