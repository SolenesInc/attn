package main_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/testworld"
)

func TestInsideASessionAttnReportsPresenceAndRefusesWhatItCannotLaunch(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)

	for _, tc := range []struct {
		name string
		args []string
		env  []string
		code int
		want string
	}{
		{name: "outside attn, whatever session id lingers", args: []string{"presence"}, env: []string{"ATTN_SESSION_ID=stale-session"}, code: 1, want: "not running inside attn"},
		{name: "inside attn without a session", args: []string{"presence"}, env: []string{"ATTN_INSIDE_APP=1"}, want: "running inside attn"},
		{name: "no session id outside attn", args: []string{"presence", "--session-id"}, env: []string{"ATTN_SESSION_ID=stale-session"}, code: 1},
		{name: "no session id inside attn without a session", args: []string{"presence", "--session-id"}, env: []string{"ATTN_INSIDE_APP=1"}, code: 1},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got := s.Run(testworld.Invocation{Args: tc.args, Env: tc.env})
			if got.Code != tc.code || strings.TrimSpace(got.Stdout) != tc.want {
				t.Errorf("attn %q exited %d printing %q, want %d and %q", tc.args, got.Code, got.Stdout, tc.code, tc.want)
			}
		})
	}

	for _, tc := range []struct {
		args        []string
		code        int
		want, usage string
	}{
		{args: []string{"random"}, code: 1, want: `unknown command "random"`, usage: "usage: attn <command>"},
		{args: []string{"workflow", "run", "obsolete.js"}, code: 2, want: `workflow: unknown command "run"`, usage: "usage: attn workflow <command>"},
		{args: []string{"_workflow-result-mcp"}, code: 1, want: `unknown command "_workflow-result-mcp"`, usage: "usage: attn <command>"},
	} {
		t.Run(strings.Join(tc.args, " "), func(t *testing.T) {
			got := s.Run(testworld.Invocation{Args: tc.args, Session: "session-1"})
			if got.Code != tc.code || !strings.Contains(got.Stderr, tc.want) || !strings.Contains(got.Stderr, tc.usage) {
				t.Errorf("attn %q exited %d with stderr:\n%s\nwant %d, %q and %q", tc.args, got.Code, got.Stderr, tc.code, tc.want, tc.usage)
			}
		})
	}
}
