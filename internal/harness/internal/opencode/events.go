package opencode

import (
	"bufio"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
)

const (
	// followRetry is how long the follower waits before it connects again to a server that still runs.
	followRetry = 250 * time.Millisecond
	// maxEventLine is a tripwire far past the largest event a 2.5.1 server sent in a turn (a tool's whole output).
	maxEventLine = 16 << 20
	usageSource  = "opencode:"
)

// follower turns one server's events into attn's reports on the sessions that hold its conversations. The server
// keeps no events for a stream that was away, so each connection starts by reading where every conversation stands.
type follower struct {
	r   *runtime
	s   *server
	at  endpoint
	gen uint64

	parents map[string]string
	turns   map[string]*turn
	queued  map[string]queuedItem
	calls   map[string]trackedCall
}

// turn is what attn knows of a root conversation's turn.
type turn struct {
	running bool
	said    string
	asks    map[string]string
	forms   map[string]string
}

type queuedItem struct {
	root         string
	conversation string
	kind         string
	text         string
}

type trackedCall struct {
	root         string
	conversation string
	path         string
}

type serverEvent struct {
	Type string          `json:"type"`
	Data json.RawMessage `json:"data"`
}

type eventData struct {
	SessionID string `json:"sessionID"`
	ParentID  string `json:"parentID"`
	// Text of session.text.ended, Title of session.renamed.
	Text  string `json:"text"`
	Title string `json:"title"`
	// Error of session.execution.failed and session.compaction.failed, Reason of an interrupt or a compaction.
	Error  *runError `json:"error"`
	Reason string    `json:"reason"`
	// ID: a form's or a tool call's. RequestID: the permission a reply answers.
	ID        string          `json:"id"`
	RequestID string          `json:"requestID"`
	Name      string          `json:"name"`
	Input     json.RawMessage `json:"input"`
	InboxID   string          `json:"inboxID"`
	Item      struct {
		Type    string `json:"type"`
		Payload struct {
			Text string `json:"text"`
		} `json:"payload"`
	} `json:"item"`
	Form struct {
		ID        string `json:"id"`
		SessionID string `json:"sessionID"`
		Title     string `json:"title"`
	} `json:"form"`
}

// follow reports the events of server s at at until the server stops answering there or attn stops.
func (r *runtime) follow(ctx context.Context, s *server, at endpoint, gen uint64) {
	f := &follower{r: r, s: s, at: at, gen: gen, parents: map[string]string{}, turns: map[string]*turn{}, queued: map[string]queuedItem{}, calls: map[string]trackedCall{}}
	for {
		err := f.stream(ctx)
		if r.host.Life().Context().Err() != nil {
			return
		}
		if ctx.Err() != nil {
			if errors.Is(context.Cause(ctx), errServerDied) {
				f.serverGone()
			}
			return
		}
		if !s.servesGen(gen, at) {
			f.serverGone()
			return
		}
		r.host.Logf("opencode: the event stream of profile %s's server ended (%v); connecting again", profileLabel(s.profile), err)
		select {
		case <-ctx.Done():
			if r.host.Life().Context().Err() == nil && errors.Is(context.Cause(ctx), errServerDied) {
				f.serverGone()
			}
			return
		case <-time.After(followRetry):
		}
	}
}

func (f *follower) stream(ctx context.Context) error {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, strings.TrimRight(f.at.URL, "/")+"/api/event", nil)
	if err != nil {
		return err
	}
	req.SetBasicAuth(serverUser, f.at.Password)
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("HTTP %d", resp.StatusCode)
	}
	lines := bufio.NewScanner(resp.Body)
	lines.Buffer(make([]byte, 64<<10), maxEventLine)
	for lines.Scan() {
		data, ok := strings.CutPrefix(lines.Text(), "data:")
		if !ok {
			continue
		}
		var e serverEvent
		if err := json.Unmarshal([]byte(strings.TrimSpace(data)), &e); err != nil {
			f.r.host.Logf("opencode: an event of profile %s's server does not parse: %v", profileLabel(f.s.profile), err)
			continue
		}
		f.handle(ctx, e)
	}
	if err := lines.Err(); err != nil {
		return err
	}
	return errors.New("the server closed the stream")
}

