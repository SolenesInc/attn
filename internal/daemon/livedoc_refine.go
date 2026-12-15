package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

// editorRefineLimit stops a refinement whose model has not answered. Model calls answered in 1.86 to
// 5.63 s in the dictation receipt (s-jhntry c6-timings.txt); this is a tripwire far past that, for a
// call that hangs.
const editorRefineLimit = 90 * time.Second

const EditorRefineLimitTimer stepclock.Name = "editor-refine-limit"

const editorRefineSchema = `{"type":"object","properties":{"alternatives":{"type":"array","items":{"type":"string"}}},"required":["alternatives"],"additionalProperties":false}`

var editorRefineTiers = map[protocol.LiveDocRefineAction]modeltiers.Tier{
	protocol.LiveDocRefineActionTighten: modeltiers.Light,
	protocol.LiveDocRefineActionClarify: modeltiers.Light,
	protocol.LiveDocRefineActionList:    modeltiers.Light,
	protocol.LiveDocRefineActionDiagram: modeltiers.Standard,
	protocol.LiveDocRefineActionAsk:     modeltiers.Standard,
}

var editorRefineActivities = map[protocol.LiveDocRefineAction]string{
	protocol.LiveDocRefineActionTighten: "Tighten",
	protocol.LiveDocRefineActionClarify: "Clarify",
	protocol.LiveDocRefineActionList:    "Make a list",
	protocol.LiveDocRefineActionDiagram: "Diagram",
	protocol.LiveDocRefineActionAsk:     "Refine",
}

// liveDocRefining is a refinement's model call while it runs; run tells a superseded call's answer
// from the current one's.
type liveDocRefining struct {
	cancel context.CancelFunc
	run    int
}

type liveDocRefined struct {
	alternatives []string
	author       livedoc.Author
	err          error
}

func (d *Daemon) handleLiveDocRefine(client *wsClient, msg *protocol.LiveDocRefineMessage) {
	profile := d.profileForClient(client)
	d.routeLiveDocSuggestion(client, msg.Doc, msg.Client, msg.Suggestion, func(ld *liveDoc) { ld.receiveRefine(msg.Client, profile, *msg) })
}

func (d *Daemon) handleLiveDocSuggestion(client *wsClient, msg *protocol.LiveDocSuggestionMessage) {
	profile := d.profileForClient(client)
	d.routeLiveDocSuggestion(client, msg.Doc, msg.Client, msg.Suggestion, func(ld *liveDoc) { ld.receiveSuggestionAct(msg.Client, profile, *msg) })
}

func (d *Daemon) handleDocumentRefine(client *wsClient, msg *protocol.DocumentRefineMessage) {
	if msg.RequestID == "" {
		return
	}
	fail := func(err string) {
		d.sendToClient(client, protocol.DocumentRefineResultMessage{
			Event:     protocol.EventDocumentRefineResult,
			RequestID: msg.RequestID,
			Ok:        false,
			Error:     protocol.Ptr(err),
		})
	}
	if _, known := editorRefineTiers[msg.Action]; !known {
		fail(fmt.Sprintf("%q is not a refinement", msg.Action))
		return
	}
	ask := strings.TrimSpace(protocol.Deref(msg.Ask))
	if msg.Action == protocol.LiveDocRefineActionAsk && ask == "" {
		fail("an ask needs the words to ask")
		return
	}
	if strings.TrimSpace(msg.Passage) == "" {
		fail("a refinement needs a passage")
		return
	}
	if !d.modelCallsRunning.admit() {
		fail(fmt.Sprintf("%d model calls are already running, attn's limit; retry when one answers", modelCallsRunningTripwire))
		return
	}
	profile := d.profileForClient(client)
	before, after := msg.Before, msg.After
	s := livedoc.Suggestion{
		Action: string(msg.Action),
		Ask:    ask,
		Asked:  msg.Passage,
	}
	ran := d.life.Go("document refine", func() {
		defer d.modelCallsRunning.done()
		ctx, cancel := context.WithCancel(d.life.Context())
		defer cancel()
		if !d.life.Go("document refine cancel", func() {
			select {
			case <-client.gone:
				cancel()
			case <-ctx.Done():
			}
		}) {
			cancel()
			return
		}
		refined := d.refine(ctx, profile, s, before, after)
		if refined.err != nil {
			fail(refined.err.Error())
			return
		}
		d.sendToClient(client, protocol.DocumentRefineResultMessage{
			Event:        protocol.EventDocumentRefineResult,
			RequestID:    msg.RequestID,
			Ok:           true,
			Alternatives: refined.alternatives,
		})
	})
	if !ran {
		d.modelCallsRunning.done()
		fail("daemon is stopping")
	}
}

