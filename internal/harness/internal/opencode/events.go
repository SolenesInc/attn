package opencode

import (
	"bufio"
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
	r  *runtime
	s  *server
	at endpoint

	parents map[string]string
	turns   map[string]*turn
	queued  map[string]queuedItem
	calls   map[string]toolCall
}

// turn is what attn knows of a root conversation's turn.
type turn struct {
	running bool
	said    string
	asks    map[string]string
	forms   map[string]string
}

type queuedItem struct {
	conversation string
	kind         string
	text         string
}

type toolCall struct {
	name  string
	input json.RawMessage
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
func (r *runtime) follow(ctx context.Context, s *server, at endpoint) {
	f := &follower{r: r, s: s, at: at, parents: map[string]string{}, turns: map[string]*turn{}, queued: map[string]queuedItem{}, calls: map[string]toolCall{}}
	for {
		err := f.stream(ctx)
		if ctx.Err() != nil {
			return
		}
		if current, up := s.endpoint(); !up || current.URL != at.URL || current.Password != at.Password {
			f.serverGone()
			return
		}
		r.host.Logf("opencode: the event stream of profile %s's server ended (%v); connecting again", s.profile, err)
		select {
		case <-ctx.Done():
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
			f.r.host.Logf("opencode: an event of profile %s's server does not parse: %v", f.s.profile, err)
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
	if e.Type == "server.connected" {
		f.reconcile(ctx)
		return
	}
	var d eventData
	if json.Unmarshal(e.Data, &d) != nil {
		return
	}
	if e.Type == "form.created" {
		d.SessionID, d.ID, d.Title = d.Form.SessionID, d.Form.ID, d.Form.Title
	}
	if d.SessionID == "" {
		return
	}
	if e.Type == "session.created" && d.ParentID != "" {
		f.parents[d.SessionID] = d.ParentID
	}
	root, ok := f.root(ctx, d.SessionID)
	if !ok {
		return
	}
	isRoot := root == d.SessionID
	t := f.turn(root)
	switch e.Type {
	case "session.execution.started":
		if isRoot {
			t.running, t.said = true, ""
			f.status(root, harness.TurnRunning, nil, false)
		}
	case "session.execution.succeeded":
		f.usage(ctx, root, d.SessionID)
		if isRoot {
			f.ended(root, t, true)
		}
	case "session.execution.failed":
		f.usage(ctx, root, d.SessionID)
		if isRoot {
			f.report(root, harness.TurnEvent{Turn: harness.TurnFailed, Detail: d.Error.String()})
			f.ended(root, t, false)
		}
	case "session.execution.interrupted":
		f.usage(ctx, root, d.SessionID)
		if isRoot {
			f.report(root, harness.TurnEvent{Turn: harness.TurnAborted, Detail: "OpenCode stopped the turn (" + d.Reason + ")"})
			f.ended(root, t, false)
		}
	case "session.text.ended":
		if isRoot {
			t.said = d.Text
		}
	case "permission.asked":
		var asked permission
		if json.Unmarshal(e.Data, &asked) != nil || f.approve(ctx, root, asked) {
			return
		}
		t.asks[asked.ID] = asked.detail()
		f.waiting(root, t)
	case "permission.replied":
		delete(t.asks, d.RequestID)
		f.waiting(root, t)
	case "form.created":
		t.forms[d.ID] = d.Title
		f.waiting(root, t)
	case "form.replied", "form.cancelled":
		delete(t.forms, d.ID)
		f.waiting(root, t)
	case "session.renamed":
		if holder := f.holder(root); isRoot && holder != "" && strings.TrimSpace(d.Title) != "" {
			f.r.host.Events().Named(holder, strings.TrimSpace(d.Title))
		}
	case "session.inbox.enqueued":
		f.queued[d.InboxID] = queuedItem{conversation: d.SessionID, kind: d.Item.Type, text: d.Item.Payload.Text}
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
		if holder := f.holder(root); isRoot && holder != "" {
			f.r.host.Events().Compacting(harness.FromSession(holder), false, d.Reason)
			if input, asked := f.r.compacted(root); asked {
				c := harness.Compaction{Input: input, Result: harness.Compacted}
				if e.Type == "session.compaction.failed" {
					c.Result, c.Reason = harness.CompactionFailed, d.Error.String()
				}
				f.r.host.Events().Compaction(holder, c)
			}
		}
	case "session.tool.input.started":
		f.calls[d.ID] = toolCall{name: d.Name}
	case "session.tool.called":
		call := f.calls[d.ID]
		call.input = d.Input
		f.calls[d.ID] = call
	case "session.tool.failed":
		delete(f.calls, d.ID)
	case "session.tool.success":
		call := f.calls[d.ID]
		delete(f.calls, d.ID)
		f.edited(root, call)
	case "session.deleted":
		delete(f.turns, d.SessionID)
		delete(f.parents, d.SessionID)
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
		f.r.host.Logf("opencode: read conversation %s of profile %s: %v", id, f.s.profile, err)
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

func (f *follower) pending(ctx context.Context, conversation string) ([]permission, error) {
	asks, err := f.at.permissions(ctx, conversation)
	if err != nil {
		return nil, err
	}
	children, err := f.at.sessions(ctx, url.Values{"parentID": {conversation}})
	if err != nil {
		return nil, err
	}
	for _, child := range children {
		theirs, err := f.pending(ctx, child.ID)
		if err != nil {
			return nil, err
		}
		asks = append(asks, theirs...)
	}
	return asks, nil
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
	if !answered {
		f.status(root, harness.TurnEnded, nil, false)
		return
	}
	f.status(root, harness.TurnEnded, &said, false)
	if holder := f.holder(root); holder != "" {
		f.r.host.Events().Replied(holder)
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

func (f *follower) edited(root string, call toolCall) {
	if call.name != "write" && call.name != "edit" {
		return
	}
	var input struct {
		Path string `json:"path"`
	}
	holder := f.holder(root)
	if holder == "" || json.Unmarshal(call.input, &input) != nil || input.Path == "" {
		return
	}
	path := input.Path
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
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	running, err := f.at.active(ctx)
	if err != nil {
		f.r.host.Logf("opencode: read the running turns of profile %s's server: %v", f.s.profile, err)
		return
	}
	for _, session := range f.r.host.Sessions().List() {
		if session.ProfileID != f.s.profile || !f.r.launched(session.ID) || f.r.host.Sessions().Remote(session.ID) {
			continue
		}
		root := f.r.host.Sessions().Conversation(session.ID)
		if root == "" {
			continue
		}
		f.parents[root] = ""
		t := f.turn(root)
		asks, err := f.pending(ctx, root)
		if errors.Is(err, errNotFound) {
			continue
		}
		if err != nil {
			f.r.host.Logf("opencode: read the approvals of conversation %s: %v", root, err)
			continue
		}
		forms, err := f.at.forms(ctx, root)
		if err != nil {
			f.r.host.Logf("opencode: read the questions of conversation %s: %v", root, err)
			continue
		}
		clear(t.asks)
		clear(t.forms)
		for _, a := range asks {
			if !f.approve(ctx, root, a) {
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
			f.settle(ctx, root, t)
		}
	}
}

// settle reports how root's turn ended while the follower was away, from the conversation's last end. A turn whose
// tool never returned and that has no end was cut short by its server.
func (f *follower) settle(ctx context.Context, root string, t *turn) {
	t.running = false
	f.usage(ctx, root, root)
	end, ended, err := f.at.last(ctx, root, "idle")
	var reply serverMessage
	replied := false
	if err == nil {
		reply, replied, err = f.at.last(ctx, root, "assistant")
	}
	switch {
	case err != nil:
	case replied && (!ended || end.Time.Created < reply.Time.Created):
		end = serverMessage{Outcome: "cut short"}
	case !ended:
		end = serverMessage{Outcome: "succeeded"}
	}
	t.said = reply.reply()
	if err != nil {
		f.r.host.Logf("opencode: read how conversation %s's turn ended: %v", root, err)
		f.status(root, harness.TurnUnknown, nil, true)
		return
	}
	switch end.Outcome {
	case "succeeded":
		said := t.said
		f.status(root, harness.TurnEnded, &said, true)
	case "failed":
		f.report(root, harness.TurnEvent{Turn: harness.TurnFailed, Inferred: true, Detail: end.Error.String()})
		f.status(root, harness.TurnEnded, nil, true)
	default:
		f.report(root, harness.TurnEvent{Turn: harness.TurnAborted, Inferred: true, Detail: "OpenCode's server stopped during the turn; nothing it was doing was run again"})
		f.status(root, harness.TurnEnded, nil, true)
	}
	t.said = ""
}

// serverGone ends every turn the stopped server held: a tool waiting on an approval will never run.
func (f *follower) serverGone() {
	for root, t := range f.turns {
		if !t.running && len(t.asks) == 0 && len(t.forms) == 0 {
			continue
		}
		f.report(root, harness.TurnEvent{Turn: harness.TurnAborted, Inferred: true, Detail: "OpenCode's server stopped during the turn; nothing it was doing was run again"})
		f.ended(root, t, false)
	}
}

func inTurn(state protocol.SessionState) bool {
	switch state {
	case protocol.SessionStateWorking, protocol.SessionStatePendingApproval, protocol.SessionStateUnknown:
		return true
	}
	return false
}