func (f *follower) handle(ctx context.Context, e serverEvent) {
	if ctx.Err() != nil || !f.s.isCurrentGen(f.gen) {
		return
	}
	if e.Type == "server.connected" {
		f.reconcile(ctx)
		return
	}
	var d eventData
	if err := json.Unmarshal(e.Data, &d); err != nil {
		f.r.host.Logf("opencode: event %s of profile %s's server does not parse: %v", e.Type, profileLabel(f.s.profile), err)
		return
	}
	if e.Type == "form.created" {
		d.SessionID, d.ID, d.Title = d.Form.SessionID, d.Form.ID, d.Form.Title
	}
	if d.SessionID == "" {
		return
	}
	if e.Type == "session.created" {
		f.parents[d.SessionID] = d.ParentID
		return
	}
	if e.Type == "session.deleted" {
		f.sessionDeleted(d.SessionID)
		return
	}
	root, ok := f.root(ctx, d.SessionID)
	if !ok {
		return
	}
	isRoot := root == d.SessionID
	switch e.Type {
	case "session.execution.started":
		if isRoot {
			t := f.turn(root)
			t.running, t.said = true, ""
			f.status(root, harness.TurnRunning, nil, false)
		}
	case "session.execution.succeeded":
		f.usage(ctx, root, d.SessionID)
		if isRoot {
			f.ended(root, f.turn(root), true)
		}
	case "session.execution.failed":
		f.usage(ctx, root, d.SessionID)
		if isRoot {
			f.report(root, harness.TurnEvent{Turn: harness.TurnFailed, Detail: d.Error.String()})
			f.ended(root, f.turn(root), false)
		}
	case "session.execution.interrupted":
		f.usage(ctx, root, d.SessionID)
		if isRoot {
			f.report(root, harness.TurnEvent{Turn: harness.TurnAborted, Detail: "OpenCode stopped the turn (" + d.Reason + ")"})
			f.ended(root, f.turn(root), false)
		}
	case "session.text.ended":
		if isRoot {
			f.turn(root).said = d.Text
		}
	case "permission.asked":
		var asked permission
		if err := json.Unmarshal(e.Data, &asked); err != nil {
			f.r.host.Logf("opencode: permission event of profile %s's server does not parse: %v", profileLabel(f.s.profile), err)
			return
		}
		if asked.ID == "" || f.approve(ctx, root, asked) {
			return
		}
		t := f.turn(root)
		t.asks[asked.ID] = asked.detail()
		f.waiting(root, t)
	case "permission.replied":
		t := f.turns[root]
		if t == nil {
			return
		}
		if _, had := t.asks[d.RequestID]; had {
			delete(t.asks, d.RequestID)
			if t.running {
				f.waiting(root, t)
			}
		}
	case "form.created":
		if d.ID == "" {
			return
		}
		t := f.turn(root)
		t.forms[d.ID] = d.Title
		f.waiting(root, t)
	case "form.replied", "form.cancelled":
		t := f.turns[root]
		if t == nil {
			return
		}
		if _, had := t.forms[d.ID]; had {
			delete(t.forms, d.ID)
			if t.running {
				f.waiting(root, t)
			}
		}
	case "session.renamed":
		if holder := f.holder(root); isRoot && holder != "" && strings.TrimSpace(d.Title) != "" {
			f.r.host.Events().Named(holder, strings.TrimSpace(d.Title))
		}
	case "session.inbox.enqueued":
		f.queued[d.InboxID] = queuedItem{root: root, conversation: d.SessionID, kind: d.Item.Type, text: d.Item.Payload.Text}
	case "session.inbox.cancelled":
		delete(f.queued, d.InboxID)
	case "session.inbox.delivered":
		item, known := f.queued[d.InboxID]
		delete(f.queued, d.InboxID)
		if holder := f.holder(root); known && isRoot && item.kind == "user" && holder != "" {
			f.r.host.Events().Prompt(harness.FromSession(holder), time.Now(), harness.Prompt{Text: item.text, Live: true})
		}
	case "session.compaction.started":
		if holder := f.holder(root); isRoot && holder != "" {
			f.r.host.Events().Compacting(harness.FromSession(holder), true, d.Reason)
		}
	case "session.compaction.ended", "session.compaction.failed":
		if !isRoot {
			return
		}
		holder := f.holder(root)
		if holder != "" {
			f.r.host.Events().Compacting(harness.FromSession(holder), false, d.Reason)
		}
		if pending, asked := f.r.compacted(root); asked {
			if target := cmp.Or(holder, pending.session); target != "" {
				c := harness.Compaction{Input: pending.input, Result: harness.Compacted}
				if e.Type == "session.compaction.failed" {
					c.Result, c.Reason = harness.CompactionFailed, d.Error.String()
				}
				f.r.host.Events().Compaction(target, c)
			}
		}
	case "session.tool.input.started":
		if d.Name == "write" || d.Name == "edit" {
			f.calls[d.ID] = trackedCall{root: root, conversation: d.SessionID}
		}
	case "session.tool.called":
		if call, tracked := f.calls[d.ID]; tracked || d.Name == "write" || d.Name == "edit" {
			var input struct {
				Path string `json:"path"`
			}
			if err := json.Unmarshal(d.Input, &input); err != nil {
				f.r.host.Logf("opencode: tool call %s input of profile %s's server does not parse: %v", d.ID, profileLabel(f.s.profile), err)
			} else if input.Path != "" {
				call.root, call.conversation, call.path = root, d.SessionID, input.Path
				f.calls[d.ID] = call
			}
		}
	case "session.tool.failed":
		delete(f.calls, d.ID)
	case "session.tool.success":
		if call, tracked := f.calls[d.ID]; tracked {
			delete(f.calls, d.ID)
			if call.path != "" {
				f.edited(root, call.path)
			}
		}
	}
}

