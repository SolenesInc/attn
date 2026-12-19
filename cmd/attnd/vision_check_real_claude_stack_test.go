//go:build realclaude

package main_test

import (
	"encoding/base64"
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/testworld"
)

func TestVisionCheckOnRealClaudeAsksTheModelOnce(t *testing.T) {
	t.Parallel()
	claude, err := exec.LookPath("claude")
	if err != nil {
		t.Skip("claude is not on PATH")
	}
	model := fakeclaudeapi.Start(t)
	s := testworld.NewStack(t)
	home := t.TempDir()
	if err := fakeclaudeapi.WriteClaudeConfig(claude, home, filepath.Join(home, "work")); err != nil {
		t.Fatal(err)
	}
	png, err := base64.StdEncoding.DecodeString("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
	if err != nil {
		t.Fatal(err)
	}
	shot := filepath.Join(home, "shot.png")
	if err := os.WriteFile(shot, png, 0o644); err != nil {
		t.Fatal(err)
	}

	run := s.Run(testworld.Invocation{
		Args: []string{"vision-check", shot, "what does the image show", "--model", "haiku"},
		Env: append([]string{
			"PATH=" + filepath.Dir(claude) + string(os.PathListSeparator) + "/usr/bin:/bin", "HOME=" + home,
			"ANTHROPIC_BASE_URL=" + model.URL, "ANTHROPIC_API_KEY=" + fakeclaudeapi.APIKey,
		}, fakeclaudeapi.RefusingProxyEnv(t)...),
	})
	if run.Code != 0 {
		t.Fatalf("vision-check = %+v, want an answer", run)
	}
	model.Close()
	if asked := model.MessageRequests(); asked != 1 {
		t.Errorf("vision-check asked the model %d times, want once", asked)
	}
}
