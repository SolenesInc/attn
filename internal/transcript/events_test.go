package transcript

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func writeEventTranscript(t *testing.T, lines ...string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "events.jsonl")
	if err := os.WriteFile(path, []byte(strings.Join(lines, "\n")+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

func appendEventTranscript(t *testing.T, path, line string) {
	t.Helper()
	f, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0o600)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.WriteString(line + "\n"); err != nil {
		_ = f.Close()
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
}

func TestReadEventPageCodexNormalizesAndRedacts(t *testing.T) {
	path := writeEventTranscript(t,
		`{"timestamp":"2026-07-19T10:00:00Z","type":"session_meta","payload":{"id":"native-id"}}`,
		`{"timestamp":"2026-07-19T10:00:01Z","type":"event_msg","payload":{"type":"user_message","message":"deploy with token=super-secret-value"}}`,
		`{"timestamp":"2026-07-19T10:00:02Z","type":"event_msg","payload":{"type":"agent_message","message":"checking now"}}`,
		`{"timestamp":"2026-07-19T10:00:02Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"checking now"}]}}`,
		`{"timestamp":"2026-07-19T10:00:03Z","type":"response_item","payload":{"type":"custom_tool_call","name":"shell","call_id":"call-1","input":"{\"cmd\":\"curl\",\"api_key\":\"hidden-value\"}"}}`,
		`{"timestamp":"2026-07-19T10:00:04Z","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"call-1","output":[{"type":"input_text","text":"Authorization: Bearer abcdefghijklmnop"}]}}`,
		`{"timestamp":"2026-07-19T10:00:05Z","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"call-2","output":"Process exited with code 2"}}`,
	)

	page, err := ReadEventPage(path, FormatCodex, "", 100)
	if err != nil {
		t.Fatal(err)
	}
	if !page.AtEnd {
		t.Fatal("expected complete page to be at end")
	}
	if len(page.Events) != 5 {
		t.Fatalf("events = %#v, want 5 provider-neutral events", page.Events)
	}
	if page.Events[0].Kind != EventKindUser || page.Events[0].Timestamp != "2026-07-19T10:00:01Z" {
		t.Fatalf("user event = %#v", page.Events[0])
	}
	if strings.Contains(page.Events[0].Text, "super-secret-value") || !strings.Contains(page.Events[0].Text, "[REDACTED]") {
		t.Fatalf("user secret was not redacted: %q", page.Events[0].Text)
	}
	if page.Events[1].Kind != EventKindAssistant || page.Events[1].Text != "checking now" {
		t.Fatalf("assistant event = %#v", page.Events[1])
	}
	if page.Events[2].Kind != EventKindToolCall || page.Events[2].ToolName != "shell" || strings.Contains(page.Events[2].Text, "hidden-value") {
		t.Fatalf("tool call = %#v", page.Events[2])
	}
	if page.Events[3].Kind != EventKindToolResult || page.Events[3].ToolCallID != "call-1" || strings.Contains(page.Events[3].Text, "abcdefghijklmnop") {
		t.Fatalf("tool result = %#v", page.Events[3])
	}
	if page.Events[4].Kind != EventKindToolResult || !page.Events[4].IsError {
		t.Fatalf("failed tool result = %#v", page.Events[4])
	}
	for _, event := range page.Events {
		if event.Cursor == "" {
			t.Fatalf("event missing cursor: %#v", event)
		}
	}
}

func TestReadEventPageCodexPaginatedRolloutShowsUserMessages(t *testing.T) {
	path := writeEventTranscript(t,
		`{"timestamp":"2026-11-17T01:31:49Z","type":"session_meta","payload":{"id":"native-id"}}`,
		`{"timestamp":"2026-11-17T01:31:50Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# AGENTS.md instructions"}]}}`,
		`{"timestamp":"2026-11-17T01:31:50Z","type":"event_msg","payload":{"type":"item_completed","thread_id":"t","turn_id":"u","item":{"type":"UserMessage","id":"m","content":[{"type":"text","text":"Your assignment is \"Review\" (seed s-hmxwsr)."},{"type":"text","text":"Role: Reviewer"}]}}}`,
		`{"timestamp":"2026-11-17T01:31:51Z","type":"event_msg","payload":{"type":"item_completed","thread_id":"t","turn_id":"u","item":{"type":"CommandExecution","id":"c","command":"attn seed show s-hmxwsr","aggregated_output":"s-hmxwsr"}}}`,
		`{"timestamp":"2026-11-17T01:31:52Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Reading the seed."}]}}`,
	)

	page, err := ReadEventPage(path, FormatCodex, "", 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Events) != 2 {
		t.Fatalf("events = %#v, want the user's message and the assistant's", page.Events)
	}
	user := page.Events[0]
	if user.Kind != EventKindUser || user.Role != "user" || user.Timestamp != "2026-11-17T01:31:50Z" || user.Text != "Your assignment is \"Review\" (seed s-hmxwsr).\nRole: Reviewer" {
		t.Fatalf("user event = %#v", user)
	}
	if page.Events[1].Kind != EventKindAssistant {
		t.Fatalf("assistant event = %#v", page.Events[1])
	}
}

func TestReadEventPageCodexFunctionCallShowsItsArguments(t *testing.T) {
	path := writeEventTranscript(t,
		`{"timestamp":"2026-11-17T01:31:50Z","type":"response_item","payload":{"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"attn seed show s-hmxwsr\",\"token\":\"hidden-value\"}","call_id":"call-1"}}`,
		`{"timestamp":"2026-11-17T01:31:51Z","type":"response_item","payload":{"type":"custom_tool_call","name":"exec","input":"text(await tools.exec_command({cmd:\"ls\"}))","call_id":"call-2"}}`,
	)

	page, err := ReadEventPage(path, FormatCodex, "", 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Events) != 2 {
		t.Fatalf("events = %#v, want the two tool calls", page.Events)
	}
	call := page.Events[0]
	if call.Kind != EventKindToolCall || call.ToolName != "exec_command" || call.ToolCallID != "call-1" || !strings.Contains(call.Text, "attn seed show s-hmxwsr") {
		t.Errorf("function call = %#v, want its arguments as its text", call)
	}
	if strings.Contains(call.Text, "hidden-value") {
		t.Errorf("function call shows a secret: %q", call.Text)
	}
	if custom := page.Events[1]; custom.ToolName != "exec" || !strings.Contains(custom.Text, "exec_command") {
		t.Errorf("custom tool call = %#v, want its input as its text", custom)
	}
}

func TestReadEventPageCodexDeduplicatesPairedAssistantAcrossFollowPoll(t *testing.T) {
	path := writeEventTranscript(t,
		`{"timestamp":"2026-07-19T10:00:00Z","type":"session_meta","payload":{"id":"native-id"}}`,
		`{"timestamp":"2026-07-19T10:00:01Z","type":"event_msg","payload":{"type":"agent_message","message":"checking now"}}`,
	)

	first, err := ReadEventPage(path, FormatCodex, "", 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(first.Events) != 1 || first.Events[0].Text != "checking now" || !first.AtEnd {
		t.Fatalf("first poll = %#v", first)
	}

	appendEventTranscript(t, path,
		`{"timestamp":"2026-07-19T10:00:01Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"checking now"}]}}`,
	)

	second, err := ReadEventPage(path, FormatCodex, first.NextCursor, 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(second.Events) != 0 || !second.AtEnd {
		t.Fatalf("paired response_item was not suppressed: %#v", second)
	}
}

func TestReadEventPageCursorResumesWithinMultiEventRecord(t *testing.T) {
	path := writeEventTranscript(t,
		`{"type":"assistant","message":{"content":[{"type":"text","text":"working"},{"type":"tool_use","id":"tool-1","name":"Read","input":{"file_path":"/tmp/x"}}]}}`,
	)
	first, err := ReadEventPage(path, FormatClaude, "", 1)
	if err != nil {
		t.Fatal(err)
	}
	if len(first.Events) != 1 || first.Events[0].Kind != EventKindAssistant {
		t.Fatalf("first page = %#v", first)
	}
	second, err := ReadEventPage(path, FormatClaude, first.NextCursor, 1)
	if err != nil {
		t.Fatal(err)
	}
	if len(second.Events) != 1 || second.Events[0].Kind != EventKindToolCall {
		t.Fatalf("second page = %#v", second)
	}
	third, err := ReadEventPage(path, FormatClaude, second.NextCursor, 1)
	if err != nil {
		t.Fatal(err)
	}
	if len(third.Events) != 0 || !third.AtEnd {
		t.Fatalf("third page = %#v", third)
	}
}

func TestReadEventPageWaitsForCompleteFinalRecord(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "events.jsonl")
	prefix := "{\"type\":\"session_meta\"}\n"
	partial := `{"type":"event_msg","payload":{"type":"agent_message","message":"later"}}`
	if err := os.WriteFile(path, []byte(prefix+partial), 0o600); err != nil {
		t.Fatal(err)
	}

	first, err := ReadEventPage(path, FormatCodex, "", 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(first.Events) != 0 {
		t.Fatalf("partial record emitted events: %#v", first.Events)
	}
	if err := os.WriteFile(path, []byte(prefix+partial+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	second, err := ReadEventPage(path, FormatCodex, first.NextCursor, 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(second.Events) != 1 || second.Events[0].Text != "later" {
		t.Fatalf("completed record = %#v", second.Events)
	}
}

func TestReadEventPageClaude(t *testing.T) {
	t.Run("claude", func(t *testing.T) {
		path := writeEventTranscript(t,
			`{"timestamp":"2026-07-19T11:00:00Z","type":"user","origin":{"kind":"human"},"message":{"content":[{"type":"text","text":"please inspect"}]}}`,
			`{"timestamp":"2026-07-19T11:00:01Z","type":"assistant","message":{"content":[{"type":"text","text":"on it"},{"type":"tool_use","id":"tool-1","name":"Read","input":{"file_path":"/tmp/x"}}]}}`,
			`{"timestamp":"2026-07-19T11:00:02Z","type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tool-1","content":"done","is_error":false}]}}`,
			`{"timestamp":"2026-07-19T11:00:03Z","type":"result","is_error":true,"result":"runtime failed"}`,
		)
		page, err := ReadEventPage(path, FormatClaude, "", 10)
		if err != nil {
			t.Fatal(err)
		}
		wantKinds := []string{EventKindUser, EventKindAssistant, EventKindToolCall, EventKindToolResult, EventKindError}
		if len(page.Events) != len(wantKinds) {
			t.Fatalf("events = %#v", page.Events)
		}
		for i, kind := range wantKinds {
			if page.Events[i].Kind != kind {
				t.Fatalf("event %d kind = %q, want %q", i, page.Events[i].Kind, kind)
			}
		}
	})

}

func TestRedactTextCoversCredentialForms(t *testing.T) {
	input := strings.Join([]string{
		"Authorization: Bearer abc.def.ghi",
		"password=hunter2",
		"github_pat_abcdefghijklmnopqrstuvwxyz",
		"https://user:password@example.com/repo.git",
		"-----BEGIN PRIVATE KEY-----\nprivate material\n-----END PRIVATE KEY-----",
	}, "\n")
	got := RedactText(input)
	for _, secret := range []string{"abc.def.ghi", "hunter2", "github_pat_abcdefghijklmnopqrstuvwxyz", "password@example.com", "private material"} {
		if strings.Contains(got, secret) {
			t.Fatalf("secret %q remains in %q", secret, got)
		}
	}
}

func TestReadEventPageExtractsThinking(t *testing.T) {
	path := writeEventTranscript(t,
		`{"timestamp":"2026-08-07T10:00:00Z","type":"assistant","message":{"content":[{"type":"thinking","thinking":"The migration is failing because token=super-secret-value is stale."},{"type":"text","text":"Fixing the migration."},{"type":"tool_use","id":"t1","name":"Edit","input":{"file":"m.sql"}}]}}`,
		`{"timestamp":"2026-08-07T10:00:01Z","type":"assistant","message":{"content":[{"type":"thinking","thinking":"   "}]}}`,
	)
	page, err := ReadEventPage(path, FormatClaude, "", 50)
	if err != nil {
		t.Fatal(err)
	}
	var kinds []string
	for _, e := range page.Events {
		kinds = append(kinds, e.Kind)
	}
	want := []string{EventKindAssistant, EventKindThinking, EventKindToolCall}
	if strings.Join(kinds, ",") != strings.Join(want, ",") {
		t.Fatalf("kinds = %v, want %v", kinds, want)
	}
	thinking := page.Events[1]
	if thinking.Role != "assistant" {
		t.Errorf("thinking role = %q, want assistant", thinking.Role)
	}
	if !strings.Contains(thinking.Text, "migration is failing") {
		t.Errorf("thinking text lost: %q", thinking.Text)
	}
	if strings.Contains(thinking.Text, "super-secret-value") {
		t.Errorf("thinking was not redacted: %q", thinking.Text)
	}
}

func TestReadEventPageExtractsCodexAgentReasoning(t *testing.T) {
	path := writeEventTranscript(t,
		`{"timestamp":"2026-08-07T10:00:00Z","type":"event_msg","payload":{"type":"agent_reasoning","text":"**Preparing workspace and researching CVEs**"}}`,
		`{"timestamp":"2026-08-07T10:00:01Z","type":"response_item","payload":{"type":"reasoning","summary":[],"encrypted_content":"gAAAAAB..."}}`,
	)
	page, err := ReadEventPage(path, FormatCodex, "", 50)
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Events) != 1 {
		t.Fatalf("events = %d, want 1 (encrypted reasoning must not surface)", len(page.Events))
	}
	if page.Events[0].Kind != EventKindThinking {
		t.Errorf("kind = %q, want %q", page.Events[0].Kind, EventKindThinking)
	}
	if !strings.Contains(page.Events[0].Text, "Preparing workspace") {
		t.Errorf("reasoning text lost: %q", page.Events[0].Text)
	}
}

func TestHeadCursorLeavesAPartialRecordUnread(t *testing.T) {
	path := writeEventTranscript(t, `{"type":"assistant","message":{"content":[{"type":"text","text":"first"}]}}`)
	partial := `{"type":"assistant","message":{"content":[{"type":"text","text":"half`
	f, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0o600)
	if err != nil {
		t.Fatalf("open: %v", err)
	}
	if _, err := f.WriteString(partial); err != nil {
		t.Fatalf("write partial: %v", err)
	}
	f.Close()

	cursor, err := HeadCursor(path)
	if err != nil {
		t.Fatalf("HeadCursor: %v", err)
	}
	page, err := ReadEventPage(path, FormatClaude, cursor, 10)
	if err != nil {
		t.Fatalf("ReadEventPage: %v", err)
	}
	if len(page.Events) != 0 {
		t.Fatalf("got %d events, want none until the partial record completes", len(page.Events))
	}
}

func TestHeadCursorOnATranscriptWithNoCompleteRecord(t *testing.T) {
	path := filepath.Join(t.TempDir(), "events.jsonl")
	if err := os.WriteFile(path, []byte(`{"type":"assistant"`), 0o600); err != nil {
		t.Fatalf("write: %v", err)
	}
	cursor, err := HeadCursor(path)
	if err != nil {
		t.Fatalf("HeadCursor: %v", err)
	}
	if cursor != "" {
		t.Errorf("cursor = %q, want empty so the reader starts from the beginning", cursor)
	}
}

func TestReadEventPageHidesStateMarkers(t *testing.T) {
	path := writeEventTranscript(t,
		`{"timestamp":"2026-07-19T10:00:00Z","type":"session_meta","payload":{"id":"native-id"}}`,
		`{"timestamp":"2026-07-19T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}`,
		`{"timestamp":"2026-07-19T10:00:02Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Which branch?\n\n<!-- attn:state=waiting_input -->"}]}}`,
		`{"timestamp":"2026-07-19T10:00:03Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"<!-- attn:state=idle -->"}]}}`,
	)

	page, err := ReadEventPage(path, FormatCodex, "", 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Events) != 1 {
		t.Fatalf("events = %#v, want one assistant event after the marker-only one is dropped", page.Events)
	}
	if got := page.Events[0]; got.Kind != EventKindAssistant || got.Text != "Which branch?" {
		t.Fatalf("assistant event = %#v, want the reply without its marker", got)
	}
}

func TestReadPageBackwardPagingQueryRedactionAndCodexDedup(t *testing.T) {
	t.Run("multi-event Claude lines page backward as exact reverse of forward", func(t *testing.T) {
		path := writeEventTranscript(t,
			`{"timestamp":"2026-07-19T11:00:00Z","type":"user","origin":{"kind":"human"},"message":{"content":[{"type":"text","text":"EarlyAlpha token=super-secret-value"}]}}`,
			`{"timestamp":"2026-07-19T11:00:01Z","type":"assistant","message":{"content":[{"type":"thinking","thinking":"plan alpha"},{"type":"text","text":"working"},{"type":"tool_use","id":"tool-1","name":"Read","input":{"file_path":"/tmp/x"}}]}}`,
			`{"timestamp":"2026-07-19T11:00:02Z","type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tool-1","content":"done","is_error":false}]}}`,
			`{"timestamp":"2026-07-19T11:00:03Z","type":"assistant","message":{"content":[{"type":"text","text":"LateAlpha complete"}]}}`,
		)

		var forward []Event
		for cursor := ""; ; {
			page, err := ReadPage(path, FormatClaude, PageOptions{Forward: true, Cursor: cursor, Limit: 2})
			if err != nil {
				t.Fatalf("forward read %q: %v", cursor, err)
			}
			forward = append(forward, page.Events...)
			if page.AtEnd {
				break
			}
			cursor = page.NextCursor
		}

		var backward []Event
		var firstNext string
		for before := ""; ; {
			page, err := ReadPage(path, FormatClaude, PageOptions{Cursor: before, Limit: 2})
			if err != nil {
				t.Fatalf("backward read %q: %v", before, err)
			}
			if before == "" {
				if !page.AtEnd || page.AtStart || page.BeforeCursor == "" || page.NextCursor == "" {
					t.Fatalf("first backward page = (atEnd=%v atStart=%v before=%q next=%q), want atEnd, !atStart, and both cursors", page.AtEnd, page.AtStart, page.BeforeCursor, page.NextCursor)
				}
				firstNext = page.NextCursor
			} else if page.AtEnd {
				t.Fatalf("older backward page reported AtEnd=true")
			}
			backward = append(backward, page.Events...)
			if page.AtStart {
				if page.BeforeCursor != "" {
					t.Fatalf("final backward page still returned BeforeCursor=%q", page.BeforeCursor)
				}
				break
			}
			before = page.BeforeCursor
		}

		if len(backward) != len(forward) || len(forward) != 6 {
			t.Fatalf("backward got %d events, forward got %d, want 6", len(backward), len(forward))
		}
		for i := range forward {
			rev := backward[len(backward)-1-i]
			if rev.Kind != forward[i].Kind || rev.Text != forward[i].Text || rev.Cursor != forward[i].Cursor {
				t.Fatalf("mismatch at forward[%d]: forward=%+v backward=%+v", i, forward[i], rev)
			}
		}

		// Appending a new line is visible via the NextCursor returned by the newest-first read.
		appendEventTranscript(t, path, `{"timestamp":"2026-07-19T11:00:04Z","type":"assistant","message":{"content":[{"type":"text","text":"follow-up"}]}}`)
		resumed, err := ReadPage(path, FormatClaude, PageOptions{Forward: true, Cursor: firstNext, Limit: 10})
		if err != nil {
			t.Fatalf("resume after newest-first NextCursor: %v", err)
		}
		if len(resumed.Events) != 1 || resumed.Events[0].Text != "follow-up" || !resumed.AtEnd {
			t.Fatalf("resumed = %+v, want only follow-up at end", resumed)
		}

		// Case-insensitive query reaches events older than the first page (limit 2) and pages matches newest first.
		q1, err := ReadPage(path, FormatClaude, PageOptions{Query: "alpha", Limit: 2})
		if err != nil {
			t.Fatalf("query page 1: %v", err)
		}
		if len(q1.Events) != 2 || q1.Events[0].Text != "LateAlpha complete" || q1.Events[1].Text != "plan alpha" || q1.AtStart || q1.BeforeCursor == "" {
			t.Fatalf("query page 1 = %+v", q1)
		}
		q2, err := ReadPage(path, FormatClaude, PageOptions{Cursor: q1.BeforeCursor, Query: "alpha", Limit: 2})
		if err != nil {
			t.Fatalf("query page 2: %v", err)
		}
		if len(q2.Events) != 1 || !strings.HasPrefix(q2.Events[0].Text, "EarlyAlpha token=[REDACTED]") || !q2.AtStart || q2.BeforeCursor != "" {
			t.Fatalf("query page 2 = %+v", q2)
		}

		// Query runs after redaction, never matching unredacted secrets.
		secretMatch, err := ReadPage(path, FormatClaude, PageOptions{Query: "super-secret-value", Limit: 10})
		if err != nil {
			t.Fatalf("query secret: %v", err)
		}
		if len(secretMatch.Events) != 0 || !secretMatch.AtStart {
			t.Fatalf("query matched redacted secret: %+v", secretMatch)
		}
	})

	t.Run("Codex backward read deduplicates paired assistant echo and ignores partial line", func(t *testing.T) {
		path := writeEventTranscript(t,
			`{"timestamp":"2026-07-19T10:00:00Z","type":"session_meta","payload":{"id":"native-id"}}`,
			`{"timestamp":"2026-07-19T10:00:01Z","type":"event_msg","payload":{"type":"user_message","message":"first"}}`,
			`{"timestamp":"2026-07-19T10:00:02Z","type":"event_msg","payload":{"type":"agent_message","message":"checking now"}}`,
			`{"timestamp":"2026-07-19T10:00:02Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"checking now"}]}}`,
		)
		f, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0o600)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := f.WriteString(`{"type":"event_msg","payload":{"type":"agent_message","message":"half`); err != nil {
			f.Close()
			t.Fatal(err)
		}
		f.Close()

		page, err := ReadPage(path, FormatCodex, PageOptions{Limit: 10})
		if err != nil {
			t.Fatal(err)
		}
		if len(page.Events) != 2 || page.Events[0].Text != "checking now" || page.Events[1].Text != "first" || !page.AtStart || !page.AtEnd {
			t.Fatalf("codex backward page = %+v, want deduplicated reply then prompt", page)
		}
	})

	t.Run("backward cursor validation", func(t *testing.T) {
		path := writeEventTranscript(t,
			`{"timestamp":"2026-07-19T11:00:00Z","type":"user","origin":{"kind":"human"},"message":{"content":[{"type":"text","text":"one"}]}}`,
		)
		other := writeEventTranscript(t,
			`{"timestamp":"2026-07-19T11:00:00Z","type":"user","origin":{"kind":"human"},"message":{"content":[{"type":"text","text":"two"}]}}`,
		)
		otherPage, err := ReadPage(other, FormatClaude, PageOptions{Limit: 10})
		if err != nil {
			t.Fatal(err)
		}
		cases := []struct {
			name   string
			cursor string
			want   error
		}{
			{"malformed", "not-a-cursor", ErrInvalidCursor},
			{"mismatched", otherPage.NextCursor, ErrCursorMismatch},
		}
		for _, tc := range cases {
			if _, err := ReadPage(path, FormatClaude, PageOptions{Cursor: tc.cursor, Limit: 10}); err != tc.want {
				t.Errorf("%s: got err %v, want %v", tc.name, err, tc.want)
			}
		}
	})
}