func (d *Daemon) routeLiveDocSuggestion(conn *wsClient, doc, clientID, suggestion string, fn func(ld *liveDoc)) {
	ld := d.liveDocMember(conn, doc, clientID)
	if ld == nil || !ld.post(func() { fn(ld) }) {
		d.sendToClient(conn, protocol.LiveDocRefusedMessage{Event: protocol.EventLiveDocRefused, Doc: doc, Client: clientID, Suggestion: protocol.Ptr(suggestion), Error: "this client has not opened the document"})
	}
}

func (ld *liveDoc) refuseSuggestion(clientID, suggestion string, err error) {
	conn := ld.memberConn(clientID)
	if conn == nil {
		return
	}
	ld.d.sendToClient(conn, protocol.LiveDocRefusedMessage{Event: protocol.EventLiveDocRefused, Doc: ld.id, Client: clientID, Suggestion: protocol.Ptr(suggestion), Error: err.Error()})
}

func (ld *liveDoc) receiveRefine(clientID, profile string, msg protocol.LiveDocRefineMessage) {
	refuse := func(err error) { ld.refuseSuggestion(clientID, msg.Suggestion, err) }
	floor, joined := ld.floors[clientID]
	_, known := editorRefineTiers[msg.Action]
	switch {
	case !joined:
		refuse(errors.New("this client has not opened the document"))
		return
	case msg.Suggestion == "":
		refuse(errors.New("a refinement needs a suggestion id"))
		return
	case !known:
		refuse(fmt.Errorf("%q is not a refinement", msg.Action))
		return
	case msg.Action == protocol.LiveDocRefineActionAsk && strings.TrimSpace(protocol.Deref(msg.Ask)) == "":
		refuse(errors.New("an ask needs the words to ask"))
		return
	case msg.Base > ld.rev || msg.Base < floor:
		refuse(fmt.Errorf("base %d is not between rev %d and rev %d", msg.Base, floor, ld.rev))
		return
	case msg.Start < 0 || msg.Start >= msg.End:
		refuse(errors.New("a refinement needs a passage"))
		return
	}
	if _, taken := ld.doc.Suggestion(msg.Suggestion); taken {
		refuse(fmt.Errorf("suggestion %s already exists", msg.Suggestion))
		return
	}
	s := livedoc.Suggestion{
		ID: msg.Suggestion, Edit: uuid.NewString(), Author: livedoc.Author{Kind: livedoc.AuthorRefine},
		Action: string(msg.Action), Ask: strings.TrimSpace(protocol.Deref(msg.Ask)),
		Start: msg.Start, End: msg.End, State: livedoc.SuggestionPending, Mode: livedoc.SuggestionReplace,
	}
	if msg.Action == protocol.LiveDocRefineActionDiagram {
		s.Mode = livedoc.SuggestionInsertAfter
	}
	for _, e := range ld.history {
		if e.Rev > msg.Base && e.Op != nil {
			s = s.Through(e.Op.Splices)
		}
	}
	if s.End <= len(ld.doc.Text) {
		s.Asked = ld.doc.Text[s.Start:s.End]
	}
	ld.startRefine(clientID, profile, s, refuse)
}

// startRefine admits the model call of s, which is pending, through the running-calls tripwire,
// adds or replaces s, and runs the call. A refused admission changes nothing.
func (ld *liveDoc) startRefine(clientID, profile string, s livedoc.Suggestion, refuse func(error)) {
	if !ld.d.modelCallsRunning.admit() {
		refuse(fmt.Errorf("%d model calls are already running, attn's limit; retry when one answers", modelCallsRunningTripwire))
		return
	}
	ld.stopRefine(s.ID)
	if err := ld.sequence(liveDocEntry{Kind: liveDocSuggest, Suggestion: &s}, clientID); err != nil {
		ld.d.modelCallsRunning.done()
		refuse(err)
		return
	}
	ld.refineRuns++
	ctx, cancel := context.WithCancel(ld.d.life.Context())
	run := liveDocRefining{cancel: cancel, run: ld.refineRuns}
	if ld.refining == nil {
		ld.refining = map[string]liveDocRefining{}
	}
	ld.refining[s.ID] = run
	before, after := surroundingParagraphs(ld.doc.Text, s.Start, s.End)
	ran := ld.d.life.Go("editor refine", func() {
		refined := ld.d.refine(ctx, profile, s, before, after)
		cancel()
		ld.d.modelCallsRunning.done()
		ld.post(func() { ld.refined(s.ID, run.run, refined) })
	})
	if !ran {
		ld.d.modelCallsRunning.done()
		cancel()
		delete(ld.refining, s.ID)
	}
}

