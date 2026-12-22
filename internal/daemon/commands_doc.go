package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	posixpath "path"
	"path/filepath"
	"slices"
	"strings"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

const agentEditActivity = "Doc edit"

type agentEditPolicy string

const (
	agentEditsSuggestAll     agentEditPolicy = "suggest_all"
	agentEditsSuggestOnYours agentEditPolicy = "suggest_on_yours"
	agentEditsApplyAll       agentEditPolicy = "apply_all"
)

func parseAgentEditPolicy(value string) (agentEditPolicy, error) {
	switch policy := agentEditPolicy(strings.ToLower(strings.TrimSpace(value))); policy {
	case "":
		return agentEditsSuggestOnYours, nil
	case agentEditsSuggestAll, agentEditsSuggestOnYours, agentEditsApplyAll:
		return policy, nil
	}
	return "", fmt.Errorf("%s is suggest_all, suggest_on_yours or apply_all, not %q", setting.NotebookAgentEdits.Key, value)
}

func (d *Daemon) agentEditPolicy() agentEditPolicy {
	policy, err := parseAgentEditPolicy(d.store.GetSetting(setting.NotebookAgentEdits.Key))
	if err != nil {
		return agentEditsSuggestOnYours
	}
	return policy
}

func (p agentEditPolicy) holds(doc *livedoc.Document, start, end int) bool {
	switch p {
	case agentEditsApplyAll:
		return false
	case agentEditsSuggestAll:
		return true
	}
	return doc.HoldsUserText(start, end)
}

func (d *Daemon) docCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"doc read":    command.Typed(d.runDocRead),
		"doc edit":    command.Typed(d.runDocEdit),
		"doc patch":   command.Typed(d.runDocPatch),
		"doc comment": command.Typed(d.runDocComment),
		"doc reply":   command.Typed(d.runDocReply),
		"doc threads": command.Typed(d.runDocThreads),
	}
}

func (d *Daemon) callerDirectory(c command.Caller) string {
	if c.Directory != "" {
		return c.Directory
	}
	if c.Session != "" {
		scope := c.Profile
		if scope == "" {
			scope, _ = d.store.SessionProfileID(c.Session)
		}
		if row := d.profileStore(scope).GetSession(c.Session); row != nil {
			return row.Directory
		}
	}
	return ""
}

func collabIncludes(collab *livedoc.Collab, profileID string, sessionID protocol.SessionID) bool {
	if collab == nil || !collab.Active || collab.ProfileID != profileID || sessionID == "" {
		return false
	}
	target := string(sessionID)
	return slices.ContainsFunc(collab.Collaborators, func(a livedoc.Author) bool {
		return a.SessionID == target
	})
}

func notCollaboratorRefusal(rawPath string) error {
	return command.Refuse(command.CodeNotCollaborator, "this session is not invited to an active Collab session on %s", rawPath)
}

func decodeStoredCollab(row store.LiveDocCollabRow) *livedoc.Collab {
	var current *livedoc.Collab
	parse := func(raw json.RawMessage) {
		if len(raw) == 0 || string(raw) == "null" {
			current = nil
			return
		}
		var next livedoc.Collab
		if err := json.Unmarshal(raw, &next); err == nil {
			current = &next
		}
	}
	parse(row.WrittenCollab)
	for _, op := range row.CollabOps {
		parse(op)
	}
	return current
}

func (d *Daemon) activeDocCollab(backing docBacking) *livedoc.Collab {
	cached, gen := d.liveDocs.collabFor(backing.Key())
	if cached != nil {
		return cached
	}
	row, found, err := d.store.LiveDocCollab(backing.Key())
	if err != nil || !found {
		return nil
	}
	collab := decodeStoredCollab(row)
	if collab == nil || !collab.Active {
		return nil
	}
	d.liveDocs.setCollabIfGen(backing, collab, gen)
	return cloneCollab(collab)
}

func (d *Daemon) hydrateCollabs() {
	if d.liveDocs.isCollabsHydrated() {
		return
	}
	rows, err := d.store.ListCollabLiveDocs()
	if err != nil {
		d.logf("live documents: hydrate collabs: %v", err)
		return
	}
	entries := make(map[string]collabIndexEntry, len(rows))
	for _, row := range rows {
		collab := decodeStoredCollab(row)
		if collab == nil || !collab.Active {
			continue
		}
		backing, ok := d.backingFromStoredKey(collab.ProfileID, row.Path)
		if !ok {
			continue
		}
		entries[backing.Key()] = collabIndexEntry{backing: backing, collab: *cloneCollab(collab)}
	}
	d.liveDocs.finishCollabHydrate(entries)
}

