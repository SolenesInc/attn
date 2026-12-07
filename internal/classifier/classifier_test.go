package classifier

import (
	"testing"
)

func assertVerdict(t *testing.T, response, want string) {
	t.Helper()
	got, ok := parseVerdictFromResponse(response)
	if got != want || ok != (want != "") {
		t.Errorf("parseVerdictFromResponse(%q) = %q, %v, want %q", response, got, ok, want)
	}
}

func TestParseVerdictFromResponse_Done(t *testing.T) {
	tests := []struct {
		response string
		want     string
	}{
		{"DONE", "idle"},
		{"done", "idle"},
		{"DONE\n", "idle"},
		{"anything else", ""},
		{"", ""},
	}

	for _, tt := range tests {
		assertVerdict(t, tt.response, tt.want)
	}
}

func TestParseVerdictFromResponse_SurroundingText(t *testing.T) {
	tests := []struct {
		name     string
		response string
		want     string
	}{
		{"WAITING line prefix", "WAITING - asks a follow-up", "waiting_input"},
		{"multi-line waiting with rationale", "WAITING\nThe text ends with a direct question.", "waiting_input"},
		{"verdict label with done", "Verdict: DONE", "idle"},
		{"verdict label with waiting", "verdict = waiting", "waiting_input"},
		{"DONE line prefix", "DONE (completed)", "idle"},
		{"multi-line with final verdict", "analysis...\nDONE", "idle"},
		{"sentence without explicit verdict prefix", "The assistant is waiting for user input", ""},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			assertVerdict(t, tt.response, tt.want)
		})
	}
}

func TestParseVerdictFromResponse_JSONStructured(t *testing.T) {
	tests := []struct {
		name     string
		response string
		want     string
	}{
		{"json verdict waiting", `{"verdict":"WAITING"}`, "waiting_input"},
		{"json state done", `{"state":"DONE"}`, "idle"},
		{"json status idle", `{"status":"IDLE"}`, "idle"},
		{"json needs_input true", `{"needs_input":true}`, "waiting_input"},
		{"fenced json verdict waiting", "```json\n{\"verdict\":\"WAITING\"}\n```", "waiting_input"},
		{"fenced json verdict done", "```json\n{\"verdict\":\"DONE\"}\n```", "idle"},
		{"bulleted rubric line then verdict", "- WAITING means asks a question\nVerdict: DONE", "idle"},
		{"invalid json no verdict", `{"foo":"bar"}`, ""},
		{"earlier object before fenced verdict", "Context {\"step\":1}\n```json\n{\"verdict\":\"WAITING\"}\n```", "waiting_input"},
		{"invalid braces before verdict", `{invalid} {"verdict":"PARKED"}`, "parked"},
		{"braces inside string literal", `note {"note":"a } b {\"verdict\":\"DONE\"}","verdict":"WAITING"}`, "waiting_input"},
		{"last verdict wins", `{"verdict":"DONE"} correction {"verdict":"WAITING"}`, "waiting_input"},
		{"verdict then trailing object without one", `{"verdict":"DONE"} {"step":2}`, "idle"},
		{"only unrelated objects", `{"step":1} and {oops} {"x":[1,2]}`, ""},
		{"unterminated object", `note {"verdict":"WAITING"`, ""},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			assertVerdict(t, tt.response, tt.want)
		})
	}
}