func (f *follower) sessionDeleted(id string) {
	deleted := map[string]bool{id: true}
	for changed := true; changed; {
		changed = false
		for child, parent := range f.parents {
			if deleted[parent] && !deleted[child] {
				deleted[child] = true
				changed = true
			}
		}
	}
	for sid := range deleted {
		delete(f.turns, sid)
		delete(f.parents, sid)
		if pending, asked := f.r.compacted(sid); asked {
			if target := cmp.Or(f.holder(sid), pending.session); target != "" {
				f.r.host.Events().Compacting(harness.FromSession(target), false, "")
				f.r.host.Events().Compaction(target, harness.Compaction{
					Input:  pending.input,
					Result: harness.CompactionFailed,
					Reason: "the OpenCode conversation was deleted during compaction",
				})
			}
		}
	}
	for id, call := range f.calls {
		if deleted[call.root] || deleted[call.conversation] {
			delete(f.calls, id)
		}
	}
	for id, item := range f.queued {
		if deleted[item.root] || deleted[item.conversation] {
			delete(f.queued, id)
		}
	}
}

func (f *follower) dropCallsFor(root string) {
	for id, call := range f.calls {
		if call.root == root {
			delete(f.calls, id)
		}
	}
}

func (f *follower) turn(root string) *turn {
	t := f.turns[root]
	if t == nil {
		t = &turn{asks: map[string]string{}, forms: map[string]string{}}
		f.turns[root] = t
	}
	return t
}

// root is the conversation an attn session holds for conversation id: id itself, or the root a subagent's runs under.
func (f *follower) root(ctx context.Context, id string) (string, bool) {
	root, err := rootOf(ctx, f.at, id, f.parents)
	if err != nil {
		f.r.host.Logf("opencode: read conversation %s of profile %s: %v", id, profileLabel(f.s.profile), err)
		return "", false
	}
	return root, true
}

// rootOf walks id's parents to its root conversation, learning each parent into parents.
func rootOf(ctx context.Context, at endpoint, id string, parents map[string]string) (string, error) {
	for depth := 0; depth <= maxParents; depth++ {
		parent, known := parents[id]
		if !known {
			ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
			info, err := at.session(ctx, id)
			cancel()
			if err != nil {
				return "", err
			}
			parent = info.ParentID
			parents[id] = parent
		}
		if parent == "" {
			return id, nil
		}
		id = parent
	}
	return "", fmt.Errorf("conversation %s is more than %d subagents deep", id, maxParents)
}