func (d *Daemon) resolveCallerCollabDoc(c command.Caller, rawPath string) (docBacking, string, error) {
	sessionID := protocol.TrimID(c.Session)
	if sessionID == "" {
		return nil, "", notCollaboratorRefusal(rawPath)
	}
	profileID := c.Profile
	if profileID == "" {
		profileID, _ = d.store.SessionProfileID(sessionID)
	}
	session := d.profileStore(profileID).GetSession(sessionID)
	if session == nil {
		return nil, "", notCollaboratorRefusal(rawPath)
	}
	profileID = session.ProfileID
	callerHost := d.machineFor(protocol.Deref(session.Host)).Outpost()
	if backing, err := d.resolveDocBacking(profileID, callerHost, rawPath, d.callerDirectory(c)); err == nil {
		if collabIncludes(d.activeDocCollab(backing), profileID, sessionID) {
			return backing, profileID, nil
		}
	}
	d.hydrateCollabs()
	matches := d.liveDocs.findCollabsForSession(profileID, sessionID, rawPath)
	if len(matches) == 1 {
		return matches[0], profileID, nil
	}
	if len(matches) > 1 {
		return nil, "", fmt.Errorf("%s matches multiple active Collab documents for this session", rawPath)
	}
	return nil, "", notCollaboratorRefusal(rawPath)
}

func (d *Daemon) runDocEdit(ctx context.Context, c command.Caller, a command.DocEditArgs) (any, error) {
	if a.Old == "" {
		return nil, command.Usage("{old} is required")
	}
	if a.New == nil {
		return nil, command.Usage("{new} is required")
	}
	if attndoc.IsAttnDocPath(a.Path) {
		return d.runAttnDocEdit(ctx, c, a)
	}
	mode := strings.ToLower(strings.TrimSpace(a.Mode))
	if mode != "" && mode != "policy" && mode != "suggest" {
		return nil, command.Usage("{mode} must be policy or suggest, not %q", a.Mode)
	}
	backing, profileID, err := d.resolveCallerCollabDoc(c, a.Path)
	if err != nil {
		return nil, err
	}
	author := d.sessionAuthor(c.Session)
	result := protocol.DocEditResult{Path: backing.Display(), Outcome: "applied"}
	expectedStamp := strings.TrimSpace(a.Stamp)
	hash, _, err := d.changeLiveDocBackingForAgent(backing, true, !a.DryRun, func(ld *liveDoc) error {
		if !collabIncludes(ld.doc.Collab, profileID, c.Session) {
			return notCollaboratorRefusal(a.Path)
		}
		if expectedStamp != "" {
			currentStamp := attndoc.StampBytes([]byte(ld.doc.Text))
			if currentStamp != expectedStamp {
				return command.Refuse(command.CodeStaleStamp, "%s changed (stamp %s, expected %s)", backing.Display(), currentStamp, expectedStamp)
			}
		}
		if a.DryRun {
			start, findErr := uniquePassage(ld.doc.Text, a.Old, ld.backing.Display())
			if findErr != nil {
				return findErr
			}
			end := start + len(a.Old)
			nextText := ld.doc.Text[:start] + protocol.Deref(a.New) + ld.doc.Text[end:]
			result.Outcome = "dry_run"
			result.DryRun = protocol.Ptr(true)
			result.Stamp = protocol.Ptr(attndoc.StampBytes([]byte(nextText)))
			result.Preview = protocol.Ptr(nextText)
			return nil
		}
		policy, parseErr := parseAgentEditPolicy(ld.doc.Collab.Policy)
		if parseErr != nil {
			policy = d.agentEditPolicy()
		}
		if mode == "suggest" {
			policy = agentEditsSuggestAll
		}
		suggestion, editErr := ld.agentEdit(a.Old, protocol.Deref(a.New), strings.TrimSpace(a.Note), author, policy)
		if suggestion != "" {
			result.Outcome, result.Suggestion = "suggested", protocol.Ptr(suggestion)
		} else if editErr == nil {
			result.Stamp = protocol.Ptr(attndoc.StampBytes([]byte(ld.doc.Text)))
		}
		return editErr
	})
	if err := wrapDocCommandError("doc edit", err); err != nil {
		return nil, err
	}
	if a.DryRun {
		return result, nil
	}
	if result.Outcome == "applied" {
		result.Hash = protocol.Ptr(hash)
	}
	d.profileStore(profileID).RecordFileActivity(store.FileActivity{
		ProfileID: profileID,
		Host:      d.machineFor(backing.Host()).ID(),
		Path:      backing.Path(),
		Source:    store.FileActivitySourceEdited,
		SessionID: c.Session,
		At:        d.clock.Wall(),
	})
	return result, nil
}