// refined takes a refinement's answer into its suggestion, unless a retry or a dismissal has
// replaced the call since.
func (ld *liveDoc) refined(id string, run int, refined liveDocRefined) {
	if current, ok := ld.refining[id]; !ok || current.run != run {
		return
	}
	delete(ld.refining, id)
	s, ok := ld.doc.Suggestion(id)
	if !ok {
		return
	}
	s.Author = refined.author
	switch {
	case refined.err != nil:
		s.State, s.Error = livedoc.SuggestionFailed, refined.err.Error()
	case s.State == livedoc.SuggestionPending:
		s.State = livedoc.SuggestionReady
		s.Alternatives = refined.alternatives
	default:
		s.Alternatives = refined.alternatives
	}
	if err := ld.sequence(liveDocEntry{Kind: liveDocSuggest, Suggestion: &s}, liveDocDaemonClient); err != nil {
		ld.d.logf("live document %s: keep refinement %s: %v", ld.backing.Key(), id, err)
	}
}

func (ld *liveDoc) receiveSuggestionAct(clientID, profile string, msg protocol.LiveDocSuggestionMessage) {
	refuse := func(err error) { ld.refuseSuggestion(clientID, msg.Suggestion, err) }
	if _, joined := ld.floors[clientID]; !joined {
		refuse(errors.New("this client has not opened the document"))
		return
	}
	s, ok := ld.doc.Suggestion(msg.Suggestion)
	if !ok {
		refuse(fmt.Errorf("no suggestion %s", msg.Suggestion))
		return
	}
	switch msg.Act {
	case protocol.LiveDocSuggestionActDismiss:
		ld.stopRefine(s.ID)
		if err := ld.sequence(liveDocEntry{Kind: liveDocDismiss, SuggestionID: s.ID}, clientID); err != nil {
			refuse(err)
		}
	case protocol.LiveDocSuggestionActRetry:
		if s.Author.Kind == livedoc.AuthorAgent {
			refuse(errors.New("an agent's suggestion asks no model to try again; dismiss it or ask the agent"))
			return
		}
		if s.Start >= s.End {
			refuse(errors.New("its passage is gone; select the text again"))
			return
		}
		if ask := strings.TrimSpace(protocol.Deref(msg.Ask)); ask != "" {
			s.Action, s.Ask, s.Mode = string(protocol.LiveDocRefineActionAsk), ask, livedoc.SuggestionReplace
		}
		s.Asked, s.State, s.Alternatives, s.Error = ld.doc.Text[s.Start:s.End], livedoc.SuggestionPending, nil, ""
		ld.startRefine(clientID, profile, s, refuse)
	case protocol.LiveDocSuggestionActAccept:
		if err := ld.accept(s, protocol.Deref(msg.Alternative)); err != nil {
			refuse(err)
		}
	default:
		refuse(fmt.Errorf("%q is not an act on a suggestion", msg.Act))
	}
}

// accept applies a ready suggestion's alternative as its edit, written by its author and already
// reviewed; the kernel drops the suggestion as it applies the edit.
func (ld *liveDoc) accept(s livedoc.Suggestion, alternative int) error {
	if s.State != livedoc.SuggestionReady {
		return fmt.Errorf("suggestion %s is %s, not ready", s.ID, s.State)
	}
	if alternative < 0 || alternative >= len(s.Alternatives) {
		return fmt.Errorf("suggestion %s has no alternative %d", s.ID, alternative)
	}
	text := s.Alternatives[alternative]
	splice := livedoc.Splice{At: s.Start, Del: s.End - s.Start, Ins: text}
	if s.Mode == livedoc.SuggestionInsertAfter {
		at := len(ld.doc.Text)
		if i := strings.IndexByte(ld.doc.Text[s.End:], '\n'); i >= 0 {
			at = s.End + i
		}
		splice = livedoc.Splice{At: at, Ins: "\n\n" + strings.TrimRight(text, "\n")}
	}
	activity := agentEditActivity
	if s.Author.Kind != livedoc.AuthorAgent {
		activity = cmp.Or(editorRefineActivities[protocol.LiveDocRefineAction(s.Action)], s.Action)
	}
	edit := livedoc.Edit{ID: s.Edit, Author: s.Author, Activity: activity, At: time.Now(), Reviewed: true}
	op := livedoc.Op{ID: uuid.NewString(), Base: ld.rev, Client: liveDocDaemonClient, Splices: []livedoc.Splice{splice}}
	return ld.sequence(liveDocEntry{Kind: liveDocSplices, Op: &op, Edit: &edit}, liveDocDaemonClient)
}

func (ld *liveDoc) stopRefine(id string) {
	if run, ok := ld.refining[id]; ok {
		run.cancel()
		delete(ld.refining, id)
	}
}