func (f *follower) approve(ctx context.Context, root string, asked permission) bool {
	holder := f.holder(root)
	if holder == "" || asked.Metadata.Required || !f.r.host.Sessions().LaunchInfo(holder, ID).Unprompted {
		return false
	}
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	if err := f.at.allowOnce(ctx, asked); err != nil && !errors.Is(err, errNotFound) {
		f.r.host.Logf("opencode: approve %s for session %s: %v", asked.detail(), holder, err)
		return false
	}
	return true
}

func (f *follower) pending(ctx context.Context, conversation string, depth int, seen map[string]bool) ([]permission, []form, error) {
	if depth > maxParents || seen[conversation] {
		return nil, nil, nil
	}
	seen[conversation] = true
	asks, err := f.at.permissions(ctx, conversation)
	if err != nil {
		return nil, nil, err
	}
	forms, err := f.at.forms(ctx, conversation)
	if err != nil {
		return nil, nil, err
	}
	if depth == maxParents {
		return asks, forms, nil
	}
	children, err := f.at.sessions(ctx, url.Values{"parentID": {conversation}})
	if err != nil {
		return nil, nil, err
	}
	for _, child := range children {
		if seen[child.ID] {
			continue
		}
		f.parents[child.ID] = conversation
		childAsks, childForms, err := f.pending(ctx, child.ID, depth+1, seen)
		if errors.Is(err, errNotFound) {
			continue
		}
		if err != nil {
			return nil, nil, err
		}
		asks = append(asks, childAsks...)
		forms = append(forms, childForms...)
	}
	return asks, forms, nil
}

// holder is the session that shows root, when one of attn's OpenCode terminal sessions does.
func (f *follower) holder(root string) protocol.SessionID {
	holder := f.r.host.Sessions().Holder(f.s.profile, root)
	if holder == "" || !f.r.launched(holder) {
		return ""
	}
	return holder
}

func (f *follower) report(root string, e harness.TurnEvent) {
	if holder := f.holder(root); holder != "" {
		f.r.host.Events().Turn(harness.FromSession(holder), time.Now(), e)
	}
}

// status is the server's state of root's turn, the only source of a session's state while OpenCode runs it.
func (f *follower) status(root string, turn harness.Turn, said *string, inferred bool) {
	f.report(root, harness.TurnEvent{Turn: turn, Status: true, Inferred: inferred, Said: said})
}

// ended reports root's turn over; answered: it ended with the answer it said, which attn classifies.
func (f *follower) ended(root string, t *turn, answered bool) {
	said := t.said
	t.running, t.said = false, ""
	clear(t.asks)
	clear(t.forms)
	f.dropCallsFor(root)
	holder := f.holder(root)
	if !answered {
		f.status(root, harness.TurnEnded, nil, false)
	} else {
		f.status(root, harness.TurnEnded, &said, false)
		if holder != "" {
			f.r.host.Events().Replied(holder)
		}
	}
	if holder != "" {
		f.r.host.Events().Compaction(holder, harness.Compaction{Result: harness.CompactionReady})
	}
}

// waiting reports what root's turn waits on: an approval before a question, else the turn goes on.
func (f *follower) waiting(root string, t *turn) {
	t.running = true
	for _, detail := range t.asks {
		f.report(root, harness.TurnEvent{Turn: harness.TurnApproval, Detail: detail})
		return
	}
	if len(t.forms) > 0 {
		f.status(root, harness.TurnQuestion, nil, false)
		return
	}
	f.status(root, harness.TurnRunning, nil, false)
}

// usage replaces what conversation spent with the server's own totals, so a repeated or missed report counts once.
func (f *follower) usage(ctx context.Context, root, conversation string) {
	holder := f.holder(root)
	if holder == "" {
		return
	}
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	info, err := f.at.session(ctx, conversation)
	if err != nil {
		f.r.host.Logf("opencode: read what conversation %s spent: %v", conversation, err)
		return
	}
	if info.Model == nil {
		return
	}
	spent := sessioncost.Usage{
		InputTokens:                  info.Tokens.Input,
		OutputTokens:                 info.Tokens.Output + info.Tokens.Reasoning,
		CacheReadInputTokens:         info.Tokens.Cache.Read,
		UnclassifiedCacheWriteTokens: info.Tokens.Cache.Write,
		ReportedCostUSD:              info.Cost,
	}
	f.r.host.Events().Usage(holder, usageSource+conversation, conversation == root, []sessioncost.Observation{{ObservationID: conversation, Model: info.Model.ProviderID + "/" + info.Model.ID, Usage: spent}})
}

