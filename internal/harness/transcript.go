package harness

import (
	"context"
	"errors"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/transcript"
)

type Transcript interface {
	Format() transcript.Format
	Watcher() TranscriptWatcher
	UsageSources(root string) transcript.UsageSourceResolver
	LastAssistant(ctx context.Context, path string, max int, ask VerdictAsk) (AssistantReply, error)
}

type VerdictAsk struct {
	At         time.Time
	JudgedTurn string
	Unjudged   UnjudgedReplies
}

type UnjudgedReplies struct {
	After  time.Time
	Before time.Time
}

func (u UnjudgedReplies) Include(written time.Time) bool {
	return u.known(written) && written.After(u.After)
}

func (u UnjudgedReplies) known(written time.Time) bool {
	return !u.After.IsZero() && written.Before(u.Before)
}

func (a VerdictAsk) Owes(written time.Time, freshness time.Duration) bool {
	if written.IsZero() {
		return true
	}
	if a.Unjudged.known(written) {
		return a.Unjudged.Include(written)
	}
	return !written.Before(a.At.Add(-freshness))
}

type AssistantReply struct {
	Text string
	Turn string
	At   time.Time
}

var ErrNoNewAssistantTurn = errors.New("no new assistant turn")

type TranscriptWatcher interface {
	HandleLine(line []byte) WatcherLine
	DeduplicateAssistantEvents() bool
	QuietSince(lastAssistantAt time.Time) time.Time
	SkipClassification(state protocol.SessionState, lastSeen string, now time.Time) (bool, string)
}

type WatcherLine struct {
	Log         string
	Title       string
	Aborted     bool
	AbortDetail string
	AbortAt     time.Time
}

type FolderTrustReader interface {
	ShowsFolderTrustQuestion(screen string) bool
}

type ScreenReader interface {
	ShowsComposerSuggestion(snapshot protocol.GetScreenSnapshotResultMessage) bool
}
