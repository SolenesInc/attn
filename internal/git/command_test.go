package git

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"syscall"
	"testing"
	"time"
)

func TestAProcessThatHoldsGitsPipesDoesNotHoldTheCall(t *testing.T) {
	for _, tc := range []struct {
		name, alias, printed string
		stops                bool
		limit                time.Duration
	}{
		{"after git ended", "!echo done; cat pipe &", "done\n", false, time.Second},
		{"after git was stopped", "!cat pipe", "", true, time.Millisecond},
	} {
		t.Run(tc.name, func(t *testing.T) {
			kept := pipesHeldLimit
			pipesHeldLimit = tc.limit
			t.Cleanup(func() { pipesHeldLimit = kept })
			dir := t.TempDir()
			pipe := filepath.Join(dir, "pipe")
			if err := syscall.Mkfifo(pipe, 0o600); err != nil {
				t.Fatal(err)
			}
			ctx, stop := context.WithCancel(context.Background())
			defer stop()
			type answer struct {
				out string
				err error
			}
			answered := make(chan answer, 1)
			go func() {
				out, err := NewClient().Output(ctx, OpMetadata, dir, "-c", "alias.held="+tc.alias, "held")
				answered <- answer{string(out), err}
			}()
			holder, err := os.OpenFile(pipe, os.O_WRONLY, 0)
			if err != nil {
				t.Fatal(err)
			}
			defer holder.Close()
			if tc.stops {
				stop()
			}
			got := <-answered
			if got.out != tc.printed || errors.Is(got.err, context.Canceled) != tc.stops || (!tc.stops && got.err != nil) {
				t.Errorf("git answered %q, %v while a process still held its pipes, want %q and canceled %v", got.out, got.err, tc.printed, tc.stops)
			}
		})
	}
}

func TestGitArgsInLogsAndTimeoutsHideURLCredentials(t *testing.T) {
	for _, tc := range []struct{ arg, want string }{
		{"https://user:super-secret-token@example.com/acme/repo.git?token=also-secret#frag", "https://REDACTED@example.com/acme/repo.git?REDACTED#REDACTED"},
		{"https://x-access-token:ghp_abc@github.com/acme/repo.git", "https://REDACTED@github.com/acme/repo.git"},
		{"http://user@example.com/repo.git", "http://REDACTED@example.com/repo.git"},
		{"ssh://git:pw@example.com/acme/repo.git", "ssh://REDACTED@example.com/acme/repo.git"},
		{"https://github.com/acme/repo.git", "https://github.com/acme/repo.git"},
		{"git@github.com:acme/repo.git", "git@github.com:acme/repo.git"},
		{"file:///tmp/repo?x=1", "file:///tmp/repo?x=1"},
		{"refs/pull/42/head", "refs/pull/42/head"},
		{"--depth", "--depth"},
	} {
		if got := redactGitArgs([]string{tc.arg})[0]; got != tc.want {
			t.Errorf("redactGitArgs(%q) = %q, want %q", tc.arg, got, tc.want)
		}
	}
}
