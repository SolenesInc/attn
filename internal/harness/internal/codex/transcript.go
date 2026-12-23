package codex

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/transcript"
)

func (codexHarness) Format() transcript.Format { return transcript.FormatCodex }

func (h codexHarness) Watcher() harness.TranscriptWatcher {
	if !h.Facts().Signals.StopsReadable {
		return nil
	}
	if enabled, ok := harness.CapabilityEnv(codexID, "TRANSCRIPT_WATCHER"); ok && !enabled {
		return nil
	}
	return &codexTranscriptWatcherBehavior{shared: h.shared}
}

func (h codexHarness) UsageSources(root string) transcript.UsageSourceResolver {
	return transcript.NewCodexUsageSourceResolver(root)
}

func (codexHarness) LastAssistant(_ context.Context, path string, max int, _ harness.VerdictAsk) (harness.AssistantReply, error) {
	turn, err := transcript.ExtractLastAssistantTurn(path, max)
	return harness.AssistantReply{Text: turn.Content, At: turn.Timestamp}, err
}

const codexFolderTrustChoice = "Trust and continue"

func (codexHarness) ShowsFolderTrustQuestion(screen string) bool {
	return strings.Contains(strings.Join(strings.Fields(screen), " "), codexFolderTrustChoice)
}

type codexTranscriptWatcherBehavior struct {
	shared *codexShared
}

func (b *codexTranscriptWatcherBehavior) HandleLine(line []byte) harness.WatcherLine {
	abort, ok := transcript.CodexTurnAborted(line)
	if !ok {
		return harness.WatcherLine{}
	}
	if b.shared.tookOwnInterrupt(abort.Turn) {
		return harness.WatcherLine{Log: fmt.Sprintf("transcript watcher: codex turn %s ended by attn's interrupt; the next turn carries on", abort.Turn)}
	}
	if !abort.UserHalt {
		return harness.WatcherLine{
			Log: fmt.Sprintf("transcript watcher: codex turn aborted without a user halt reason=%s", abort.Reason),
		}
	}
	return harness.WatcherLine{
		Aborted:     true,
		AbortDetail: abort.Reason,
		AbortAt:     abort.At,
		Log:         fmt.Sprintf("transcript watcher: codex turn aborted reason=%s", abort.Reason),
	}
}

func (b *codexTranscriptWatcherBehavior) DeduplicateAssistantEvents() bool { return true }

func (b *codexTranscriptWatcherBehavior) QuietSince(lastAssistantAt time.Time) time.Time {
	return time.Time{}
}

func (b *codexTranscriptWatcherBehavior) SkipClassification(sessionState protocol.SessionState, lastSeen string, now time.Time) (bool, string) {
	return true, "transcript watcher: skipping classification, codex classification is hook-owned"
}