func (d *Daemon) runDocComment(_ context.Context, c command.Caller, a command.DocCommentArgs) (any, error) {
	text := strings.TrimSpace(a.Text)
	if text == "" {
		return nil, command.Usage("{text} is required")
	}
	kind := strings.ToLower(strings.TrimSpace(a.Kind))
	if kind == "" {
		kind = livedoc.ThreadKindComment
	} else if kind != livedoc.ThreadKindComment && kind != livedoc.ThreadKindQuestion {
		return nil, command.Usage("{kind} must be comment or question, not %q", a.Kind)
	}
	backing, profileID, err := d.resolveCallerCollabDoc(c, a.Path)
	if err != nil {
		return nil, err
	}
	author := d.sessionAuthor(c.Session)
	result := protocol.DocCommentResult{Path: backing.Display()}
	_, _, err = d.changeLiveDocBackingForAgent(backing, true, false, func(ld *liveDoc) error {
		if !collabIncludes(ld.doc.Collab, profileID, c.Session) {
			return notCollaboratorRefusal(a.Path)
		}
		start, end, anchored := 0, 0, false
		if a.Quote != "" {
			idx, findErr := uniquePassage(ld.doc.Text, a.Quote, ld.backing.Display())
			if findErr != nil {
				return findErr
			}
			start, end, anchored = idx, idx+len(a.Quote), true
		}
		thread := livedoc.Thread{
			ID:    "t-" + uuid.NewString()[:8],
			Start: start,
			End:   end,
			Quote: a.Quote,
			Kind:  kind,
			Messages: []livedoc.ThreadMessage{{
				ID:        uuid.NewString(),
				Author:    author,
				Text:      text,
				CreatedAt: d.clock.Wall().UTC(),
			}},
		}
		if seqErr := ld.sequence(liveDocEntry{Kind: liveDocThreadOpen, Thread: &thread}, liveDocDaemonClient); seqErr != nil {
			return seqErr
		}
		result.ThreadID = thread.ID
		result.Anchored = anchored
		return nil
	})
	if err := wrapDocCommandError("doc comment", err); err != nil {
		return nil, err
	}
	return result, nil
}

func (d *Daemon) runDocReply(_ context.Context, c command.Caller, a command.DocReplyArgs) (any, error) {
	threadID := strings.TrimSpace(a.ThreadID)
	text := strings.TrimSpace(a.Text)
	if threadID == "" {
		return nil, command.Usage("{thread_id} is required")
	}
	if text == "" {
		return nil, command.Usage("{text} is required")
	}
	backing, profileID, err := d.resolveCallerCollabDoc(c, a.Path)
	if err != nil {
		return nil, err
	}
	author := d.sessionAuthor(c.Session)
	msg := livedoc.ThreadMessage{
		ID:        uuid.NewString(),
		Author:    author,
		Text:      text,
		CreatedAt: d.clock.Wall().UTC(),
	}
	result := protocol.DocReplyResult{Path: backing.Display(), ThreadID: threadID, MessageID: msg.ID}
	_, _, err = d.changeLiveDocBackingForAgent(backing, true, false, func(ld *liveDoc) error {
		if !collabIncludes(ld.doc.Collab, profileID, c.Session) {
			return notCollaboratorRefusal(a.Path)
		}
		idx := slices.IndexFunc(ld.doc.Threads, func(t livedoc.Thread) bool { return t.ID == threadID })
		if idx < 0 || !threadHasVisibleMessages(ld.doc.Threads[idx], ld.publishing) {
			return command.Refuse(command.CodeThreadNotFound, "no thread %s in %s", threadID, ld.backing.Display())
		}
		resolved := a.Resolve
		if seqErr := ld.sequence(liveDocEntry{
			Kind:     liveDocThreadReply,
			ThreadID: threadID,
			Message:  &msg,
			Resolved: &resolved,
		}, liveDocDaemonClient); seqErr != nil {
			return seqErr
		}
		result.Resolved = ld.doc.Threads[idx].Resolved
		return nil
	})
	if err := wrapDocCommandError("doc reply", err); err != nil {
		return nil, err
	}
	return result, nil
}

func (d *Daemon) runDocThreads(_ context.Context, c command.Caller, a command.DocThreadsArgs) (any, error) {
	backing, profileID, err := d.resolveCallerCollabDoc(c, a.Path)
	if err != nil {
		return nil, err
	}
	result := protocol.DocThreadsResult{
		Path:          backing.Display(),
		Collaborators: []protocol.LiveDocAuthor{},
		Threads:       []protocol.LiveDocThread{},
	}
	populate := func(doc *livedoc.Document, publishing map[string]bool) error {
		if !collabIncludes(doc.Collab, profileID, c.Session) {
			return notCollaboratorRefusal(a.Path)
		}
		result.Policy = doc.Collab.Policy
		result.Collaborators = recoded[[]protocol.LiveDocAuthor](doc.Collab.Collaborators)
		published := make([]livedoc.Thread, 0, len(doc.Threads))
		for _, t := range doc.Threads {
			if t.Resolved && !a.IncludeResolved {
				continue
			}
			msgs := make([]livedoc.ThreadMessage, 0, len(t.Messages))
			for _, m := range t.Messages {
				if isThreadMessageVisible(m, publishing) {
					msgs = append(msgs, m)
				}
			}
			if len(msgs) == 0 {
				continue
			}
			t.Messages = msgs
			published = append(published, t)
		}
		result.Threads = recoded[[]protocol.LiveDocThread](published)
		return nil
	}
	var readErr error
	if !d.withOpenLiveDocBacking(backing, func(ld *liveDoc) {
		readErr = populate(ld.doc, ld.publishing)
	}) {
		row, found, storeErr := d.store.LiveDoc(backing.Key())
		if storeErr != nil {
			return nil, wrapDocCommandError("doc threads", storeErr)
		}
		if !found {
			return nil, notCollaboratorRefusal(a.Path)
		}
		doc, _, _, _, _, _, decodeErr := decodeLiveDocRow(row)
		if decodeErr != nil {
			return nil, wrapDocCommandError("doc threads", decodeErr)
		}
		readErr = populate(doc, nil)
	}
	if err := wrapDocCommandError("doc threads", readErr); err != nil {
		return nil, err
	}
	return result, nil
}

