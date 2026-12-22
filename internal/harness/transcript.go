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
	LastAssistant(ctx context.Context, path string, max int, since time.Time, lastTurn string) (content, turnID string, err error)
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