// failWaiting turns every refinement still waiting for its model into a failed one that says
// why, and stops its call: a pending one, and a stale one whose call had not answered yet.
func (ld *liveDoc) failWaiting(reason string) {
	for _, s := range ld.doc.Suggestions {
		if !waitsForItsModel(s) {
			continue
		}
		ld.stopRefine(s.ID)
		s.State, s.Error = livedoc.SuggestionFailed, reason
		if err := ld.sequence(liveDocEntry{Kind: liveDocSuggest, Suggestion: &s}, liveDocDaemonClient); err != nil {
			ld.d.logf("live document %s: fail refinement %s: %v", ld.backing.Key(), s.ID, err)
		}
	}
}

func waitsForItsModel(s livedoc.Suggestion) bool {
	answered := len(s.Alternatives) > 0 || s.Error != ""
	return !answered && (s.State == livedoc.SuggestionPending || s.State == livedoc.SuggestionStale)
}

// refine runs s's model call on the harness model calls use, at the action's tier, and answers its
// alternatives or why there are none.
func (d *Daemon) refine(ctx context.Context, profile string, s livedoc.Suggestion, before, after string) liveDocRefined {
	author := livedoc.Author{Kind: livedoc.AuthorRefine}
	action := protocol.LiveDocRefineAction(s.Action)
	name, call, err := d.modelCallHarness("", headless.TaskEditorRefine)
	if err != nil {
		return liveDocRefined{author: author, err: err}
	}
	call.profile = profile
	tier := editorRefineTiers[action]
	facts := d.factsOrNone(name, harness.Terminal).Tiers[tier]
	model := d.resolveTierModel(ctx, profile, name, tier, "", facts.Model)
	author.Harness, author.Name = name, model
	var asked prompts.Values
	if action == protocol.LiveDocRefineActionAsk {
		asked = prompts.Values{"ask": s.Ask}
	}
	instruction := prompts.RenderText("editor-refine", s.Action, asked)
	request := harness.OneShotRequest{
		Model:  model,
		Effort: facts.Effort,
		System: prompts.RenderText("editor-refine", "instructions", nil),
		Input:  prompts.RenderText("editor-refine", "request", prompts.Values{"instruction": strings.TrimSpace(instruction), "before": before, "passage": s.Asked, "after": after}),
		Schema: json.RawMessage(editorRefineSchema),
		Bound:  harness.Bound{MaxTurns: 2},
	}
	ctx, cancel := context.WithCancelCause(ctx)
	defer cancel(nil)
	errPassedLimit := fmt.Errorf("the model did not answer within %s", editorRefineLimit)
	limit := d.clock.AfterFunc(EditorRefineLimitTimer, editorRefineLimit, func() { cancel(errPassedLimit) })
	defer limit.Stop()
	result, made, err := call.run(ctx, request)
	author.ModelCall = made.At
	if errors.Is(context.Cause(ctx), errPassedLimit) {
		return liveDocRefined{author: author, err: errPassedLimit}
	}
	if err != nil {
		if ctx.Err() != nil {
			return liveDocRefined{author: author, err: errors.New("stopped before the model answered")}
		}
		if output := strings.TrimSpace(result.FailureOutput); output != "" {
			err = errors.New(output)
		}
		return liveDocRefined{author: author, err: err}
	}
	alternatives, err := parseRefinement(result.Structured, result.Text)
	return liveDocRefined{alternatives: alternatives, author: author, err: err}
}

func parseRefinement(structured json.RawMessage, text string) ([]string, error) {
	answer := []byte(structured)
	if len(answer) == 0 {
		answer = []byte(strings.TrimSpace(text))
	}
	var parsed struct {
		Alternatives []string `json:"alternatives"`
	}
	if err := json.Unmarshal(answer, &parsed); err != nil {
		return nil, fmt.Errorf("the model's answer is not a refinement: %w", err)
	}
	var out []string
	for _, a := range parsed.Alternatives {
		if strings.TrimSpace(a) != "" {
			out = append(out, a)
		}
	}
	if len(out) == 0 {
		return nil, errors.New("the model answered no alternative")
	}
	return out, nil
}

// surroundingParagraphs answers the paragraph before the passage's paragraphs and the one after
// them, as context for the model.
func surroundingParagraphs(text string, start, end int) (before, after string) {
	from := strings.LastIndex(text[:start], "\n\n")
	if from < 0 {
		from = 0
	}
	prev := strings.LastIndex(text[:from], "\n\n")
	before = strings.TrimSpace(text[max(prev, 0):from])
	to := strings.Index(text[end:], "\n\n")
	if to < 0 {
		return before, ""
	}
	to += end
	rest := strings.TrimLeft(text[to:], "\n")
	if next := strings.Index(rest, "\n\n"); next >= 0 {
		rest = rest[:next]
	}
	return before, strings.TrimSpace(rest)
}