func isThreadMessageVisible(m livedoc.ThreadMessage, publishing map[string]bool) bool {
	return !m.Pending || publishing[m.ID]
}

func threadHasVisibleMessages(t livedoc.Thread, publishing map[string]bool) bool {
	return slices.ContainsFunc(t.Messages, func(m livedoc.ThreadMessage) bool {
		return isThreadMessageVisible(m, publishing)
	})
}

func wrapDocCommandError(name string, err error) error {
	if err == nil {
		return nil
	}
	var refusal *command.Refusal
	if errors.As(err, &refusal) {
		return refusal
	}
	return errors.New(name + ": " + err.Error())
}

func uniquePassage(text, needle, display string) (int, error) {
	start := strings.Index(text, needle)
	switch {
	case start < 0:
		return -1, command.Refuse(command.CodePassageNotFound, "%s does not hold the passage", display)
	case strings.Contains(text[start+1:], needle):
		return -1, command.Refuse(command.CodePassageNotUnique, "%s holds the passage more than once", display)
	}
	return start, nil
}

func (ld *liveDoc) agentEdit(old, replacement, note string, author livedoc.Author, policy agentEditPolicy) (string, error) {
	start, err := uniquePassage(ld.doc.Text, old, ld.backing.Display())
	if err != nil {
		return "", err
	}
	end := start + len(old)
	if policy.holds(ld.doc, start, end) {
		s := livedoc.Suggestion{
			ID: uuid.NewString(), Edit: uuid.NewString(), Author: author,
			Note: note, Start: start, End: end, Asked: old, State: livedoc.SuggestionReady,
			Alternatives: []string{replacement}, Mode: livedoc.SuggestionReplace,
		}
		return s.ID, ld.sequence(liveDocEntry{Kind: liveDocSuggest, Suggestion: &s}, liveDocDaemonClient)
	}
	splices := livedoc.Diff(old, replacement)
	for i := range splices {
		splices[i].At += start
	}
	op := livedoc.Op{ID: uuid.NewString(), Base: ld.rev, Client: liveDocDaemonClient, Splices: splices}
	edit := livedoc.Edit{ID: uuid.NewString(), Author: author, Activity: agentEditActivity, At: stepclock.Process().Wall()}
	return "", ld.sequence(liveDocEntry{Kind: liveDocSplices, Op: &op, Edit: &edit}, liveDocDaemonClient)
}

func wireHost(host string) *string {
	if host == "" {
		return nil
	}
	return protocol.Ptr(host)
}

func (d *Daemon) handleDocCollabGet(client *wsClient, msg *protocol.DocCollabGetMessage) {
	profileID := client.selectedProfile()
	rawHost := strings.TrimSpace(protocol.Deref(msg.Host))
	rawPath := strings.TrimSpace(msg.Path)
	trusted := client.isTrustedAppClient()
	d.life.Go("handleDocCollabGet", func() {
		fail := func(err error) {
			d.sendToClient(client, protocol.DocCollabResultMessage{
				Event:     protocol.EventDocCollabResult,
				RequestID: msg.RequestID,
				Ok:        false,
				Path:      msg.Path,
				Host:      wireHost(rawHost),
				Error:     protocol.Ptr(err.Error()),
			})
		}
		if (rawHost != "" || filepath.IsAbs(rawPath)) && !trusted {
			fail(errors.New("document collab lookup requires the authenticated attn app client"))
			return
		}
		backing, err := d.resolveDocBacking(profileID, rawHost, rawPath, "")
		if err != nil {
			fail(err)
			return
		}
		if !trusted && !backing.IsNotebook() {
			fail(errors.New("document collab lookup requires the authenticated attn app client"))
			return
		}
		collab := livedoc.Collab{Active: false}
		if active := d.activeDocCollab(backing); active != nil && active.ProfileID == profileID {
			collab = *active
		}
		wire := recoded[protocol.LiveDocCollab](collab)
		d.sendToClient(client, protocol.DocCollabResultMessage{
			Event:     protocol.EventDocCollabResult,
			RequestID: msg.RequestID,
			Ok:        true,
			Path:      backing.Path(),
			Host:      wireHost(backing.Host()),
			Collab:    &wire,
		})
	})
}