func (f *follower) edited(root, path string) {
	holder := f.holder(root)
	if holder == "" || path == "" {
		return
	}
	if session := f.r.host.Sessions().Get(holder); session != nil && !filepath.IsAbs(path) {
		path = filepath.Join(session.Directory, path)
	}
	if err := f.r.host.Events().Tool(holder, harness.ToolUse{EditedFiles: []string{path}}); err != nil {
		f.r.host.Logf("opencode: session %s edited %s: %v", holder, path, err)
	}
}

// reconcile reads where each session's conversation stands after the follower was away: a turn that ended meanwhile
// is settled from the conversation's last end.
func (f *follower) reconcile(ctx context.Context) {
	pendingCompacts := f.r.profileCompacts(f.s.profile)
	activeCtx, cancel := context.WithTimeout(ctx, serverCallLimit)
	running, err := f.at.active(activeCtx)
	cancel()
	if err != nil {
		f.r.host.Logf("opencode: read the running turns of profile %s's server: %v", profileLabel(f.s.profile), err)
		return
	}
	liveRoots := map[string]bool{}
	for _, session := range f.r.host.Sessions().List() {
		if session.ProfileID != f.s.profile || !f.r.launched(session.ID) || f.r.host.Sessions().Remote(session.ID) {
			continue
		}
		if root := f.r.host.Sessions().Conversation(session.ID); root != "" {
			liveRoots[root] = true
		}
		f.reconcileSession(ctx, session, running)
	}
	for id, call := range f.calls {
		if !liveRoots[call.root] || !running[call.root] {
			delete(f.calls, id)
		}
	}
	for id, item := range f.queued {
		if !liveRoots[item.root] {
			delete(f.queued, id)
		}
	}
	f.reconcileCompacts(ctx, pendingCompacts, running)
}

func (f *follower) reconcileSession(ctx context.Context, session *protocol.Session, running map[string]bool) {
	root := f.r.host.Sessions().Conversation(session.ID)
	if root == "" {
		return
	}
	callCtx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	f.parents[root] = ""
	t := f.turn(root)
	asks, forms, err := f.pending(callCtx, root, 0, map[string]bool{})
	if errors.Is(err, errNotFound) {
		f.sessionDeleted(root)
		return
	}
	if err != nil {
		f.r.host.Logf("opencode: read the approvals and questions of conversation %s: %v", root, err)
		return
	}
	clear(t.asks)
	clear(t.forms)
	for _, a := range asks {
		if !f.approve(callCtx, root, a) {
			t.asks[a.ID] = a.detail()
		}
	}
	for _, q := range forms {
		t.forms[q.ID] = q.Title
	}
	switch {
	case len(t.asks) > 0 || len(t.forms) > 0:
		f.waiting(root, t)
	case running[root]:
		t.running = true
		f.status(root, harness.TurnRunning, nil, true)
	case t.running || inTurn(session.State):
		f.settle(callCtx, root, t)
	}
}

func (f *follower) reconcileCompacts(ctx context.Context, pendingCompacts map[string]pendingCompaction, running map[string]bool) {
	for conv, pending := range pendingCompacts {
		if running[conv] {
			continue
		}
		callCtx, cancel := context.WithTimeout(ctx, serverCallLimit)
		last, found, err := f.at.last(callCtx, conv, "compaction")
		cancel()
		settled, ok := f.r.compactedIf(conv, pending.input)
		if !ok {
			continue
		}
		target := cmp.Or(f.holder(conv), settled.session)
		if target == "" {
			continue
		}
		f.r.host.Events().Compacting(harness.FromSession(target), false, "")
		if err == nil && found && last.ID == messageID(settled.input) {
			f.r.host.Events().Compaction(target, harness.Compaction{Input: settled.input, Result: harness.Compacted})
			continue
		}
		reason := "OpenCode's event stream reconnected after compaction without reporting its outcome"
		if err != nil && !errors.Is(err, errNotFound) {
			reason = err.Error()
		}
		f.r.host.Events().Compaction(target, harness.Compaction{Input: settled.input, Result: harness.CompactionFailed, Reason: reason})
	}
}

