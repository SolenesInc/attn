//go:build realclaude

package claude

import (
	"context"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
)

func TestARealClaudeOneShotAsksTheModelOnce(t *testing.T) {
	t.Setenv(headless.EnvVar, "on")
	claude, err := exec.LookPath("claude")
	if err != nil {
		t.Skip("claude is not on PATH")
	}
	model := fakeclaudeapi.Start(t)
	home := t.TempDir()
	work := filepath.Join(home, "work")
	if err := fakeclaudeapi.WriteClaudeConfig(claude, home, work); err != nil {
		t.Fatal(err)
	}
	env := append([]string{
		"PATH=/usr/bin:/bin", "HOME=" + home,
		"ANTHROPIC_BASE_URL=" + model.URL, "ANTHROPIC_API_KEY=" + fakeclaudeapi.APIKey,
	}, fakeclaudeapi.RefusingProxyEnv(t)...)

	got, err := headless.RunOneShot(context.Background(), claudeCLI{}, claude, env, harness.OneShotRequest{
		Model: "haiku", Effort: "low", System: "You name attn sessions in a few words.",
		Input: "name this session: fixing the checkout flow", Dir: work, Bound: harness.Bound{MaxTurns: 1},
	})
	if err != nil {
		t.Fatalf("the one-shot failed: %v\n%s", err, got.FailureOutput)
	}
	model.Close()
	if asked := model.MessageRequests(); asked != 1 {
		t.Errorf("the one-shot asked the model %d times, want once", asked)
	}
}