func (d *Daemon) handleDocCollabSet(client *wsClient, msg *protocol.DocCollabSetMessage) {
	profileID := client.selectedProfile()
	rawHost := protocol.Deref(msg.Host)
	trusted := client.isTrustedAppClient()
	d.life.Go("handleDocCollabSet", func() {
		fail := func(err error) {
			d.sendToClient(client, protocol.DocCollabResultMessage{
				Event:     protocol.EventDocCollabResult,
				RequestID: msg.RequestID,
				Ok:        false,
				Path:      msg.Path,
				Host:      wireHost(rawHost),
				Error:     protocol.Ptr(err.Error()),
			})
		}
		if !trusted {
			fail(errors.New("document collab requires the authenticated attn app client"))
			return
		}
		backing, err := d.resolveDocBacking(profileID, rawHost, msg.Path, "")
		if err != nil {
			fail(err)
			return
		}
		next := livedoc.Collab{Active: msg.Active}
		if msg.Active {
			policyStr := strings.TrimSpace(protocol.Deref(msg.Policy))
			policy := d.agentEditPolicy()
			if policyStr != "" {
				parsed, parseErr := parseAgentEditPolicy(policyStr)
				if parseErr != nil {
					fail(parseErr)
					return
				}
				policy = parsed
			}
			seen := map[protocol.SessionID]bool{}
			authors := make([]livedoc.Author, 0, len(msg.Collaborators))
			ps := d.profileStore(profileID)
			for _, raw := range msg.Collaborators {
				sid := protocol.TrimID(raw)
				if sid == "" || seen[sid] {
					continue
				}
				row := ps.GetSession(sid)
				if row == nil {
					fail(fmt.Errorf("session %s is not open in this profile", sid))
					return
				}
				seen[sid] = true
				authors = append(authors, d.sessionAuthor(sid))
			}
			if len(authors) == 0 {
				fail(errors.New("invite at least one session to start collab"))
				return
			}
			next.ProfileID = profileID
			next.Policy = string(policy)
			next.Collaborators = authors
		}
		openDoc := msg.Active
		if !openDoc {
			existsInStore, storeErr := d.store.HasLiveDoc(backing.Key())
			if storeErr != nil {
				fail(storeErr)
				return
			}
			openDoc = existsInStore
		}
		var newlyInvited []protocol.SessionID
		flushedHash, found, err := d.changeLiveDocBackingForAgent(backing, openDoc, !msg.Active, func(ld *liveDoc) error {
			if ld.doc.Collab != nil && ld.doc.Collab.Active && ld.doc.Collab.ProfileID != profileID {
				return errors.New("another profile is already collaborating on this document")
			}
			prev := map[string]bool{}
			if ld.doc.Collab != nil && ld.doc.Collab.Active {
				for _, a := range ld.doc.Collab.Collaborators {
					prev[a.SessionID] = true
				}
			}
			if next.Active {
				for _, a := range next.Collaborators {
					if !prev[a.SessionID] {
						newlyInvited = append(newlyInvited, protocol.SessionID(a.SessionID))
					}
				}
			}
			copyCollab := next
			return ld.sequence(liveDocEntry{Kind: liveDocCollab, Collab: &copyCollab}, liveDocDaemonClient)
		})
		if err != nil && !msg.Active && strings.HasSuffix(err.Error(), " does not exist") {
			err = nil
			found = false
		}
		if err != nil {
			fail(err)
			return
		}
		if !found && !msg.Active {
			d.liveDocs.setCollab(backing, nil)
		}
		var hashPtr *string
		if !msg.Active && found && flushedHash != "" {
			hashPtr = protocol.Ptr(flushedHash)
		}
		wire := recoded[protocol.LiveDocCollab](next)
		d.sendToClient(client, protocol.DocCollabResultMessage{
			Event:     protocol.EventDocCollabResult,
			RequestID: msg.RequestID,
			Ok:        true,
			Path:      backing.Path(),
			Host:      wireHost(backing.Host()),
			Collab:    &wire,
			Hash:      hashPtr,
		})
		d.broadcastDocCollabChanged(profileID, backing, wire, hashPtr)
		if len(newlyInvited) > 0 {
			invite := d.formatCollabInvite(backing, next.Policy)
			for _, sid := range newlyInvited {
				d.placeDelivery(d.life.Context(), sid, sessionmonitor.ComposedInput("doc-collab-"+uuid.NewString(), invite))
			}
		}
	})
}

func (d *Daemon) broadcastDocCollabChanged(profileID string, backing docBacking, collab protocol.LiveDocCollab, hash *string) {
	if d.wsHub == nil {
		return
	}
	msg := protocol.DocCollabChangedMessage{
		Event:  protocol.EventDocCollabChanged,
		Path:   backing.Path(),
		Host:   wireHost(backing.Host()),
		Collab: collab,
		Hash:   hash,
	}
	d.wsHub.ForEachClient(func(client *wsClient) {
		if client.isTrustedAppClient() && client.selectedProfile() == profileID {
			d.sendToClient(client, msg)
		}
	})
}

func (d *Daemon) formatCollabInvite(backing docBacking, policy string) string {
	location := backing.Path()
	if backing.Host() != "" {
		location = fmt.Sprintf("%s (on %s)", backing.Path(), d.outpostName(backing.Host()))
	}
	return fmt.Sprintf(
		"Invited you to collaborate on %s (edit policy: %s).\nUse `doc_edit` (optional `note` and `mode: \"suggest\"`), `doc_comment`, `doc_reply`, and `doc_threads` while Collab is active. Wait for directions or check `doc_threads` when ready.",
		location,
		policy,
	)
}

type pendingDocItem struct {
	threadID   string
	quote      string
	orphan     bool
	messageIDs []string
	texts      []string
}