// settle reports how root's turn ended while the follower was away, from the conversation's last end. A turn whose
// tool never returned and that has no end was cut short by its server.
func (f *follower) settle(ctx context.Context, root string, t *turn) {
	t.running = false
	f.dropCallsFor(root)
	f.usage(ctx, root, root)
	end, ended, err := f.at.last(ctx, root, "idle")
	var reply, userMsg, synthMsg serverMessage
	var replied, hasUser, hasSynth bool
	if err == nil {
		reply, replied, err = f.at.last(ctx, root, "assistant")
	}
	if err == nil {
		userMsg, hasUser, err = f.at.last(ctx, root, "user")
	}
	if err == nil {
		synthMsg, hasSynth, err = f.at.last(ctx, root, "synthetic")
	}
	latestPromptAt := int64(0)
	if hasUser && userMsg.Time.Created > latestPromptAt {
		latestPromptAt = userMsg.Time.Created
	}
	if hasSynth && synthMsg.ID != instructionsID(root) && synthMsg.Time.Created > latestPromptAt {
		latestPromptAt = synthMsg.Time.Created
	}
	latestActivity := latestPromptAt
	if replied && reply.Time.Created > latestActivity {
		latestActivity = reply.Time.Created
	}
	switch {
	case err != nil:
	case latestActivity > 0 && (!ended || end.Time.Created < latestActivity):
		end = serverMessage{Outcome: "cut short"}
	case !ended:
		end = serverMessage{Outcome: "succeeded"}
	}
	if replied && reply.Time.Created >= latestPromptAt {
		t.said = reply.reply()
	} else {
		t.said = ""
	}
	if err != nil {
		f.r.host.Logf("opencode: read how conversation %s's turn ended: %v", root, err)
		f.status(root, harness.TurnUnknown, nil, true)
		return
	}
	holder := f.holder(root)
	switch end.Outcome {
	case "succeeded":
		said := t.said
		f.status(root, harness.TurnEnded, &said, true)
		if holder != "" {
			f.r.host.Events().Replied(holder)
		}
	case "failed":
		f.report(root, harness.TurnEvent{Turn: harness.TurnFailed, Inferred: true, Detail: end.Error.String()})
		f.status(root, harness.TurnEnded, nil, true)
	case "interrupted":
		f.report(root, harness.TurnEvent{Turn: harness.TurnAborted, Inferred: true, Detail: "OpenCode stopped the turn"})
		f.status(root, harness.TurnEnded, nil, true)
	default:
		f.report(root, harness.TurnEvent{Turn: harness.TurnAborted, Inferred: true, Detail: "OpenCode's server stopped during the turn; nothing it was doing was run again"})
		f.status(root, harness.TurnEnded, nil, true)
	}
	if holder != "" {
		f.r.host.Events().Compaction(holder, harness.Compaction{Result: harness.CompactionReady})
	}
	t.said = ""
}

// serverGone ends every turn the stopped server held: a tool waiting on an approval will never run.
func (f *follower) serverGone() {
	if !f.s.isCurrentGen(f.gen) {
		return
	}
	for root, t := range f.turns {
		if !f.s.isCurrentGen(f.gen) {
			return
		}
		if !t.running && len(t.asks) == 0 && len(t.forms) == 0 {
			continue
		}
		f.report(root, harness.TurnEvent{Turn: harness.TurnAborted, Inferred: true, Detail: "OpenCode's server stopped during the turn; nothing it was doing was run again"})
		f.ended(root, t, false)
	}
	if !f.s.isCurrentGen(f.gen) {
		return
	}
	for root, pending := range f.r.takeProfileCompacts(f.s.profile) {
		if target := cmp.Or(f.holder(root), pending.session); target != "" {
			f.r.host.Events().Compacting(harness.FromSession(target), false, "")
			f.r.host.Events().Compaction(target, harness.Compaction{
				Input:  pending.input,
				Result: harness.CompactionFailed,
				Reason: "OpenCode's server stopped during compaction",
			})
		}
	}
}

func inTurn(state protocol.SessionState) bool {
	switch state {
	case protocol.SessionStateWorking, protocol.SessionStatePendingApproval, protocol.SessionStateUnknown:
		return true
	}
	return false
}
