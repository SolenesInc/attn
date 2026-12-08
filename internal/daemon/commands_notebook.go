package daemon

import (
	"context"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

const agentEditActivity = "Notebook edit"

// agentEditPolicy is notebook.agent_edits: which agent edits wait as suggestions for the user (D2).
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

func (d *Daemon) notebookCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"notebook edit": command.Typed(d.runNotebookEdit),
	}
}

func (d *Daemon) runNotebookEdit(_ context.Context, c command.Caller, a command.NotebookEditArgs) (any, error) {
	if a.Old == "" {
		return nil, command.Usage("{old} is required")
	}
	if a.New == nil {
		return nil, command.Usage("{new} is required")
	}
	fail := func(err error) error { return errors.New("notebook edit: " + err.Error()) }
	profileID, err := d.sessionNotebookProfile(c.Session)
	if err != nil {
		return nil, fail(err)
	}
	nbStore, err := d.notebookStoreFor(profileID)
	if err != nil {
		return nil, fail(err)
	}
	rel, err := notebookNote(nbStore.Root(), d.callerDirectory(c), a.Path)
	if err != nil {
		return nil, err
	}
	author, policy := d.sessionAuthor(c.Session), d.agentEditPolicy()
	result := protocol.NotebookEditResult{RelPath: rel, Outcome: protocol.NotebookEditOutcomeApplied}
	hash, _, err := d.changeLiveDocForAgent(nbStore.Root(), rel, true, func(ld *liveDoc) error {
		suggestion, err := ld.agentEdit(a.Old, protocol.Deref(a.New), author, policy)
		if suggestion != "" {
			result.Outcome, result.Suggestion = protocol.NotebookEditOutcomeSuggested, protocol.Ptr(suggestion)
		}
		return err
	})
	var refusal *command.Refusal
	switch {
	case errors.As(err, &refusal):
		return nil, refusal
	case err != nil:
		return nil, fail(err)
	}
	if result.Outcome == protocol.NotebookEditOutcomeApplied {
		result.Hash = protocol.Ptr(hash)
	}
	d.store.RecordFileActivity(store.FileActivity{
		ProfileID: profileID,
		Host:      d.store.MachineID(),
		Path:      filepath.Join(nbStore.Root(), filepath.FromSlash(rel)),
		Source:    store.FileActivitySourceEdited,
		SessionID: c.Session,
		At:        time.Now(),
	})
	return result, nil
}

func (d *Daemon) callerDirectory(c command.Caller) string {
	if c.Directory != "" {
		return c.Directory
	}
	if row := d.store.Get(c.Session); row != nil {
		return row.Directory
	}
	return ""
}

// notebookNote answers the Notebook-relative path of the markdown note at path, which is absolute
// or relative to dir.
func notebookNote(root, dir, path string) (string, error) {
	outside := func() error {
		return command.Refuse(command.CodeNotInNotebook, "%s is not a markdown note in your Notebook at %s", path, root)
	}
	if !filepath.IsAbs(path) {
		if dir == "" {
			return "", outside()
		}
		path = filepath.Join(dir, path)
	}
	rel, err := filepath.Rel(root, filepath.Clean(path))
	if err != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) || !strings.EqualFold(filepath.Ext(rel), ".md") {
		return "", outside()
	}
	if rel, err = fsdoc.CleanPath(filepath.ToSlash(rel)); err != nil {
		return "", outside()
	}
	return rel, nil
}

// agentEdit replaces the one place old appears in the document with replacement, written by author:
// applied as an unreviewed edit, or held as a ready suggestion when the policy holds it (D2). It
// answers the suggestion's id when it held one.
func (ld *liveDoc) agentEdit(old, replacement string, author livedoc.Author, policy agentEditPolicy) (string, error) {
	text := ld.doc.Text
	start := strings.Index(text, old)
	switch {
	case start < 0:
		return "", command.Refuse(command.CodePassageNotFound, "%s does not hold the passage to replace", ld.rel)
	case strings.Contains(text[start+1:], old):
		return "", command.Refuse(command.CodePassageNotUnique, "%s holds the passage to replace more than once", ld.rel)
	}
	end := start + len(old)
	if policy.holds(ld.doc, start, end) {
		s := livedoc.Suggestion{
			ID: uuid.NewString(), Edit: uuid.NewString(), Author: author,
			Start: start, End: end, Asked: old, State: livedoc.SuggestionReady,
			Alternatives: []string{replacement}, Mode: livedoc.SuggestionReplace,
		}
		return s.ID, ld.sequence(liveDocEntry{Kind: liveDocSuggest, Suggestion: &s}, liveDocDaemonClient)
	}
	splices := livedoc.Diff(old, replacement)
	for i := range splices {
		splices[i].At += start
	}
	op := livedoc.Op{ID: uuid.NewString(), Base: ld.rev, Client: liveDocDaemonClient, Splices: splices}
	edit := livedoc.Edit{ID: uuid.NewString(), Author: author, Activity: agentEditActivity, At: time.Now()}
	return "", ld.sequence(liveDocEntry{Kind: liveDocSplices, Op: &op, Edit: &edit}, liveDocDaemonClient)
}