func (ld *liveDoc) checkThreadClient(clientID, profileID string) error {
	if _, joined := ld.floors[clientID]; !joined || ld.doc == nil {
		return errors.New("this client has not opened the document")
	}
	if ld.doc.Collab != nil && ld.doc.Collab.Active && ld.doc.Collab.ProfileID != profileID {
		return errors.New("another profile is already collaborating on this document")
	}
	return nil
}

func (d *Daemon) handleDocThreadAct(client *wsClient, msg *protocol.DocThreadActMessage) {
	profileID := client.selectedProfile()
	trusted := client.isTrustedAppClient()
	d.life.Go("handleDocThreadAct", func() {
		reply := func(ok bool, threadID string, sequenced bool, delivered *int, errMsg string) {
			out := protocol.DocThreadActResultMessage{
				Event:     protocol.EventDocThreadActResult,
				RequestID: msg.RequestID,
				Ok:        ok,
				Delivered: delivered,
			}
			if threadID != "" {
				out.ThreadID = protocol.Ptr(threadID)
			}
			if sequenced {
				out.Sequenced = protocol.Ptr(true)
			}
			if errMsg != "" {
				out.Error = protocol.Ptr(errMsg)
			}
			d.sendToClient(client, out)
		}
		if !trusted {
			reply(false, "", false, nil, "document threads require the authenticated attn app client")
			return
		}
		ld := d.acquireLiveDocMember(client, msg.Doc, msg.Client)
		if ld == nil {
			reply(false, "", false, nil, "this client has not opened the document")
			return
		}
		defer d.releaseLiveDoc(ld, "")
		sendNow := protocol.Deref(msg.SendNow)
		switch msg.Act {
		case "open":
			text := strings.TrimSpace(protocol.Deref(msg.Text))
			if text == "" {
				reply(false, "", false, nil, "a comment needs text")
				return
			}
			kind := strings.ToLower(strings.TrimSpace(protocol.Deref(msg.Kind)))
			if kind != livedoc.ThreadKindQuestion {
				kind = livedoc.ThreadKindComment
			}
			pending := true
			if msg.Pending != nil && !sendNow {
				pending = *msg.Pending
			}
			threadID := strings.TrimSpace(protocol.Deref(msg.ThreadID))
			if threadID == "" {
				threadID = "t-" + uuid.NewString()[:8]
			}
			openingID := uuid.NewString()
			thread := livedoc.Thread{
				ID:    threadID,
				Start: protocol.Deref(msg.Start),
				End:   protocol.Deref(msg.End),
				Quote: protocol.Deref(msg.Quote),
				Kind:  kind,
				Messages: []livedoc.ThreadMessage{{
					ID:        openingID,
					Author:    livedoc.Author{Kind: livedoc.AuthorUser},
					Text:      text,
					CreatedAt: d.clock.Wall().UTC(),
					Pending:   pending,
				}},
			}
			var seqErr error
			if !ld.call(func() {
				if seqErr = ld.checkThreadClient(msg.Client, profileID); seqErr != nil {
					return
				}
				if msg.Base != nil && thread.Quote != "" {
					var splices []livedoc.Splice
					for _, e := range ld.history {
						if e.Rev > *msg.Base && e.Op != nil {
							splices = append(splices, e.Op.Splices...)
						}
					}
					if len(splices) > 0 {
						thread = thread.Through(ld.doc.Text, splices)
					}
				}
				thread = thread.FitAnchor(ld.doc.Text)
				seqErr = ld.sequence(liveDocEntry{Kind: liveDocThreadOpen, Thread: &thread}, msg.Client)
			}) {
				reply(false, "", false, nil, "the document closed")
				return
			}
			if seqErr != nil {
				reply(false, "", false, nil, seqErr.Error())
				return
			}
			if !sendNow {
				reply(true, threadID, true, nil, "")
				return
			}
			delivered, warning, pubErr := d.publishDocThreads(ld, msg.Client, profileID, []string{threadID}, []string{openingID})
			if pubErr != nil {
				reply(false, threadID, true, nil, pubErr.Error())
				return
			}
			reply(true, threadID, true, protocol.Ptr(delivered), warning)
		case "reply":
			threadID := strings.TrimSpace(protocol.Deref(msg.ThreadID))
			text := strings.TrimSpace(protocol.Deref(msg.Text))
			if threadID == "" || text == "" {
				reply(false, "", false, nil, "a reply needs a thread id and text")
				return
			}
			pending := true
			if msg.Pending != nil && !sendNow {
				pending = *msg.Pending
			}
			entryMsg := livedoc.ThreadMessage{
				ID:        uuid.NewString(),
				Author:    livedoc.Author{Kind: livedoc.AuthorUser},
				Text:      text,
				CreatedAt: d.clock.Wall().UTC(),
				Pending:   pending,
			}
			var seqErr error
			if !ld.call(func() {
				if seqErr = ld.checkThreadClient(msg.Client, profileID); seqErr != nil {
					return
				}
				seqErr = ld.sequence(liveDocEntry{
					Kind:     liveDocThreadReply,
					ThreadID: threadID,
					Message:  &entryMsg,
				}, msg.Client)
			}) {
				reply(false, "", false, nil, "the document closed")
				return
			}
			if seqErr != nil {
				reply(false, "", false, nil, seqErr.Error())
				return
			}
			if !sendNow {
				reply(true, threadID, true, nil, "")
				return
			}
			delivered, warning, pubErr := d.publishDocThreads(ld, msg.Client, profileID, []string{threadID}, []string{entryMsg.ID})
			if pubErr != nil {
				reply(false, threadID, true, nil, pubErr.Error())
				return
			}
			reply(true, threadID, true, protocol.Ptr(delivered), warning)
		case "resolve":
			threadID := strings.TrimSpace(protocol.Deref(msg.ThreadID))
			if threadID == "" {
				reply(false, "", false, nil, "thread id is required")
				return
			}
			resolved := protocol.Deref(msg.Resolved)
			var seqErr error
			if !ld.call(func() {
				if seqErr = ld.checkThreadClient(msg.Client, profileID); seqErr != nil {
					return
				}
				seqErr = ld.sequence(liveDocEntry{
					Kind:     liveDocThreadResolve,
					ThreadID: threadID,
					Resolved: &resolved,
				}, msg.Client)
			}) {
				reply(false, "", false, nil, "the document closed")
				return
			}
			if seqErr != nil {
				reply(false, "", false, nil, seqErr.Error())
				return
			}
			reply(true, threadID, true, nil, "")
		case "publish":
			delivered, warning, pubErr := d.publishDocThreads(ld, msg.Client, profileID, msg.ThreadIds, nil)
			if pubErr != nil {
				reply(false, "", false, nil, pubErr.Error())
				return
			}
			reply(true, "", true, protocol.Ptr(delivered), warning)
		default:
			reply(false, "", false, nil, fmt.Sprintf("%q is not a document thread action", msg.Act))
		}
	})
}

