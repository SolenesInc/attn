package transcript

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func writeFollowerTranscript(t *testing.T, lines ...string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "transcript.jsonl")
	if err := os.WriteFile(path, []byte(strings.Join(lines, "\n")+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

func codexFollowerEventMessage(text string) string {
	return fmt.Sprintf(`{"type":"event_msg","payload":{"type":"agent_message","message":%q}}`, text)
}

func TestFollowerReadsCompleteRecordsOnceAndWaitsForPartialFinalRecord(t *testing.T) {
	path := writeFollowerTranscript(t, codexFollowerEventMessage("first"))
	follower, err := NewFollower(path, FormatCodex, 0)
	if err != nil {
		t.Fatal(err)
	}

	first, err := follower.Read()
	if err != nil {
		t.Fatal(err)
	}
	if len(first.Events) != 1 || first.Events[0].Text != "first" || first.Events[0].Cursor == "" {
		t.Fatalf("first batch = %+v", first)
	}
	if again, err := follower.Read(); err != nil || len(again.Records) != 0 {
		t.Fatalf("unchanged read = %+v, %v", again, err)
	}

	f, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.WriteString(codexFollowerEventMessage("second")); err != nil {
		t.Fatal(err)
	}
	_ = f.Close()
	if partial, err := follower.Read(); err != nil || len(partial.Records) != 0 {
		t.Fatalf("partial read = %+v, %v", partial, err)
	}
	f, _ = os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0)
	_, _ = f.WriteString("\n")
	_ = f.Close()
	completed, err := follower.Read()
	if err != nil || len(completed.Events) != 1 || completed.Events[0].Text != "second" {
		t.Fatalf("completed read = %+v, %v", completed, err)
	}
}

func TestFollowerCursorStopsBeforePartialRecord(t *testing.T) {
	path := writeFollowerTranscript(t, `{"type":"session_meta","payload":{"id":"native-id"}}`)
	follower, err := NewFollower(path, FormatCodex, 0)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := follower.Read(); err != nil {
		t.Fatal(err)
	}
	before := follower.Cursor()
	f, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.WriteString(`{"type":"turn_context","payload":{"model":"partial"}}`); err != nil {
		_ = f.Close()
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	if batch, err := follower.Read(); err != nil || len(batch.Records) != 0 {
		t.Fatalf("partial read = %+v, %v", batch, err)
	}
	if after := follower.Cursor(); after != before {
		t.Fatalf("cursor advanced across a partial record: before=%q after=%q", before, after)
	}
}

func TestNewFollowerAfterCursorRejectsTranscriptRotation(t *testing.T) {
	path := writeFollowerTranscript(t,
		`{"type":"session_meta","payload":{"id":"original"}}`,
		codexFollowerEventMessage("first"),
	)
	follower, err := NewFollower(path, FormatCodex, 0)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := follower.Read(); err != nil {
		t.Fatal(err)
	}
	cursor := follower.Cursor()
	if err := os.WriteFile(path, []byte(strings.Join([]string{
		`{"type":"session_meta","payload":{"id":"replacement-with-a-longer-identity"}}`,
		codexFollowerEventMessage("replacement"),
	}, "\n")+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := NewFollowerAfterCursor(path, FormatCodex, cursor); !errors.Is(err, ErrCursorMismatch) {
		t.Fatalf("rotation error = %v, want ErrCursorMismatch", err)
	}
}

func TestNewFollowerAfterCursorRejectsTruncation(t *testing.T) {
	firstRecord := `{"type":"session_meta","payload":{"id":"native-id"}}`
	path := writeFollowerTranscript(t, firstRecord, codexFollowerEventMessage("second"))
	follower, err := NewFollower(path, FormatCodex, 0)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := follower.Read(); err != nil {
		t.Fatal(err)
	}
	cursor := follower.Cursor()
	if err := os.WriteFile(path, []byte(firstRecord+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := NewFollowerAfterCursor(path, FormatCodex, cursor); !errors.Is(err, ErrCursorPastEnd) {
		t.Fatalf("truncation error = %v, want ErrCursorPastEnd", err)
	}
}

func TestAssistantWindowKeepsDistinctIdenticalMessagesByCursor(t *testing.T) {
	window := NewAssistantWindow(AssistantWindowLimits{MaxMessages: 32, MaxMessageChars: 1024, MaxTotalChars: 4096})
	if !window.Apply([]Event{
		{Cursor: "cursor-1", Kind: EventKindAssistant, Text: "same answer"},
		{Cursor: "cursor-2", Kind: EventKindAssistant, Text: "same answer"},
	}) {
		t.Fatal("Apply reported no change")
	}
	messages, report := window.Snapshot()
	if len(messages) != 2 || messages[0].Key == messages[1].Key || report.Truncated() {
		t.Fatalf("snapshot = %+v report=%+v", messages, report)
	}
}