func (d *Daemon) publishDocThreads(ld *liveDoc, clientID, profileID string, filterThreadIDs, filterMessageIDs []string) (int, string, error) {
	var (
		backing       docBacking
		collaborators []livedoc.Author
		items         []pendingDocItem
		messageIDs    []string
		collectErr    error
	)
	if !ld.call(func() {
		if collectErr = ld.checkThreadClient(clientID, profileID); collectErr != nil {
			return
		}
		if ld.doc.Collab == nil || !ld.doc.Collab.Active || len(ld.doc.Collab.Collaborators) == 0 {
			collectErr = errors.New("start Collab and invite a session before sending drafts")
			return
		}
		backing = ld.backing
		collaborators = slices.Clone(ld.doc.Collab.Collaborators)
		for _, t := range ld.doc.Threads {
			if len(filterThreadIDs) > 0 && !slices.Contains(filterThreadIDs, t.ID) {
				continue
			}
			var item pendingDocItem
			for _, m := range t.Messages {
				if !m.Pending || ld.publishing[m.ID] {
					continue
				}
				if len(filterMessageIDs) > 0 && !slices.Contains(filterMessageIDs, m.ID) {
					continue
				}
				item.messageIDs = append(item.messageIDs, m.ID)
				item.texts = append(item.texts, m.Text)
				messageIDs = append(messageIDs, m.ID)
			}
			if len(item.messageIDs) > 0 {
				item.threadID = t.ID
				item.quote = t.Quote
				item.orphan = t.Orphan
				items = append(items, item)
			}
		}
		if len(items) == 0 {
			collectErr = errors.New("no draft comments or replies to send")
			return
		}
		if ld.publishing == nil {
			ld.publishing = map[string]bool{}
		}
		for _, id := range messageIDs {
			ld.publishing[id] = true
		}
	}) {
		return 0, "", errors.New("the document closed")
	}
	if collectErr != nil {
		return 0, "", collectErr
	}
	defer ld.call(func() {
		for _, id := range messageIDs {
			delete(ld.publishing, id)
		}
	})
	payload := d.formatDocThreadBatch(backing, items)
	delivered := 0
	var lastErr error
	for _, author := range collaborators {
		sid := protocol.SessionID(author.SessionID)
		if pid, err := d.store.SessionProfileID(sid); err != nil || d.profileStore(pid).GetSession(sid) == nil {
			continue
		}
		attempt := d.placeDelivery(d.life.Context(), sid, sessionmonitor.ComposedInput("doc-threads-"+uuid.NewString(), payload))
		if attempt.Stage == sessionmonitor.Placed {
			delivered++
		} else if attempt.Err != nil {
			lastErr = attempt.Err
		}
	}
	if delivered == 0 {
		if lastErr != nil {
			return 0, "", lastErr
		}
		return 0, "", errors.New("no invited collaborator session is available to receive drafts")
	}
	var seqErr error
	if !ld.call(func() {
		seqErr = ld.sequence(liveDocEntry{
			Kind:       liveDocThreadsPublish,
			ThreadIDs:  filterThreadIDs,
			MessageIDs: messageIDs,
		}, clientID)
	}) {
		return delivered, "", errors.New("the document closed")
	}
	warning := ""
	if delivered < len(collaborators) {
		if lastErr != nil {
			warning = fmt.Sprintf("delivered to %d of %d collaborators: %v", delivered, len(collaborators), lastErr)
		} else {
			warning = fmt.Sprintf("delivered to %d of %d collaborators", delivered, len(collaborators))
		}
	}
	return delivered, warning, seqErr
}

func (d *Daemon) formatDocThreadBatch(backing docBacking, items []pendingDocItem) string {
	var b strings.Builder
	b.WriteString("Markdown Annotations\n\n")
	b.WriteString("File: ")
	b.WriteString(backing.Path())
	b.WriteByte('\n')
	if backing.Host() != "" {
		b.WriteString("Machine: ")
		b.WriteString(d.outpostName(backing.Host()))
		b.WriteByte('\n')
	}
	for i, item := range items {
		fmt.Fprintf(&b, "\n%d. [%s] ", i+1, item.threadID)
		switch {
		case item.quote == "":
			b.WriteString("Overall note")
		case item.orphan:
			fmt.Fprintf(&b, "Unanchored quote: %q", item.quote)
		default:
			fmt.Fprintf(&b, "Quote: %q", item.quote)
		}
		for _, text := range item.texts {
			b.WriteString("\n   - ")
			b.WriteString(strings.ReplaceAll(text, "\n", "\n     "))
		}
		b.WriteByte('\n')
	}
	b.WriteString("\nReply inline with `doc_reply` using the `[thread_id]` above, or propose edits with `doc_edit`.")
	return b.String()
}

func cloneCollab(c *livedoc.Collab) *livedoc.Collab {
	if c == nil {
		return nil
	}
	copyCollab := *c
	copyCollab.Collaborators = slices.Clone(c.Collaborators)
	return &copyCollab
}

func (r *liveDocs) markCollabTouchedLocked(key string) {
	r.collabGen++
	if !r.collabsHydrated {
		if r.collabTouched == nil {
			r.collabTouched = map[string]bool{}
		}
		r.collabTouched[key] = true
	}
}

func (r *liveDocs) setCollab(backing docBacking, collab *livedoc.Collab) {
	r.mu.Lock()
	defer r.mu.Unlock()
	key := backing.Key()
	r.markCollabTouchedLocked(key)
	if collab == nil || !collab.Active {
		delete(r.collabs, key)
		return
	}
	if r.collabs == nil {
		r.collabs = map[string]collabIndexEntry{}
	}
	r.collabs[key] = collabIndexEntry{backing: backing, collab: *cloneCollab(collab)}
}

func (r *liveDocs) setCollabIfGen(backing docBacking, collab *livedoc.Collab, gen uint64) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.collabGen != gen || collab == nil || !collab.Active {
		return
	}
	if r.collabs == nil {
		r.collabs = map[string]collabIndexEntry{}
	}
	r.collabs[backing.Key()] = collabIndexEntry{backing: backing, collab: *cloneCollab(collab)}
}

func (r *liveDocs) deleteCollabKey(key string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.markCollabTouchedLocked(key)
	delete(r.collabs, key)
}

func (r *liveDocs) moveCollab(oldKey string, backing docBacking) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.markCollabTouchedLocked(oldKey)
	r.markCollabTouchedLocked(backing.Key())
	if entry, ok := r.collabs[oldKey]; ok {
		delete(r.collabs, oldKey)
		entry.backing = backing
		r.collabs[backing.Key()] = entry
	}
}

func (r *liveDocs) isCollabsHydrated() bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.collabsHydrated
}

func (r *liveDocs) finishCollabHydrate(entries map[string]collabIndexEntry) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.collabsHydrated {
		return
	}
	if r.collabs == nil && len(entries) > 0 {
		r.collabs = map[string]collabIndexEntry{}
	}
	for key, entry := range entries {
		if r.collabTouched[key] {
			continue
		}
		r.collabs[key] = entry
	}
	r.collabsHydrated = true
	r.collabTouched = nil
}

func (r *liveDocs) collabFor(key string) (*livedoc.Collab, uint64) {
	r.mu.Lock()
	defer r.mu.Unlock()
	entry, ok := r.collabs[key]
	if !ok {
		return nil, r.collabGen
	}
	return cloneCollab(&entry.collab), r.collabGen
}

func (r *liveDocs) findCollabsForSession(profileID string, sessionID protocol.SessionID, rawPath string) []docBacking {
	rawPath = strings.TrimSpace(rawPath)
	cleanPosix := posixpath.Clean(rawPath)
	cleanLocal := filepath.Clean(rawPath)
	r.mu.Lock()
	defer r.mu.Unlock()
	var matches []docBacking
	for _, entry := range r.collabs {
		if !collabIncludes(&entry.collab, profileID, sessionID) {
			continue
		}
		if entry.backing.Host() != "" {
			if entry.backing.Path() == cleanPosix {
				matches = append(matches, entry.backing)
			}
			continue
		}
		if entry.backing.Path() == cleanLocal || entry.backing.Display() == cleanPosix {
			matches = append(matches, entry.backing)
		}
	}
	return matches
}
